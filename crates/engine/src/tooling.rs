//! Tool hosting: the active tool receives pointer/key events and its actions are executed here.

use std::ops::Range;
use std::sync::Arc;

use designcraft_doc::{CellAddr, StoryId};
use designcraft_geom::Unit;
pub use designcraft_tools::SnapView;
use designcraft_tools::{Action, CanvasLayout, Cursor, Mods, Overlay, PointerEvent, PointerKind, ToolContext, ToolKey};
use serde::Serialize;
use serde_json::{Value, json};

use crate::{DocState, EngineError, HistoryEntry, Interaction, Result, Session};

/// Something the UI should do in response to a tool or command.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum UiRequest {
    Dialog {
        id: String,
        params: Value,
    },
    View {
        params: Value,
    },
    /// Open a file picker for the given purpose (`place`, `open`, `saveAs`, `export`).
    Pick {
        purpose: String,
        params: Value,
    },
}

/// View information the UI passes with pointer events.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct ViewInfo {
    /// Screen pixels per point.
    pub zoom: f64,
    pub snap: SnapView,
    pub unit: Unit,
    /// The toolbox's Stroke box is in front (X): colour tools apply to strokes.
    pub stroke_in_front: bool,
}

impl ViewInfo {
    pub const fn at_zoom(zoom: f64) -> Self {
        Self { zoom, snap: SnapView::FACTORY, unit: Unit::Points, stroke_in_front: false }
    }
}

impl Default for ViewInfo {
    fn default() -> Self {
        Self::at_zoom(1.0)
    }
}

/// A tool-owned interaction that only previews non-undoable selection changes (such as
/// `TypeTool`'s table-edge drag) and has not mutated the document.
fn is_selection_interaction(st: &DocState) -> bool {
    st.interaction.as_ref().is_some_and(|it| {
        it.tool && Arc::ptr_eq(&it.doc, &st.doc) && it.preview.as_ref().is_some_and(|(cmd, _)| crate::find_command(cmd).is_some_and(|c| !c.undoable))
    })
}

