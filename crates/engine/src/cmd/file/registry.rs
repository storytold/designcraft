use super::bytes::{base64_encode, to_bytes};
use super::new::{file_new, file_sample, save_preset};
use super::open::{file_open, file_open_bytes, file_open_recent, has_recent, recent_entry};
use super::place::{file_place, place_contact_sheet, place_cycle, place_drop, place_grid, place_load, place_skip, read_source};
use super::save::{FolderAccess, can_revert, file_revert, file_save, file_save_a_copy, recovery_dir};
use super::snippets::{snippet_export, snippet_place};
use super::{CommandSpec, NewDocument, PRESETS, Value, always, any_document, bad, cmd, has_doc, json, ok, str_param};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(noundo "file.new", "Document…", ["File", "New"], Some("Cmd+N"),
            "{preset?: \"Letter\"|\"A4\"|… or a saved preset (file.savePreset; also `preset.*` with kind `document`; without it, the default document preset when preset.setDefault set one), intent?: print|web|mobile, units?: points|picas|inches|inchesDecimal|millimeters|centimeters|ciceros|agates|pixels|q|ha (ruler units only; anything else is refused), width? (pt), height? (pt), pages?, startPage?, facingPages?, binding?: leftToRight|rightToLeft (anything else is refused), columns?, gutter? (pt), margins?: number|{top,bottom,inside,outside} (pt), bleed?, slug?: n | [top, bottom, inside, outside] (pt), title?, primaryTextFrame?: bool} — all size parameters (width, height, gutter, margins, bleed, slug) are in points (72 pt = 1 in, 72/25.4 pt = 1 mm); `units` sets the document's ruler units only",
            always, file_new),
        cmd!(noundo "file.newSample", "Sample Document", ["Help"], None, "{} — a multi-page magazine sample", always, file_sample),
        cmd!(query "file.presets", "Document Presets", [], None, "{} → the built-in presets [{name, intent, width, height, units}] (width and height in pt; units is the ruler unit), then the saved ones (with `saved: true` and their `binding`: leftToRight|rightToLeft) (also `preset.*` with kind `document`)", always, |s, _| {
            let mut presets: Vec<Value> = PRESETS.iter().map(|p| serde_json::to_value(p).unwrap_or_default()).collect();
            presets.extend(crate::presets::saved::<NewDocument>(s).into_iter().map(|(name, p)| {
                let binding = if p.right_to_left_binding { "rightToLeft" } else { "leftToRight" };
                json!({"name": name, "intent": p.intent, "width": p.width, "height": p.height, "units": p.units, "binding": binding, "saved": true})
            }));
            Ok(Value::Array(presets))
        }),
        cmd!(noundo "file.savePreset", "Save Document Preset", [], None,
            "{name, …the settings as file.new} — sizes in points, `units` sets ruler units; kept with the user's presets; `file.new {preset: name}` uses it. A saved preset of that name is replaced; built-in names are refused. Characters a file name can't hold become `-` and square brackets around the name go (numbered when another preset has that spelling); `{name}` is the name kept, and the old name still finds it (also `preset.*` with kind `document`)",
            always, save_preset),
        cmd!(noundo "file.deletePreset", "Delete Document Preset", [], None, "{name} → {warning?} — a saved document preset; `warning` says when a default or old name naming it could not be cleared, after it is deleted (also `preset.*` with kind `document`)", always, |s, p| {
            let name = str_param(p, "name").unwrap_or_default().to_string();
            let warning = crate::presets::delete_legacy::<NewDocument>(s, "file.deletePreset", &name)?;
            Ok(crate::cmd::presets::with_warning(json!({}), warning))
        }),
        cmd!(noundo "file.open", "Open…", ["File"], Some("Cmd+O"),
            "{path, askProfiles?: bool (apply no colour-management policy to a model whose case has its Ask toggle on, and list it under profileQuestions), profiles?: {rgb?, cmyk?: keep|convert|discard} (overrides the policies and Ask)} — a DesignCraft or IDML file (recognised by its content, so the extension may be missing), or an InDesign .indd/.indt (recognised by its signature or extension, converted to IDML; its conversion warnings join `warnings`); the fonts in a `Document Fonts` folder beside it load first → {index, documentFonts: faces loaded, warnings: font files skipped, GREP styles whose pattern can't compile, Based on Parent links cleared and, for IDML and InDesign files, package parts missing; warningItems (IDML and InDesign files): per warning, the id of the frame it is about, or null; colorProfiles: {rgb, cmyk: {document, working, action: none|kept|dropped|converted|missing}}, profileQuestions?: [{model: rgb|cmyk, kind: mismatch|missing, document, working}], wordListConflicts: words the document's hyphenation exceptions and the user dictionaries' (for a language its text uses, or All Languages) break differently, counted while Compose Using is `both`}",
            always, file_open),
        cmd!(noundo "file.openBytes", "Open Bytes", [], None, "{name, base64, askProfiles?, profiles? (as file.open)} — DesignCraft JSON, an IDML package or an InDesign .indd/.indt → {index, warnings, colorProfiles, profileQuestions? (as file.open)}", always, file_open_bytes),
        cmd!(noundo "file.openPackage", "Open Package", [], None,
            "{files: [{path, base64}], askProfiles?, profiles? (as file.open)} — a package folder handed over as files (the web build can't look beside a file): opens its document (DesignCraft, IDML or InDesign; the one nearest the top) with the fonts of the `Document Fonts` folder beside it, for that document alone (as file.open loads them beside a file). A zip of a package given to file.openBytes opens the same way → {index, document: its path, documentFonts: faces loaded, warnings, colorProfiles, profileQuestions? (as file.open)}",
            always, super::package::file_open_package),
        cmd!(noundo "font.loadDocumentFonts", "Load Document Fonts", [], None,
            "{files: [{path, base64}], index?} — the font files (.ttf, .otf, .ttc, .otc) of a folder handed over become the own fonts of document `index` (default: the active one; it stays active), in place of any it had: those in a `Document Fonts` folder among the files, else all of them. For a document opened by itself in a browser, which can't look beside it. Not an edit. When no font among them loads, an error naming why each was skipped, and the document keeps the fonts it had → {documentFonts: faces loaded, warnings: files skipped}",
            has_doc, super::package::load_document_fonts),
        cmd!(noundo "file.openRecent", "Open Recent File", [], None,
            "{index, askProfiles?, profiles? (as file.open)} — reopen entry `index` of File › Open Recent (as file.open); a file that is gone is an error and stays listed",
            has_recent, file_open_recent),
        cmd!(query "file.recentFiles", "Recent Files", [], None, "{} → [{path, name, exists}] File › Open Recent, most recent first", always, |s, _| {
            Ok(Value::Array(s.prefs.recent_files.iter().map(|p| recent_entry(p)).collect()))
        }),
        cmd!(noundo "file.clearRecent", "Clear Recent Files", ["File", "Open Recent"], None, "{} — empty File › Open Recent", has_recent, |s, _| {
            s.prefs.recent_files.clear();
            ok()
        }),
        cmd!(noundo "file.save", "Save", ["File"], Some("Cmd+S"), "{path?, allowLoss?} — a `.idml` path is written as IDML (images embedded; refused when IDML can't keep some of the document, see file.idmlLosses, unless allowLoss); any other `path` without the .designcraft extension gets it → {path: the file written, bytes, warnings}; own-file writes refuse with onDiskChanged if disk contents changed, or diskVersionUnavailable when verification is unavailable. Save As to a different path keeps the edits", has_doc, file_save),
        cmd!(noundo "file.saveAs", "Save As…", ["File"], Some("Cmd+Shift+S"), "{path, allowLoss?} — a `.idml` path is written as IDML (images embedded; refused when IDML can't keep some of the document, see file.idmlLosses, unless allowLoss); any other path without the .designcraft extension gets it → {path: the file written, bytes, warnings}; own-file writes refuse with onDiskChanged if disk contents changed, or diskVersionUnavailable when verification is unavailable. Save As to a different path keeps the edits", has_doc, file_save),
        cmd!(noundo "file.saveACopy", "Save a Copy…", ["File"], None, "{path, embedLinks?: copy every linked file in (fails when one is missing or changed), allowLoss?} — writes the document without changing which file it is or its unsaved state; a `.idml` path is written as IDML (refused when IDML can't keep some of the document, unless allowLoss), any other without the .designcraft extension gets it → {path: the file written, bytes, warnings}; own-file writes refuse with onDiskChanged if disk contents changed, or diskVersionUnavailable when verification is unavailable. Save As to a different path keeps the edits", has_doc, file_save_a_copy),
        cmd!(query "file.idmlLosses", "IDML Losses", [], None,
        "{} → {editorialNotes, endnotes, hyphenationExceptions, brokenCellLinks, colorProfiles: bool, outputSettings, inkSettings, removedWords, composeUsing: bool}: what saving the document as IDML would lose (editorial notes, hyphenation exceptions, the document's colour profiles and intents, the print and density settings of inks without a spot swatch, and the document's removed words aren't written; endnotes become plain text in the endnote frame; brokenCellLinks counts the table cells whose broken style link isn't written, so they follow their table style again; output settings stored with the document aren't written, outputSettings counting the kinds stored; `composeUsing` is true when Compose Using isn't both lists, which IDML doesn't keep). A `.idml` save refuses while any count is non-zero or a flag is true, unless allowLoss",
        has_doc, |s, _| {
            let lost = designcraft_idml::unwritten(&s.doc()?.doc);
            Ok(json!({
                "editorialNotes": lost.editorial_notes,
                "endnotes": lost.endnotes,
                "hyphenationExceptions": lost.hyphenation_exceptions,
                "brokenCellLinks": lost.broken_cell_links,
                "colorProfiles": lost.color_profiles,
                "outputSettings": lost.output_settings,
                "inkSettings": lost.ink_settings,
                "removedWords": lost.removed_words,
                "composeUsing": lost.compose_using,
            }))
        }),
        cmd!(noundo "file.revert", "Revert", ["File"], None, "{} — back to the last saved version (not undoable)", can_revert, file_revert),
        cmd!(query "file.recovery.list", "Recovery Data", [], None, "{dir?} → [{uid, path, title, saved}] unsaved documents left by a crash (default: the session's recovery folder)", always, |s, p| {
            let dir = recovery_dir(s, p, FolderAccess::Read)?;
            Ok(Value::Array(crate::recovery::list(&dir).into_iter().map(|(uid, mut m)| { m["uid"] = json!(uid); m }).collect()))
        }),
        cmd!(noundo "file.recovery.save", "Save Recovery Data", [], None,
            "{dir?, background?} — write the unsaved documents that changed since their last checkpoint to the recovery folder (the app does this on a timer; `background` queues the writes and returns at once) → {saved} or {queued}; each counts the documents written or queued by this call, so it is 0 when every unsaved document's checkpoint is already current",
            always, |s, p| {
            let background = match p.get("background") {
                None | Some(Value::Null) => false,
                Some(v) => v.as_bool().ok_or_else(|| bad("file.recovery.save", "`background` must be true or false"))?,
            };
            let dir = recovery_dir(s, p, FolderAccess::Write)?;
            if background {
                return Ok(json!({"queued": crate::recovery::start_tracked(s, &dir)?}));
            }
            Ok(json!({"saved": crate::recovery::save_tracked(s, &dir)?}))
        }),
        cmd!(query "file.recovery.progress", "Recovery Progress", [], None,
            "{} → {written, busy, errors} recovery data queued in the background has been written", always, |s, _| {
            let done = crate::recovery::finished(s);
            Ok(json!({"written": done.written, "busy": done.busy, "errors": done.errors}))
        }),
        cmd!(noundo "file.recovery.open", "Recover Documents", [], None, "{dir?} — reopen documents left in the recovery folder (unsaved)", always, |s, p| {
            // Reopening removes the entries it read.
            let dir = recovery_dir(s, p, FolderAccess::ReadWrite)?;
            Ok(json!({"opened": crate::recovery::open(s, &dir)?}))
        }),
        cmd!(query "file.serialize", "Serialize", [], None, "{} → {base64, bytes, warnings} the .designcraft file (on the web, linked files stay links, with a warning)", has_doc, |s, _| {
            let st = s.doc()?;
            // Preview fill is session state. Serialize the unfilled template.
            let doc = st.preview_stash.as_deref().unwrap_or(st.doc.as_ref());
            let proxied = crate::cmd::native_links::with_proxies(doc, || false);
            let doc = proxied.as_ref().unwrap_or(doc);
            let bytes = to_bytes(doc)?;
            let warnings = crate::cmd::native_links::web_save_warnings(doc);
            Ok(json!({"base64": base64_encode(&bytes), "bytes": bytes.len(), "warnings": warnings}))
        }),
        cmd!(noundo "file.close", "Close", ["File"], Some("Cmd+W"), "{index?}", has_doc, |s, p| {
            let i = p.get("index").and_then(Value::as_u64).map(|v| v as usize).or(s.active_index()).unwrap_or(0);
            s.close_document(i);
            ok()
        }),
        cmd!(noundo "file.activate", "Activate Document", [], None, "{index}", has_doc, |s, p| {
            s.set_active(p.get("index").and_then(Value::as_u64).unwrap_or(0) as usize);
            ok()
        }),
        cmd!(noundo "file.reorder", "Reorder Documents", [], None,
        "{order: [uid, …]} — the open documents' uids in their new tab order (a permutation of the open documents; the active document stays active). Unknown, repeated or missing uids are refused and nothing changes → {active: active document index or null, order: [uid]}",
        any_document, |s, p| {
            let Some(order) = p.get("order").and_then(Value::as_array) else {
                return Err(bad("file.reorder", "`order` must be a list of the open documents' uids"));
            };
            let mut uids = Vec::with_capacity(order.len());
            for v in order {
                let Some(uid) = v.as_u64() else {
                    return Err(bad("file.reorder", "`order` must list document uids as numbers"));
                };
                uids.push(uid);
            }
            s.reorder_documents(&uids)?;
            Ok(json!({
                "active": s.active_index(),
                "order": s.documents().iter().map(|d| d.uid).collect::<Vec<_>>(),
            }))
        }),
        cmd!(query "snippet.export", "Export Selection as Snippet", ["File", "Export"], None,
            "{path?} — the selected items (with their stories, styles and images) as a .designcraft snippet; no path: {base64}", crate::cmd::has_selection, snippet_export),
        cmd!(query "place.styles", "Import Options: Styles", [], None,
        "{path | base64, name} → {paragraph: [name], character: [name], conflicts: [name]} — the styles a Word/RTF file brings (for styleMap / styleConflicts)",
        has_doc, |s, p| {
            let source = read_source(p)?;
            let imp = designcraft_textimport::import(&source.name, &source.bytes).map_err(|e| bad("place.styles", e.to_string()))?;
            let st = &s.doc()?.doc.styles;
            let conflicts: Vec<&str> = imp
                .para_styles
                .iter()
                .filter(|x| st.para(&x.name).is_some())
                .chain(imp.char_styles.iter().filter(|x| st.char_style(&x.name).is_some()))
                .map(|x| x.name.as_str())
                .collect();
            Ok(json!({"paragraph": imp.para_styles.iter().map(|x| &x.name).collect::<Vec<_>>(), "character": imp.char_styles.iter().map(|x| &x.name).collect::<Vec<_>>(), "conflicts": conflicts}))
        }),
        cmd!(query "place.sheets", "Spreadsheet Import Options: Sheets", [], None,
        "{path | base64, name} → {format: xlsx|xls|ods, sheets: [{name, hidden, usedRange: \"A1:G15\" | null}], names: [{name, sheet: the sheet it is scoped to | null (workbook-wide), range: \"Sheet1!A1:G15\"}], formatting, pictures, hiddenCells} — the worksheets (chart and dialog sheets left out) and the range names that are one rectangular range (hidden names left out) of a workbook, for file.place's `sheet`; formatting, pictures and hiddenCells say what the format gives (false for .ods)",
        has_doc, |_, p| {
            let source = read_source(p)?;
            if !designcraft_textimport::is_spreadsheet(&source.name, &source.bytes) {
                return Err(bad("place.sheets", "not a spreadsheet"));
            }
            let info = designcraft_textimport::sheets(&source.name, &source.bytes).map_err(|e| bad("place.sheets", e.to_string()))?;
            let sheets: Vec<Value> = info.sheets.iter().map(|x| json!({"name": x.name, "hidden": x.hidden, "usedRange": x.used_range})).collect();
            let names: Vec<Value> = info.names.iter().map(|x| json!({"name": x.name, "sheet": x.sheet, "range": x.range})).collect();
            Ok(json!({"format": info.format, "sheets": sheets, "names": names, "formatting": info.formatting, "pictures": info.pictures, "hiddenCells": info.hidden_cells}))
        }),
        cmd!(
            "snippet.place",
            "Place Snippet",
            [],
            None,
            "{path | base64, spread?, x?, y?} → {ids, droppedActions?: button actions the copies lost because what they act on is not in the snippet} — items keep their positions unless x/y given (top-left)",
            has_doc,
            snippet_place
        ),
        cmd!(
            "place.load",
            "Load Place Cursor",
            [],
            None,
            "{path | base64, name?, files?: [{path | base64, name?, embed?}], append? (keep the images already loaded and queue these after them), embed? (keep every image's bytes in the document; default: images read from a path link to their files)} — load up to 1000 images into the place cursor, in order (then click/drag with the placeGun tool)",
            has_doc,
            place_load
        ),
        cmd!(
            "place.drop",
            "Place Loaded Graphic",
            [],
            None,
            "{spread?, x, y, rect?: [x0,y0,x1,y1], frame?: id, story?, table?, row?, col? (all four or none: a table cell; an empty or graphic cell becomes a graphic cell, a cell with text gets an inline anchored graphic), pos?: cell text byte for an inline graphic (default: the end of the cell's text)}",
            has_doc,
            place_drop
        ),
        cmd!(
            "place.grid",
            "Place Image Grid",
            [],
            None,
            "{spread?, rect: [x0,y0,x1,y1], columns?: 1, rows?: 1, gutter?: 6, columnGutter?, rowGutter?} — place queued images in row order",
            has_doc,
            place_grid
        ),
        cmd!(
            "place.contactSheet",
            "Place Contact Sheet",
            ["File"],
            None,
            "{columns?: 3, rows?: 4, gutter?: 6, columnGutter?, rowGutter?, margin?: 36} — place all loaded images on new pages",
            has_doc,
            place_contact_sheet
        ),
        cmd!(noundo "place.skip", "Skip Loaded Image", [], None, "{} — drops the current loaded image without placing it and loads the next; the last one ends placing", has_doc, place_skip),
        cmd!(noundo "place.cycle", "Cycle Loaded Images", [], None, "{dir: 1|-1} — makes the next (1) or previous (-1) loaded image the current one", has_doc, place_cycle),
        cmd!(noundo "place.cancel", "Cancel Image Placement", [], None, "{} — clears every loaded image", has_doc, |s, _| {
            s.loaded = None;
            s.loaded_queue.clear();
            s.set_tool("selection");
            ok()
        }),
        cmd!(
            "file.place",
            "Place…",
            ["File"],
            Some("Cmd+D"),
            "{path?|base64?, name?, embed? (keep the file's bytes in the document; default: a graphic placed from a path links to its file, base64 bytes and the web always embed), frame?: id (place into), spread?, x?, y?, width?: finite number > 0 (null: absent), height? (video/audio), pdfPage?: n (1-based, Image Import Options), pdfCrop?: crop|art|trim|bleed|media|contentVisible|contentAll (the box the graphic shows; `width` is the whole page's), loadCursor? (with no frame to fill and no x/y, an image loads into the place cursor, as File › Place), append? (with loadCursor: queue the image after those already loaded instead of replacing them), layoutPage?: n (IDML / .designcraft: that page's objects as a group; the result's droppedActions? counts the button actions they lost because what they act on was not placed), page?, rect?: [x0,y0,x1,y1] (text: a new frame there), autoflow? (threads one frame per page column from the first frame on, adding pages until the text fits), removeStyles?, styleMap?: {imported name: document style} (for the paragraph and the character style of that name, each where the document has the target in its kind; a style without one is imported), styleConflicts?: useExisting|redefine|autoRename, link? (keep the file linked in the Links panel; default: the linkTextFiles preference), sheet?: {sheet? (a worksheet by its exact name; default: the first), range? (\"A1:G15\", \"B3\" or a range name; default: the used range), hidden? (include hidden rows and columns; default true), table?: formatted|unformatted|tabbedText|formattedOnce (default unformatted; formattedOnce: Update Link changes only the cell texts), tableStyle? (with unformatted; default [Basic Table]), align?: current|left|center|right (default current), pictures? (pictures in or over cells become graphic cells; default false), decimals?: 0-15 (fraction digits numbers keep; default: as the spreadsheet's General form shows them), quotes? (typographer's quotes in text cells; default false)} (Spreadsheet Import Options; other files ignore it; place.sheets lists a workbook's sheets and range names), colorProfile?: default|embedded|profile name, renderingIntent?: document|perceptual|relative|saturation|absolute (raster images only, not with loadCursor; without them the Color Settings policy for the image's colour model applies)} — places an image into `frame` when given; otherwise any explicit x/y/spread/width creates a new frame; otherwise uses the selected empty or graphic frame, or creates a new frame; text files (.txt, .docx, .rtf, .md) and spreadsheets (.xlsx, .xls, .ods) go into the insertion point, the selected frame or a new frame on `page`/`rect`; with the insertion point or a text selection in a table cell, into that cell, where every table (a spreadsheet's too) becomes tabbed text: one paragraph per row, cells joined by tabs. Text placed at an insertion point or in a cell is not linked (a warning says so) → for text, {story, pagesAdded, overset, warnings, cell?: {table, row, col} when it went into a cell}",
            has_doc,
            file_place
        ),
    ]
}