impl Session {
    pub fn tool_id(&self) -> &'static str {
        self.tool.id()
    }

    pub fn set_tool(&mut self, id: &str) {
        if self.tool.id() == id {
            return;
        }
        // A composition ends with the tool that shows it: its marked text stays as typed.
        if let Err(e) = self.end_composition() {
            log::warn!("ending the IME composition: {e}");
        }
        self.settle_selection_gesture();
        if let Some((uid, interaction_id)) = self.tool_interaction.take() {
            if self.active().is_some_and(|st| st.uid == uid && st.interaction.as_ref().is_some_and(|it| it.id == interaction_id && it.tool)) {
                if let Err(e) = self.commit_interaction() {
                    log::warn!("committing tool interaction: {e}");
                }
            } else {
                self.cancel_tool_interaction(uid, interaction_id);
            }
        }
        self.tool = designcraft_tools::create(id);
        self.tool_doc = self.active().map(|d| d.uid);
        self.temp_tool = None;
        self.refused_gesture = false;
        if matches!(self.tool.id(), "selection" | "directSelection") {
            self.last_selection_tool = self.tool.id();
        }
        if id == "freeTransform" {
            self.free_transform_frame();
        }
        // Any other tool unloads the place cursor.
        if id != "placeGun" {
            self.loaded = None;
            self.loaded_queue.clear();
        }
        // Leaving a Type tool keeps the text frame selected; the Eyedropper keeps the text
        // selection so clicking text or an image applies formatting or colour to it.
        if !matches!(self.tool.id(), "type" | "verticalType" | "eyedropper") {
            self.text_selection_to_frame();
        }
    }

    /// A text selection gives way to its frame.
    fn text_selection_to_frame(&mut self) {
        if let Some(st) = self.active_mut()
            && let Some(t) = st.selection.text.take()
            && let Some(f) = t.frame.or_else(|| st.doc.story(t.story).and_then(|s| s.frames.first().copied()))
        {
            st.selection.items = vec![f];
            st.selection.cells = None;
        }
    }

    /// Notify the active tool when the active document changes so tools implementing
    /// `Tool::clear_document_gesture` drop stale document-local press/drag state without
    /// disturbing open document-mutating interactions or IME compositions.
    pub(crate) fn sync_tool_doc(&mut self) {
        let uid = self.active().map(|d| d.uid);
        if self.tool_doc != uid {
            let prev = self.tool_doc;
            self.tool_doc = uid;
            self.text_drag = false;
            if self.tool.id() == "freeTransform" {
                self.free_transform_frame();
            }
            let mut settle = self.tool.clear_document_gesture();
            if let Some(t) = self.temp_tool.as_deref_mut() {
                settle |= t.clear_document_gesture();
            }
            if let Some(prev_uid) = prev {
                let had_sel = self.docs.iter().any(|d| d.uid == prev_uid && is_selection_interaction(d));
                if settle || had_sel {
                    self.settle_selection_interaction_of(prev_uid);
                    self.refused_gesture = false;
                }
            } else if settle {
                self.refused_gesture = false;
            }
        }
    }

    /// Free Transform works on frames (it has no content handles): a selected graphic or a text
    /// selection gives way to its frame, whose handles then show.
    pub(crate) fn free_transform_frame(&mut self) {
        if let Some(st) = self.active_mut() {
            st.selection.content = false;
        }
        self.text_selection_to_frame();
    }

    fn settle_selection_interaction_of(&mut self, uid: u64) {
        let mut settled_id = None;
        if let Some(st) = self.docs.iter_mut().find(|d| d.uid == uid)
            && is_selection_interaction(st)
            && let Some(it) = st.interaction.take()
        {
            settled_id = Some(it.id);
            if let Some((c, p)) = it.preview {
                self.journal.push((c, p));
            }
        }
        if let Some(id) = settled_id
            && self.tool_interaction == Some((uid, id))
        {
            self.tool_interaction = None;
        }
    }

    pub(crate) fn has_selection_interaction(&self) -> bool {
        self.active().is_some_and(is_selection_interaction)
    }

    /// A tool's gesture is open on the active document (not a dialog's preview).
    pub(crate) fn has_tool_gesture(&self) -> bool {
        self.active().is_some_and(|st| st.interaction.as_ref().is_some_and(|it| it.tool))
    }

    /// End the tool's open gesture on the active document as its release would, as an undo step of
    /// its own, before an independent command runs. The tool still holds the gesture: what it sends
    /// before its release or Escape (previews, Commit, Cancel) is dropped like a refused gesture's.
    pub(crate) fn settle_tool_gesture(&mut self) -> Result<()> {
        if !self.has_tool_gesture() {
            return Ok(());
        }
        self.tool.clear_document_gesture();
        if let Some(t) = self.temp_tool.as_deref_mut() {
            t.clear_document_gesture();
        }
        self.commit_interaction()?;
        self.refused_gesture = true;
        Ok(())
    }

    /// Settle an active selection-only tool gesture on the active document before a command mutates
    /// the document or selection, or before a new press/tool switch starts, clearing tool-local
    /// gesture state so later Drag/Escape events cannot revert edits or suppress undo.
    pub(crate) fn settle_selection_gesture(&mut self) {
        let Some(uid) = self.active().filter(|st| is_selection_interaction(st)).map(|st| st.uid) else {
            return;
        };
        self.tool.clear_document_gesture();
        if let Some(t) = self.temp_tool.as_deref_mut() {
            t.clear_document_gesture();
        }
        self.settle_selection_interaction_of(uid);
        self.refused_gesture = false;
    }

    /// Empty the place cursor (its graphic and the ones queued after it). Holding the place
    /// cursor's tool, go back to the Selection tool: with nothing loaded, a click would only fail.
    pub(crate) fn unload_place_cursor(&mut self) {
        self.loaded = None;
        self.loaded_queue.clear();
        if self.tool_id() == "placeGun" {
            self.set_tool("selection");
        }
    }

    /// Whether spreads hidden by Hide Spread are laid out, so that tools and commands reach them: in
    /// a window as its view shows them, without one always.
    pub fn lays_out_hidden(&self) -> bool {
        !self.windowed || self.active().is_some_and(|st| st.lay_out_hidden)
    }

    pub fn layout(&self) -> Arc<CanvasLayout> {
        match self.active() {
            Some(st) => st.canvas_layout_with(st.editing_parents, self.lays_out_hidden()),
            None => Arc::default(),
        }
    }

    fn with_ctx<T>(&mut self, view: ViewInfo, f: impl FnOnce(&mut Self, &ToolContext) -> T) -> Option<T> {
        let st = self.active()?;
        let doc = st.doc.clone();
        let sel = st.selection.clone();
        let layer = st.active_layer;
        let layout = self.layout();
        let cache = self.cache.clone();
        let cx = ToolContext {
            doc: &doc,
            selection: &sel,
            cache: &cache,
            layout: &layout,
            zoom: view.zoom.max(1e-6),
            layer,
            snap: view.snap,
            unit: view.unit,
            stroke_in_front: view.stroke_in_front,
            loaded: self.loaded.map(|l| l.size),
        };
        Some(f(self, &cx))
    }

    /// The tool pointer, key, overlay and cursor events go to: the selection tool a Cmd-held press
    /// borrowed, for the rest of that gesture, or else the chosen tool.
    fn gesture_tool(&mut self) -> &mut dyn designcraft_tools::Tool {
        match self.temp_tool.as_deref_mut() {
            Some(t) => t,
            None => self.tool.as_mut(),
        }
    }

    /// Which selection tool a Cmd-held press borrows while another tool is chosen: whichever of
    /// Selection and Direct Selection was chosen last. None for the selection tools themselves,
    /// Hand, Zoom and a loaded place cursor, where Cmd means something else or nothing.
    fn borrowed_selection_tool(&self) -> Option<&'static str> {
        match self.tool.id() {
            "selection" | "directSelection" | "hand" | "zoom" | "freeTransform" | "placeGun" => None,
            _ => Some(self.last_selection_tool),
        }
    }

    pub fn pointer(&mut self, ev: &PointerEvent, view: ViewInfo) -> Result<()> {
        self.sync_tool_doc();
        // A press ends a composition, keeping its marked text as typed (like clicking away from
        // one in a native text view); the UI tells the system IME to drop it.
        if matches!(ev.kind, PointerKind::Down | PointerKind::DoubleClick) {
            self.end_composition()?;
            self.settle_selection_gesture();
            self.press_selection = self.active().map(|st| (st.uid, st.selection.clone()));
        }
        // Cmd held at a press: the gesture (press, drags, release) goes to the selection tool the
        // chosen tool borrows, which selects, moves or resizes without a tool change (#919).
        if matches!(ev.kind, PointerKind::Down | PointerKind::DoubleClick)
            && ev.mods.cmd
            && self.temp_tool.is_none()
            && !self.tool.busy()
            && let Some(id) = self.borrowed_selection_tool()
        {
            self.temp_tool = Some(designcraft_tools::create(id));
        }
        let actions = self.with_ctx(view, |s, cx| s.gesture_tool().pointer(cx, ev)).unwrap_or_default();
        let r = self.run_actions(actions);
        if ev.kind == PointerKind::Up {
            self.press_selection = None;
            if self.temp_tool.as_ref().is_some_and(|t| !t.busy()) {
                self.temp_tool = None;
            }
        }
        r
    }

    /// Dispatch a temporary view tool without replacing the active tool or its state.
    /// Its actions use the same execution path as the selected tool's gestures.
    pub fn pointer_with_tool(&mut self, tool: &mut dyn designcraft_tools::Tool, ev: &PointerEvent, view: ViewInfo) -> Result<()> {
        let actions = self.with_ctx(view, |_, cx| tool.pointer(cx, ev)).unwrap_or_default();
        self.run_actions(actions)
    }

    pub fn tool_key(&mut self, key: ToolKey, mods: Mods, view: ViewInfo) -> Result<bool> {
        self.sync_tool_doc();
        // Keys belong to the IME while it composes: nothing else (Escape's deselect) takes them.
        if self.tool.composing() {
            return Ok(true);
        }
        let actions = self.with_ctx(view, |s, cx| s.gesture_tool().key(cx, key, mods)).unwrap_or_default();
        let handled = !actions.is_empty();
        self.run_actions(actions)?;
        Ok(handled)
    }

    pub fn overlays(&mut self, view: ViewInfo) -> Vec<Overlay> {
        self.sync_tool_doc();
        self.with_ctx(view, |s, cx| s.gesture_tool().overlays(cx)).unwrap_or_default()
    }

    pub fn cursor(&mut self, p: designcraft_geom::Point, mods: Mods, view: ViewInfo) -> Cursor {
        self.sync_tool_doc();
        // Cmd held over the canvas shows the selection tool a press would borrow.
        if mods.cmd
            && self.temp_tool.is_none()
            && !self.tool.busy()
            && let Some(id) = self.borrowed_selection_tool()
        {
            let borrowed = designcraft_tools::create(id);
            return self.with_ctx(view, |_, cx| borrowed.cursor(cx, p, mods)).unwrap_or_default();
        }
        self.with_ctx(view, |s, cx| s.gesture_tool().cursor(cx, p, mods)).unwrap_or_default()
    }

    /// Canvas centres of the content grabbers the Selection tool shows: the selected frame's and
    /// the one under `hover`.
    pub fn content_grabbers(&mut self, hover: Option<designcraft_geom::Point>, view: ViewInfo) -> Vec<designcraft_geom::Point> {
        if self.tool.id() != "selection" {
            return vec![];
        }
        self.with_ctx(view, |_, cx| designcraft_tools::select::grabbers(cx, hover).into_iter().map(|(_, c)| c).collect()).unwrap_or_default()
    }

    pub fn tool_busy(&self) -> bool {
        self.tool.busy()
    }

    pub fn wants_text(&mut self) -> bool {
        self.with_ctx(ViewInfo::at_zoom(1.0), |s, cx| s.gesture_tool().wants_text(cx)).unwrap_or(false)
    }

    /// IME marked text at the text caret (see `Tool::ime_preedit`; `active_chars` counts
    /// characters of `text`). It shows in place as a preview: no undo step, nothing journaled.
    pub fn tool_preedit(&mut self, text: &str, active_chars: Option<std::ops::Range<usize>>, view: ViewInfo) -> Result<()> {
        self.sync_tool_doc();
        // Marked text is no part of a press: a press whose release was lost must not stand in for it.
        self.press_selection = None;
        let actions = self.with_ctx(view, |s, cx| s.tool.ime_preedit(cx, text, active_chars)).unwrap_or_default();
        let r = self.run_actions(actions);
        if r.is_err() && self.tool.composing() {
            // The marked text can't show (its story went away): the composition ends with nothing
            // typed, so no gesture stays open.
            match self.with_ctx(view, |s, cx| s.tool.ime_preedit(cx, "", None)) {
                Some(cancel) => self.run_actions(cancel)?,
                None => self.tool = designcraft_tools::create(self.tool.id()),
            }
        }
        r
    }

    /// The IME committed `text`: it replaces the marked text as one `text.insert` (one undo step,
    /// one journaled command).
    pub fn tool_ime_commit(&mut self, text: &str, view: ViewInfo) -> Result<()> {
        self.sync_tool_doc();
        let actions = self.with_ctx(view, |s, cx| s.tool.ime_commit(cx, text)).unwrap_or_default();
        self.run_actions(actions)
    }

    /// Is the active tool showing uncommitted IME text?
    pub fn tool_composing(&self) -> bool {
        self.tool.composing()
    }

    /// End an IME composition from outside the IME (a click, a tool switch, another command): the
    /// marked text stays as typed, as one undo step.
    pub fn end_composition(&mut self) -> Result<()> {
        if !self.tool.composing() {
            return Ok(());
        }
        match self.with_ctx(ViewInfo::default(), |s, cx| s.tool.ime_end(cx)) {
            Some(actions) => self.run_actions(actions),
            None => {
                // No document to type into: only the tool's state goes.
                self.tool = designcraft_tools::create(self.tool.id());
                Ok(())
            }
        }
    }

    /// The caret line (canvas space) the IME candidate window follows.
    pub fn tool_ime_caret(&mut self, view: ViewInfo) -> Option<(designcraft_geom::Point, designcraft_geom::Point)> {
        self.with_ctx(view, |s, cx| s.tool.ime_caret(cx)).flatten()
    }

    /// The caret line (canvas space) at the moving end of the text selection, whatever the tool: what
    /// the view keeps in sight as the caret moves. `None` with no text selection or an overset caret.
    pub fn text_caret(&mut self, view: ViewInfo) -> Option<(designcraft_geom::Point, designcraft_geom::Point)> {
        self.with_ctx(view, |_, cx| designcraft_tools::text_caret(cx)).flatten()
    }

    fn active_matches_tool_interaction(&self) -> bool {
        let Some((uid, id)) = self.tool_interaction else {
            return true;
        };
        self.active().is_some_and(|st| st.uid == uid && st.interaction.as_ref().is_some_and(|it| it.id == id))
    }

    pub fn run_actions(&mut self, actions: Vec<Action>) -> Result<()> {
        // A failed preview stops the batch, except its Commit or Cancel: a release previews again with its own
        // modifiers before it commits, and the gesture ends whether or not that preview worked.
        let mut failed = None;
        for a in actions {
            if failed.is_some() && !matches!(a, Action::Commit | Action::Cancel) {
                continue;
            }
            match a {
                Action::Begin(label) => self.begin_gesture(&label)?,
                // A refused gesture leaves the open interaction alone until it ends.
                Action::Preview(..) if self.refused_gesture => {}
                Action::Commit | Action::Cancel if self.refused_gesture => {
                    self.refused_gesture = false;
                    self.tool_interaction = None;
                }
                // A gesture started in another document or interaction must not mutate or commit
                // the active document's interaction.
                Action::Preview(..) if !self.active_matches_tool_interaction() => {}
                Action::Commit | Action::Cancel if !self.active_matches_tool_interaction() => {
                    if let Some((uid, id)) = self.tool_interaction.take() {
                        self.cancel_tool_interaction(uid, id);
                    }
                }
                Action::Preview(cmd, p) => {
                    if let Err(e) = self.preview(&cmd, p) {
                        failed = Some(e);
                    }
                }
                Action::Commit => {
                    self.tool_interaction = None;
                    self.commit_interaction()?;
                }
                Action::Cancel => {
                    self.tool_interaction = None;
                    self.cancel_gesture();
                }
                Action::Exec(cmd, p) => {
                    self.execute(&cmd, &p)?;
                }
                Action::Dialog(id, params) => self.ui_requests.push(UiRequest::Dialog { id, params }),
                Action::SwitchTool(id) => self.set_tool(&id),
                Action::View(params) => self.ui_requests.push(UiRequest::View { params }),
                Action::Handled => {}
            }
        }
        failed.map_or(Ok(()), Err)
    }

    /// Open an interaction (a dialog's preview) on the active document. Marked text of an IME
    /// composition is kept as typed first. Fails while another interaction is open.
    pub fn begin_interaction(&mut self, label: &str) -> Result<()> {
        self.end_composition()?;
        self.open_interaction(label, false)
    }

    /// A tool's Begin. The tool's own gesture on this document that never got its end (a release
    /// lost to a tool or document switch) is kept as its own undo step first. While another
    /// interaction is open (a dialog's preview) the gesture is refused, and its previews, commit and
    /// cancel are dropped.
    fn begin_gesture(&mut self, label: &str) -> Result<()> {
        if self.active().is_some_and(|st| st.interaction.as_ref().is_some_and(|it| it.tool)) {
            self.commit_interaction()?;
        }
        let r = self.open_interaction(label, true);
        self.refused_gesture = r.is_err();
        if r.is_ok() {
            self.gesture_doc = self.active().map(|st| st.uid);
            self.tool_interaction = self.active().and_then(|st| st.interaction.as_ref().map(|it| (st.uid, it.id)));
        } else {
            self.tool_interaction = None;
        }
        r
    }

    /// A tool's Cancel: it ends the gesture the tool began, in the document that gesture began in
    /// (the active one, unless a switch since the Begin made another document active), and only
    /// when that interaction is a tool's: a dialog's open preview is not the tool's to end.
    fn cancel_gesture(&mut self) {
        let uid = self.gesture_doc.take().or_else(|| self.active().map(|st| st.uid));
        if let Some(uid) = uid
            && self.docs.iter().any(|st| st.uid == uid && st.interaction.as_ref().is_some_and(|it| it.tool))
        {
            self.cancel_interaction_of(uid);
        }
    }

    fn open_interaction(&mut self, label: &str, tool: bool) -> Result<()> {
        let press = self.press_selection.clone();
        let st = self.doc_mut()?;
        // Replacing an open interaction would leave its preview in the document with no undo step.
        if let Some(open) = &st.interaction {
            return Err(EngineError::Other(format!("{} is in progress", open.label)));
        }
        // A tool may select what was pressed before its gesture begins: a cancel goes back to the
        // selection at the press, of this document, not the one the gesture opened on.
        let cancel_selection = press.filter(|(uid, sel)| tool && *uid == st.uid && *sel != st.selection).map(|(_, sel)| sel);
        st.interaction = Some(Interaction {
            label: label.into(),
            doc: st.doc.clone(),
            selection: st.selection.clone(),
            pasteboard_bounds: st.pasteboard_bounds.clone(),
            preview: None,
            revision: st.revision,
            id: crate::next_interaction(),
            tool,
            cancel_selection,
        });
        Ok(())
    }

    /// Apply `cmd` on top of the interaction's snapshot (replacing the previous preview).
    pub fn preview(&mut self, cmd: &str, params: Value) -> Result<()> {
        let st = self.doc_mut()?;
        let Some(it) = st.interaction.clone() else { return Err(EngineError::Other("no interaction".into())) };
        st.doc = it.doc.clone();
        st.selection = it.selection.clone();
        // A preview that fails or changes nothing shows the snapshot under the snapshot's
        // revision, not under the revision of the preview before it.
        st.revision = it.revision;
        // Not through `execute`: a preview is part of the gesture (an IME composition included),
        // not a command that ends it.
        let r = self.guarded(cmd, |s| s.execute_unguarded(cmd, &params, crate::find_command(cmd)));
        if let Some(st) = self.active_mut()
            && let Some(i) = st.interaction.as_mut()
        {
            // A failed preview shows the snapshot, so it leaves nothing for Commit to journal.
            i.preview = r.is_ok().then(|| (cmd.to_string(), params));
            // A Free Transform side-handle drag begins as a resize and is a shear while Cmd is
            // held: the undo step is named for what it commits.
            match (cmd, i.label.as_str()) {
                ("transform.shear", "Resize") => i.label = "Shear".into(),
                ("transform.resize", "Shear") => i.label = "Resize".into(),
                // An Alt-drag on a table border adds or removes rows or columns while Alt is held.
                ("table.dragTracks", "Resize Column") => i.label = "Add or Remove Columns".into(),
                ("table.dragTracks", "Resize Row") => i.label = "Add or Remove Rows".into(),
                ("table.resizeBorder", "Add or Remove Columns") => i.label = "Resize Column".into(),
                ("table.resizeBorder", "Add or Remove Rows") => i.label = "Resize Row".into(),
                _ => {}
            }
        }
        // Journal only the committed result.
        if r.is_ok() {
            self.journal.pop();
        }
        r.map(|_| ())
    }

    pub fn commit_interaction(&mut self) -> Result<()> {
        let st = self.doc_mut()?;
        let gesture = st.interaction.as_ref().and_then(|it| crate::cmd::table::gesture_change(&st.doc, it));
        let Some(it) = st.interaction.take() else { return Ok(()) };
        if !Arc::ptr_eq(&it.doc, &st.doc) {
            // Previews skip the live caption refresh, so the committed change brings captions up
            // to date here, in the same undo step, and auto-sizes the caption frames it changed.
            if crate::cmd::captions::has_live(&st.doc) {
                let mut d = (*st.doc).clone();
                if crate::cmd::captions::refresh_live(&mut d) {
                    let todo = crate::autosize::candidates(&d, Some(&st.doc));
                    crate::autosize::fit(&mut d, todo);
                    crate::cmd::captions::clamp_text_selection(&d, &mut st.selection);
                    st.doc = Arc::new(d);
                    st.bump_revision();
                }
            }
            let prev_doc = it.doc.clone();
            let entry = HistoryEntry { label: it.label, doc: it.doc, selection: it.selection, pasteboard_bounds: it.pasteboard_bounds };
            st.remap_pasteboards(&prev_doc);
            st.shrink_pasteboards();
            self.record_undo_entry(entry);
        }
        if let Some((c, p)) = it.preview {
            self.journal.push((c, p));
        }
        // The interaction's last preview is the transform to repeat; the next one starts afresh.
        self.transforms.2 = false;
        self.committed_table_gesture = gesture;
        Ok(())
    }

    pub fn cancel_interaction(&mut self) {
        if let Some(st) = self.active_mut()
            && let Some(it) = st.interaction.take()
        {
            let uid = st.uid;
            // Nothing changed: the document goes back to the state and revision it began with.
            st.selection = it.cancel_selection().clone();
            st.doc.keep_ids_taken();
            st.doc = it.doc;
            st.revision = it.revision;
            st.restore_pasteboards(&it.pasteboard_bounds);
            self.forget_live_transform(uid);
        }
    }

    /// Takes the transform a cancelled interaction of the document `uid` previewed out of Transform
    /// Again. A transform another document's interaction (or a command) recorded since stays.
    fn forget_live_transform(&mut self, uid: u64) {
        if self.transforms.2 && self.transforms_doc == Some(uid) {
            self.transforms.0.pop();
            self.transforms.2 = false;
            self.transforms_doc = None;
        }
    }

    /// Cancel the interaction of the document with `uid`, active or not: a gesture that began in
    /// one document and lost it to another tab ends there, leaving the document as it began.
    pub fn cancel_interaction_of(&mut self, uid: u64) {
        if self.active().is_some_and(|st| st.uid == uid) {
            self.cancel_interaction();
        } else if let Some(st) = self.docs.iter_mut().find(|st| st.uid == uid)
            && let Some(it) = st.interaction.take()
        {
            st.selection = it.cancel_selection().clone();
            st.doc.keep_ids_taken();
            st.doc = it.doc;
            st.revision = it.revision;
            st.restore_pasteboards(&it.pasteboard_bounds);
            self.forget_live_transform(uid);
        }
    }

    /// Cancel a specific tool-owned interaction `(uid, id)` without touching any other
    /// document's or dialog's interaction.
    fn cancel_tool_interaction(&mut self, uid: u64, id: u64) {
        if self.docs.iter().any(|st| st.uid == uid && st.interaction.as_ref().is_some_and(|it| it.id == id && it.tool)) {
            self.cancel_interaction_of(uid);
        }
    }
}

/// The committed text around the Type tool's IME caret.
///
/// While an IME composition is active the marked text is only an interaction preview, so this
/// borrows the interaction's committed snapshot and selection instead of the previewed document.
/// `anchor` and `focus` are UTF-8 byte offsets into `text`; `focus` is the primary caret end.
#[derive(Clone, Copy, Debug)]
pub struct ImeTextContext<'a> {
    /// Stable document identity (a new document gets a new value).
    pub document_uid: u64,
    /// Document-state identity: changes when the state is recreated even if `document_uid` is
    /// preserved (File › Revert).
    pub document_epoch: u64,
    /// Story being edited, or the story that owns the edited table cell.
    pub story: StoryId,
    /// Edited table cell, when the caret is in one.
    pub cell: Option<CellAddr>,
    /// Committed logical story text, without the current IME pre-edit.
    pub text: &'a str,
    /// Selection anchor (the end that stays put under Shift-arrow selection).
    pub anchor: usize,
    /// Primary selection end (the caret).
    pub focus: usize,
}

/// What an accepted IME mutation applied to the committed story text.
///
/// The engine reports this from the whole story, not from the bounded outgoing IME window, so a
/// successful mutation can be described exactly even when the deleted text lies outside that
/// window. `deleted_before` and `deleted_after` are byte ranges of the text before the mutation;
/// `inserted` is the text the mutation typed at the selection. Invalid or unreportable mutations
/// return `None` rather than a guessed description.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImeMutation {
    /// Stable document identity of the mutation.
    pub document_uid: u64,
    /// Document-state identity (see [`ImeTextContext::document_epoch`]).
    pub document_epoch: u64,
    /// Story (or the story owning the edited cell) that changed.
    pub story: StoryId,
    /// Edited table cell, when the caret was in one.
    pub cell: Option<CellAddr>,
    /// Committed selection before and after the mutation (UTF-8 byte offsets).
    pub anchor_before: usize,
    pub focus_before: usize,
    pub anchor_after: usize,
    pub focus_after: usize,
    /// Committed story text length before and after the mutation.
    pub text_len_before: usize,
    pub text_len_after: usize,
    /// Text removed before and after the selection (empty when nothing was removed).
    pub deleted_before: Range<usize>,
    pub deleted_after: Range<usize>,
    /// Text typed at the selection, after the commit normalization.
    pub inserted: String,
}

/// The identity, committed selection and text length at the IME caret.
#[derive(Clone, Copy, Debug)]
struct ImeState {
    document_uid: u64,
    document_epoch: u64,
    story: StoryId,
    cell: Option<CellAddr>,
    anchor: usize,
    focus: usize,
    text_len: usize,
}

/// The ranges a successful `text.deleteSurrounding` reports it removed.
fn ime_ranges_from_command(r: &Value) -> Option<(Range<usize>, Range<usize>)> {
    let range = |key: &str| {
        let arr = r.get(key)?.as_array()?;
        let start = usize::try_from(arr.first()?.as_u64()?).ok()?;
        let end = usize::try_from(arr.get(1)?.as_u64()?).ok()?;
        (start <= end).then_some(start..end)
    };
    Some((range("deletedBefore")?, range("deletedAfter")?))
}

/// The byte ranges an IME delete-surrounding request removes around a selection.
///
/// The returned pair is `(before_selection, after_selection)`. Counts exclude the selection
/// itself and the current pre-edit. Character counts are Unicode scalar values. Byte counts
/// round inward: a count that ends inside a character leaves that whole character. Invalid or
/// non-boundary selection offsets return `None` rather than guessed ranges.
pub fn ime_delete_ranges(text: &str, anchor: usize, focus: usize, before: usize, after: usize, bytes: bool) -> Option<(Range<usize>, Range<usize>)> {
    let (min, max) = ime_selection_bounds(text, anchor, focus)?;
    Some(if bytes { ime_byte_delete_ranges(text, min, max, before, after) } else { ime_character_delete_ranges(text, min, max, before, after) })
}

/// Validate the committed selection and return its lower and upper UTF-8 byte offsets.
fn ime_selection_bounds(text: &str, anchor: usize, focus: usize) -> Option<(usize, usize)> {
    if anchor > text.len() || focus > text.len() || !text.is_char_boundary(anchor) || !text.is_char_boundary(focus) {
        return None;
    }
    Some((anchor.min(focus), anchor.max(focus)))
}

/// Byte-counted ranges around the selection, rounded inward to character boundaries.
fn ime_byte_delete_ranges(text: &str, min: usize, max: usize, before: usize, after: usize) -> (Range<usize>, Range<usize>) {
    // Start at the requested byte offset and step at most three bytes to the next character
    // boundary: the scan is bounded by the count, not by the caret's offset in the story.
    let from = min.saturating_sub(before).min(min);
    let mut before_start = from;
    while before_start < min && !text.is_char_boundary(before_start) {
        before_start += 1;
    }
    let target = max.saturating_add(after).min(text.len());
    let mut after_end = max;
    for (i, c) in text[max..].char_indices() {
        let end = max + i + c.len_utf8();
        if end <= target {
            after_end = end;
        } else {
            break;
        }
    }
    (before_start..min, max..after_end)
}

/// Character-counted ranges around the selection, using Unicode scalar values.
fn ime_character_delete_ranges(text: &str, min: usize, max: usize, before: usize, after: usize) -> (Range<usize>, Range<usize>) {
    let before_start = if before == 0 {
        min
    } else {
        let mut seen = 0usize;
        let mut start = 0usize;
        for (i, _) in text[..min].char_indices().rev() {
            seen += 1;
            start = i;
            if seen == before {
                break;
            }
        }
        if seen < before { 0 } else { start }
    };
    let mut after_end = max;
    if after > 0 {
        let mut seen = 0usize;
        for (i, c) in text[max..].char_indices() {
            seen += 1;
            after_end = max + i + c.len_utf8();
            if seen == after {
                break;
            }
        }
    }
    (before_start..min, max..after_end)
}

impl Session {
    /// The committed text and selection at the Type tool's IME caret.
    ///
    /// Returns `None` without an insertion point, without a committed story, or while a
    /// composition has no interaction snapshot to describe its committed text. The query never
    /// copies the story.
    pub fn ime_text_context(&self) -> Option<ImeTextContext<'_>> {
        let st = self.active()?;
        let (doc, ts) = if self.tool.composing() {
            let it = st.interaction.as_ref()?;
            (it.doc.as_ref(), it.selection.text?)
        } else {
            (st.doc.as_ref(), st.selection.text?)
        };
        let story = doc.text_story(ts.story, ts.cell)?;
        if ts.anchor > story.text.len()
            || ts.focus > story.text.len()
            || !story.text.is_char_boundary(ts.anchor)
            || !story.text.is_char_boundary(ts.focus)
        {
            // A stale or corrupt insertion point: report unavailable rather than inventing offsets.
            return None;
        }
        Some(ImeTextContext {
            document_uid: st.uid,
            document_epoch: st.identity_epoch,
            story: ts.story,
            cell: ts.cell,
            text: &story.text,
            anchor: ts.anchor,
            focus: ts.focus,
        })
    }

    /// Delete the text an IME asked to remove around the selection, as one undo step.
    ///
    /// The mutation goes through the `text.deleteSurrounding` command, so it restores a Data Merge
    /// preview, records undo, auto-sizes, journals and is panic-guarded like any other edit.
    /// The selection itself and any current pre-edit are excluded. Character counts are scalar
    /// values; byte counts round inward to whole characters. A selection keeps its direction and
    /// is remapped past the deleted text.
    pub fn ime_delete_surrounding(&mut self, before: usize, after: usize, bytes: bool) -> Result<Option<ImeMutation>> {
        if !self.ime_deletion_changes_text(before, after, bytes)? {
            return Ok(None);
        }
        let Some(pre) = self.ime_state() else { return Ok(None) };
        self.end_preedit_without_typing()?;
        let r = self.execute("text.deleteSurrounding", &json!({"before": before, "after": after, "bytes": bytes}))?;
        Ok(self.ime_mutation_from_command(pre, &r, String::new()))
    }

    /// The IME committed `text`: one `text.insert`, reported as the mutation it applied.
    pub fn ime_commit(&mut self, text: &str, view: ViewInfo) -> Result<Option<ImeMutation>> {
        let Some(pre) = self.ime_state() else { return self.tool_ime_commit(text, view).map(|()| None) };
        self.tool_ime_commit(text, view)?;
        let inserted = designcraft_tools::ime_commit_text(text);
        // A commit replaces the selection: the removed ranges are empty at its two ends.
        let (start, end) = (pre.anchor.min(pre.focus), pre.anchor.max(pre.focus));
        Ok(self.ime_mutation_from_states(pre, start..start, end..end, inserted))
    }

    /// Delete surrounding text and insert the IME commit in one undo step.
    ///
    /// This is the normal delete-surrounding-then-commit batch: both mutations are one
    /// `text.deleteSurrounding` command, so one Undo restores the state before the batch.
    pub fn ime_commit_after_delete(&mut self, text: &str, view: ViewInfo, before: usize, after: usize, bytes: bool) -> Result<Option<ImeMutation>> {
        if !self.ime_deletion_changes_text(before, after, bytes)? {
            return self.ime_commit(text, view);
        }
        let Some(pre) = self.ime_state() else { return Ok(None) };
        self.end_preedit_without_typing()?;
        let inserted = designcraft_tools::ime_commit_text(text);
        let r = self.execute("text.deleteSurrounding", &json!({"before": before, "after": after, "bytes": bytes, "commit": inserted.clone()}))?;
        Ok(self.ime_mutation_from_command(pre, &r, inserted))
    }

    /// The identity, committed selection and text length of the IME caret's story.
    fn ime_state(&self) -> Option<ImeState> {
        let context = self.ime_text_context()?;
        Some(ImeState {
            document_uid: context.document_uid,
            document_epoch: context.document_epoch,
            story: context.story,
            cell: context.cell,
            anchor: context.anchor,
            focus: context.focus,
            text_len: context.text.len(),
        })
    }

    /// Report the mutation the delete command applied, from its ranges and the states around it.
    fn ime_mutation_from_command(&self, before: ImeState, r: &Value, inserted: String) -> Option<ImeMutation> {
        let (deleted_before, deleted_after) = ime_ranges_from_command(r)?;
        self.ime_mutation_from_states(before, deleted_before, deleted_after, inserted)
    }

    /// Return a mutation only when the document uid/epoch, story and cell still match; otherwise report no mutation.
    fn ime_mutation_from_states(
        &self,
        before: ImeState,
        deleted_before: Range<usize>,
        deleted_after: Range<usize>,
        inserted: String,
    ) -> Option<ImeMutation> {
        let after = self.ime_state()?;
        // The mutation must have stayed in the story it began in.
        if after.document_uid != before.document_uid
            || after.document_epoch != before.document_epoch
            || after.story != before.story
            || after.cell != before.cell
        {
            return None;
        }
        Some(ImeMutation {
            document_uid: before.document_uid,
            document_epoch: before.document_epoch,
            story: before.story,
            cell: before.cell,
            anchor_before: before.anchor,
            focus_before: before.focus,
            anchor_after: after.anchor,
            focus_after: after.focus,
            text_len_before: before.text_len,
            text_len_after: after.text_len,
            deleted_before,
            deleted_after,
            inserted,
        })
    }

    /// Clear an active pre-edit without inserting text; if no interaction snapshot exists, reset the tool.
    fn end_preedit_without_typing(&mut self) -> Result<()> {
        if !self.tool.composing() {
            return Ok(());
        }
        match self.with_ctx(ViewInfo::default(), |s, cx| s.tool.ime_preedit(cx, "", None)) {
            Some(actions) => self.run_actions(actions),
            None => {
                self.tool = designcraft_tools::create(self.tool.id());
                Ok(())
            }
        }
    }

    /// Report false for no IME context or no-op ranges, and error when the selection is not on character boundaries.
    fn ime_deletion_changes_text(&self, before: usize, after: usize, bytes: bool) -> Result<bool> {
        let Some(context) = self.ime_text_context() else { return Ok(false) };
        let Some((before_range, after_range)) = ime_delete_ranges(context.text, context.anchor, context.focus, before, after, bytes) else {
            return Err(EngineError::Other("the IME text selection is not on character boundaries".into()));
        };
        Ok(!before_range.is_empty() || !after_range.is_empty())
    }
}
