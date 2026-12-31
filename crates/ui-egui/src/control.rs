//! Programmatic control of the running app (agents, tests, MCP).
//!
//! Methods (JSON-lines over the host's transport):
//! - `engine.execute {command, params}` / `ui.menu.invoke {command|id, params}`: run any command
//! - `engine.commands`: engine + UI commands with enablement
//! - `document.inspect`: document summary; `ui.inspect`: UI state
//! - `ui.docking`: the panel layout in use and the focused panel
//! - `ui.menu.list`: flattened menu tree
//! - `ui.tool.select {tool}`, `ui.tool.list`
//! - `ui.pointer {events:[{kind: down|drag|up|move|doubleclick, x, y, space?: "doc"|"screen", mods?}], mods?}`:
//!   drive the active tool through the same path as the mouse; an event's `mods` replace the request's
//! - `ui.key {key, shift?, alt?, cmd?}`: synthetic keyboard input
//! - `ui.clipboard.set {text}` / `ui.clipboard.get`: the clipboard control requests copy to and paste
//!   from, in place of the system clipboard (another application's copy; what Copy and Cut wrote)
//! - `ui.text {text}`: insert at the explicit caret, or type into a focused UI field
//! - `ui.ime {preedit?, active?: [start, end], commit?}`: input method events, as the system IME
//!   sends them (marked text with its converting clause in characters, then the committed text)
//! - `ui.move {x, y}` / `ui.click {x, y, button?, count?, mods?}` / `ui.drag {x, y, toX, toY, steps?, mods?, modsAt?}`:
//!   real egui pointer input in screen points (reaches every widget: panels, flyouts, dialogs);
//!   `modsAt: [{step, mods}]` changes the held modifiers from a drag step on
//! - `ui.set {brightness?, theme?, appearanceMode?, contrast?, motion?, scope?, panel?, dockTab?, rulers?, outline?, …}`
//! - `ui.dialog.set {field, value}` / `ui.dialog.confirm` / `ui.dialog.cancel`
//! - `ui.resize {width, height}`, `ui.focus`, `ui.screenshot {path?, inline?}` (`inline`: the PNG in the reply as `pngBase64`)
//! - `ui.render {path?, scale?}`: render the active artboard headlessly (PNG)
//! - `app.open {path}` / `app.save {path?}` / `app.export {path, page?, scale?}` (PNG) / `app.quit`
//! - `agent.folders`: the folders an agent's requests may open and save files in (`crate::agents`)

use std::sync::Arc;
use std::sync::mpsc::Sender;

use designcraft_engine::file_access::AutomationRoots;

use designcraft_tools::{Mods, PointerEvent, PointerKind};
use serde_json::{Value, json};

use crate::DesignApp;
use crate::canvas::Xf;
use crate::menus;

pub type ControlResponse = Value;

pub struct ControlRequest {
    pub method: String,
    pub params: Value,
    pub reply: Sender<ControlResponse>,
    /// An agent's request through the ArtCraft Launcher's switch (`crate::agents`): what it may
    /// do. `None` for the person's own channel (`--control`).
    pub agent: Option<Arc<AgentScope>>,
}

/// What an agent's requests may do in the open window: the files they, and the input they queue
/// while it is applied, read and write stay inside `roots` (the agent folders, checked as a
/// headless agent session checks them).
pub struct AgentScope {
    pub roots: Arc<AutomationRoots>,
    /// The `agent_folders` answer: the folders the requests may use.
    pub folders: Value,
}

/// The control method `designcraft-cli mcp`'s `agent_folders` tool calls.
pub const AGENT_FOLDERS_METHOD: &str = "agent.folders";

/// The UI commands an agent's request may not run: the agent settings choose the agent folders.
const NOT_FOR_AGENTS: &[&str] = &["app.agentSettings"];

impl ControlRequest {
    pub fn new(method: impl Into<String>, params: Value) -> (Self, std::sync::mpsc::Receiver<ControlResponse>) {
        let (tx, rx) = std::sync::mpsc::channel();
        (Self { method: method.into(), params, reply: tx, agent: None }, rx)
    }

    /// An agent's request answered on `reply`, which may do what `scope` allows.
    pub fn for_agent(method: String, params: Value, reply: Sender<ControlResponse>, scope: Arc<AgentScope>) -> Self {
        Self { method, params, reply, agent: Some(scope) }
    }
}

/// The `agent_folders` answer on the person's own channel (`--control`), which isn't confined.
fn unrestricted_folders() -> Value {
    json!({
        "read_folder": null,
        "write_folder": null,
        "unrestricted": true,
        "note": "This channel was opened with --control: its file commands open and save wherever the user can.",
    })
}

/// An agent's request that names a file to write or a command it may not run: `Err` says why.
/// `ui.screenshot` writes its file after the frame, outside the request, so its path is checked
/// here; the other methods' files go through the engine's checks while the request runs.
fn agent_refuses(method: &str, p: &Value, scope: &AgentScope) -> Result<(), String> {
    let command = p.get("command").or_else(|| p.get("id")).and_then(Value::as_str);
    if matches!(method, "engine.execute" | "ui.menu.invoke" | "command")
        && let Some(id) = command.filter(|id| NOT_FOR_AGENTS.contains(id))
    {
        return Err(format!("`{id}` changes what agents may do; only the person can run it, in Preferences"));
    }
    if method == "ui.screenshot"
        && let Some(path) = p.get("path").and_then(Value::as_str)
    {
        scope.roots.check(path, designcraft_engine::file_access::Access::Write)?;
    }
    Ok(())
}

pub enum Outcome {
    Done(Value),
    /// A `ui.screenshot`, captured after the frame: written to `path`, or in the reply when `inline`.
    Screenshot {
        path: Option<String>,
        inline: bool,
    },
}

fn ok(v: Value) -> Outcome {
    Outcome::Done(json!({"ok": true, "result": v}))
}
fn err(e: impl std::fmt::Display) -> Outcome {
    Outcome::Done(json!({"ok": false, "error": e.to_string()}))
}
fn wrap(r: Result<Value, String>) -> Outcome {
    match r {
        Ok(v) => ok(v),
        Err(e) => err(e),
    }
}

pub fn all_commands(app: &DesignApp) -> Value {
    let mut v: Vec<Value> = app.session.commands().into_iter().map(|c| serde_json::to_value(c).unwrap_or_default()).collect();
    for (id, label, sc, params) in crate::menus::UI_COMMANDS {
        v.push(json!({"id": id, "label": label, "shortcut": sc, "params": params, "enabled": crate::menus::enabled(app, id), "ui": true}));
    }
    Value::Array(v)
}

/// The Transform fields' rects from the last pass: `{"x": [left, top, width, height], …}`, empty unless a selection
/// shows the Transform section.
fn framework_transform(app: &DesignApp) -> Value {
    crate::framework_transform::inspect(app)
}

/// The Opacity row's field rects from the last pass, as [`framework_transform`] gives the Transform fields'.
fn framework_opacity(app: &DesignApp) -> Value {
    crate::framework_opacity::inspect(app)
}

/// `ui.set`'s result so far, with the next part's: every failing part's error is kept, joined in order.
fn both(r: Result<Value, String>, next: Result<Value, String>) -> Result<Value, String> {
    match (r, next) {
        (Err(a), Err(b)) => Err(format!("{a}; {b}")),
        (Err(e), Ok(_)) | (Ok(_), Err(e)) => Err(e),
        (Ok(_), Ok(v)) => Ok(v),
    }
}

/// `ui.set`'s interface theme parts (`brightness`, `theme`, `appearanceMode`, `contrast`, `motion`), for the suite or
/// (`scope: "app"`) DesignCraft alone, each with `scope` when given. A null value is no value and is skipped, except
/// `theme: null` with a scope, which clears that scope's theme. Every failing part's error is in the reply.
fn set_theme(app: &mut DesignApp, p: &Value) -> Result<(), String> {
    let scope = p.get("scope").cloned().unwrap_or(Value::Null);
    let mut result = Ok(Value::Null);
    for (key, command, param) in [
        ("brightness", "window.brightness", "brightness"),
        ("theme", "window.theme", "theme"),
        ("appearanceMode", "window.appearanceMode", "mode"),
        ("contrast", "window.contrast", "contrast"),
        ("motion", "window.motion", "motion"),
    ] {
        let Some(value) = p.get(key) else { continue };
        if value.is_null() && !(key == "theme" && !scope.is_null()) {
            continue;
        }
        let mut params = json!({ param: value });
        if !scope.is_null() {
            params["scope"] = scope.clone();
        }
        result = both(result, app.run(command, params));
    }
    result.map(drop)
}

pub fn inspect(app: &DesignApp, ctx: &egui::Context) -> Value {
    let r = ctx.content_rect();
    json!({
        "tool": app.session.tool_id(),
        "ui": serde_json::to_value(&app.ui).unwrap_or_default(),
        // The set of controls the Control panel shows: page, text, table or object.
        "controlBar": {"mode": crate::selection_context::control_bar_mode(app).id()},
        "view": app.view().map(|v| serde_json::to_value(v).unwrap_or_default()),
        "canvasRect": app.canvas_rect.map(|c| json!([c.left(), c.top(), c.width(), c.height()])),
        "docking": crate::panel_docking::inspect(app, ctx),
        "window": [r.width(), r.height()],
        "documents": app
            .session
            .documents()
            .iter()
            .map(|d| {
                let mut v = json!({"title": d.title(), "dirty": d.is_dirty()});
                if app.session.new_document_preview() == Some(d.uid) {
                    v["preview"] = json!(true);
                }
                v
            })
            .collect::<Vec<_>>(),
        "currentPage": crate::canvas::current_page(app),
        // The document page a press or a jump targeted, while it holds.
        "targetPage": crate::canvas::targeted_page(app),
        // View › Show Hidden Spreads of the current view.
        "showHiddenSpreads": crate::canvas::shows_hidden_spreads(app),
        "separations": crate::separations::inspect(app),
        "dialog": app.ui.dialog.as_ref().map(|d| serde_json::to_value(d).unwrap_or_default()),
        "activeDocument": app.session.active_index(),
        // The interface theme: `window.appearance`'s report.
        "appearance": app.appearance.report(),
        "perf": {"frameMs": app.perf.frame_ms, "renderMs": app.perf.render_ms, "fps": app.perf.fps, "patches": app.canvas.patches},
        // The Transform fields' rects, as the craft UI framework laid them out.
        "frameworkTransform": framework_transform(app),
        // The Opacity row's rects: the field, the chevron and the slider.
        "frameworkOpacity": framework_opacity(app),
        // The rows selected in the list panels for the active document, in pick order.
        "listSelections": app.ui.lists.report(app.session.active()),
    })
}

fn key_from(name: &str) -> Option<egui::Key> {
    egui::Key::from_name(name).or(match name.to_ascii_lowercase().as_str() {
        "enter" | "return" => Some(egui::Key::Enter),
        "esc" | "escape" => Some(egui::Key::Escape),
        "delete" => Some(egui::Key::Delete),
        "backspace" => Some(egui::Key::Backspace),
        "left" => Some(egui::Key::ArrowLeft),
        "right" => Some(egui::Key::ArrowRight),
        "up" => Some(egui::Key::ArrowUp),
        "down" => Some(egui::Key::ArrowDown),
        "space" => Some(egui::Key::Space),
        "tab" => Some(egui::Key::Tab),
        _ => None,
    })
}

// Retain room for the existing maximum drag (10,000 moves plus move/down/up), but
// bound the whole gesture and already queued input before generating any events.
const MAX_PENDING_POINTER_EVENTS: usize = 10_003;

fn pointer_counts(p: &Value, drag: bool, pending: usize) -> Result<(u64, u64), String> {
    let positive = |name: &str, default: u64| match p.get(name) {
        None => Ok(default),
        Some(v) => v.as_u64().filter(|n| *n > 0).ok_or_else(|| format!("`{name}` must be a positive integer")),
    };
    let count = positive("count", 1)?;
    if count > 255 {
        return Err("`count` must be an integer from 1 through 255".into());
    }
    let steps = if drag { positive("steps", 8)? } else { 0 };
    // One initial move, two button events per click, and each drag step. Check the
    // arithmetic too: hostile counts must never overflow into a small budget.
    let events = count.checked_mul(2).and_then(|n| n.checked_add(steps)).and_then(|n| n.checked_add(1));
    let available = MAX_PENDING_POINTER_EVENTS.saturating_sub(pending) as u64;
    if events.is_none_or(|n| n > available) {
        return Err(format!("pointer input would exceed the {MAX_PENDING_POINTER_EVENTS} pending-event limit"));
    }
    Ok((count, steps))
}

/// Read a `mods` object: `shift`, `alt`, `cmd`, `ctrl` and (for `ui.pointer` only) `space`, each a
/// boolean. An unknown key or a non-boolean value is an error, never a silent default.
fn parse_mods(v: &Value, allow_space: bool) -> Result<Mods, String> {
    let Some(map) = v.as_object() else { return Err("`mods` must be an object".into()) };
    let mut m = Mods::default();
    for (key, value) in map {
        let on = value.as_bool().ok_or_else(|| format!("`mods.{key}` must be true or false"))?;
        match key.as_str() {
            "shift" => m.shift = on,
            "alt" => m.alt = on,
            "cmd" => m.cmd = on,
            "ctrl" => m.ctrl = on,
            "space" if allow_space => m.space = on,
            other => return Err(format!("unknown modifier `{other}` in `mods`")),
        }
    }
    Ok(m)
}

fn egui_mods(m: Mods) -> egui::Modifiers {
    egui::Modifiers { alt: m.alt, ctrl: m.ctrl, shift: m.shift, mac_cmd: m.cmd && cfg!(target_os = "macos"), command: m.cmd }
}

/// The modifiers a `ui.click` / `ui.drag` holds: `mods` from the press, and `modsAt` entries (`ui.drag` only), each from its
/// drag step on. Steps run from 0 (the press) through `steps` (the last move before the release)
/// and must increase.
struct HeldMods {
    base: Mods,
    at: Vec<(u64, Mods)>,
    /// Whether `mods` or `modsAt` was given. The top-level flags alone only mark the button
    /// events, as they always have, and send egui no modifier change.
    announce: bool,
}

impl HeldMods {
    fn parse(p: &Value, drag: bool, steps: u64) -> Result<Self, String> {
        let base = match p.get("mods") {
            Some(v) => parse_mods(v, false)?,
            None => {
                let b = |n: &str| p.get(n).and_then(Value::as_bool).unwrap_or(false);
                Mods { shift: b("shift"), alt: b("alt"), cmd: b("cmd"), ctrl: b("ctrl"), space: false }
            }
        };
        let mut at = Vec::new();
        if let Some(list) = p.get("modsAt") {
            if !drag {
                return Err("`modsAt` applies to `ui.drag` only".into());
            }
            let Some(list) = list.as_array() else { return Err("`modsAt` must be a list of {step, mods}".into()) };
            for entry in list {
                let Some(map) = entry.as_object() else { return Err("each `modsAt` entry must be {step, mods}".into()) };
                if let Some(extra) = map.keys().find(|k| !matches!(k.as_str(), "step" | "mods")) {
                    return Err(format!("unknown key `{extra}` in a `modsAt` entry"));
                }
                let step = map.get("step").and_then(Value::as_u64).ok_or("each `modsAt` entry needs an integer `step`")?;
                if step > steps {
                    return Err(format!("`modsAt` step {step} is past the last drag step {steps}"));
                }
                if at.last().is_some_and(|(prev, _)| step <= *prev) {
                    return Err("`modsAt` steps must increase".into());
                }
                at.push((step, parse_mods(map.get("mods").ok_or("each `modsAt` entry needs `mods`")?, false)?));
            }
        }
        Ok(Self { base, at, announce: p.get("mods").is_some() || p.get("modsAt").is_some() })
    }

    fn at_step(&self, step: u64) -> egui::Modifiers {
        egui_mods(self.at.iter().rev().find(|(s, _)| *s <= step).map_or(self.base, |(_, m)| *m))
    }
}

/// Handle one control request. Commands it runs leave the user's system clipboard alone.
pub fn handle(app: &mut DesignApp, ctx: &egui::Context, req: &ControlRequest) -> Outcome {
    if req.method == AGENT_FOLDERS_METHOD {
        return ok(req.agent.as_ref().map_or_else(unrestricted_folders, |scope| scope.folders.clone()));
    }
    if let Some(scope) = &req.agent
        && let Err(e) = agent_refuses(&req.method, &req.params, scope)
    {
        return err(e);
    }
    app.install_clipboard_guard(ctx);
    let was = std::mem::replace(&mut app.in_control, true);
    let selections = crate::canvas::hidden::Before::of(app);
    let out = handle_request(app, ctx, req);
    crate::canvas::hidden::note_automated(app, &selections);
    app.in_control = was;
    out
}

/// `ui.pointer`: canvas-space pointer events straight to the tool. Each event holds its own
/// `mods`, else the request's `mods`; every event is read before the first one runs.
fn control_pointer(app: &mut DesignApp, ctx: &egui::Context, p: &Value) -> Outcome {
    let Some(events) = p.get("events").and_then(Value::as_array) else { return err("missing `events`") };
    let base_mods = match p.get("mods").map(|m| parse_mods(m, true)).transpose() {
        Ok(m) => m.unwrap_or_default(),
        Err(e) => return err(e),
    };
    let view = app.view_info();
    let xf = app.canvas_rect.zip(app.view().copied()).map(|(rect, v)| Xf::new(rect, &v));
    let mut parsed = Vec::with_capacity(events.len());
    for e in events {
        let kind = match e.get("kind").and_then(Value::as_str).unwrap_or("") {
            "down" => PointerKind::Down,
            "drag" => PointerKind::Drag,
            "up" => PointerKind::Up,
            "move" => PointerKind::Move,
            "doubleclick" | "dblclick" => PointerKind::DoubleClick,
            other => return err(format!("unknown pointer kind `{other}`")),
        };
        let x = e.get("x").and_then(Value::as_f64).unwrap_or(0.0);
        let y = e.get("y").and_then(Value::as_f64).unwrap_or(0.0);
        let pos = if e.get("space").and_then(Value::as_str) == Some("screen") {
            match xf {
                Some(xf) => xf.to_canvas(egui::pos2(x as f32, y as f32)),
                None => return err("no canvas yet"),
            }
        } else {
            designcraft_geom::Point::new(x, y)
        };
        let mods = match e.get("mods").map(|m| parse_mods(m, true)).transpose() {
            Ok(m) => m.unwrap_or(base_mods),
            Err(e) => return err(e),
        };
        let clicks = e.get("clicks").and_then(Value::as_u64).map_or(1, |n| n.clamp(1, 255) as u8);
        parsed.push(PointerEvent { kind, pos, mods, clicks });
    }
    let mut last = None;
    for event in &parsed {
        if let Err(e) = app.session.pointer(event, view) {
            return err(e);
        }
        app.after_engine();
        last = Some((event.pos, event.mods));
    }
    ctx.request_repaint();
    // The tool's cursor where the last event was.
    let cursor = last.map(|(pos, mods)| app.session.cursor(pos, mods, view));
    wrap(app.run("document.inspect", json!({})).map(|d| json!({"selection": d["selection"], "tool": app.session.tool_id(), "cursor": cursor})))
}

/// `ui.click` and `ui.drag`: screen-space pointer input through egui itself, which reaches every widget.
///
/// Held modifiers reach egui as `ModifiersChanged` events ahead of the pointer event they first
/// apply to, as a real key press does, and are released after the gesture.
fn control_click(app: &mut DesignApp, ctx: &egui::Context, req: &ControlRequest) -> Outcome {
    let p = &req.params;
    let s = |k: &str| p.get(k).and_then(Value::as_str);
    let drag = req.method == "ui.drag";
    let pending = app.control_synthetic.len().saturating_add(app.synthetic.len());
    // Screen-space (egui points) pointer input through egui itself: reaches every widget.
    let (count, steps) = match pointer_counts(p, drag, pending) {
        Ok(counts) => counts,
        Err(e) => return err(e),
    };
    let held = match HeldMods::parse(p, drag, steps) {
        Ok(h) => h,
        Err(e) => return err(e),
    };
    let f = |k: &str| p.get(k).and_then(Value::as_f64).unwrap_or(0.0) as f32;
    let button = match s("button") {
        Some("right") | Some("secondary") => egui::PointerButton::Secondary,
        Some("middle") => egui::PointerButton::Middle,
        _ => egui::PointerButton::Primary,
    };
    let a = egui::pos2(f("x"), f("y"));
    let end = if drag { egui::pos2(f("toX"), f("toY")) } else { a };
    let mut events = Vec::new();
    // What egui was last told. With `mods` or `modsAt` the first call always tells it, NONE
    // included, so a modifier held by something else (a real key) cannot reach the gesture.
    let mut shown: Option<egui::Modifiers> = None;
    let mut hold = |events: &mut Vec<egui::Event>, step: u64| {
        let m = held.at_step(step);
        if held.announce && shown != Some(m) {
            events.push(egui::Event::ModifiersChanged(m));
            shown = Some(m);
        }
        m
    };
    let modifiers = hold(&mut events, 0);
    events.push(egui::Event::PointerMoved(a));
    events.push(egui::Event::PointerButton { pos: a, button, pressed: true, modifiers });
    if drag {
        for i in 1..=steps {
            hold(&mut events, i);
            let t = i as f32 / steps as f32;
            events.push(egui::Event::PointerMoved(a + (end - a) * t));
        }
    }
    let modifiers = held.at_step(steps);
    events.push(egui::Event::PointerButton { pos: end, button, pressed: false, modifiers });
    for _ in 1..count {
        events.push(egui::Event::PointerButton { pos: end, button, pressed: true, modifiers });
        events.push(egui::Event::PointerButton { pos: end, button, pressed: false, modifiers });
    }
    if shown.is_some_and(|m| m != egui::Modifiers::NONE) {
        events.push(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
    }
    // Modifier changes are the only events `pointer_counts` did not count.
    if events.len().saturating_add(pending) > MAX_PENDING_POINTER_EVENTS {
        return err(format!("pointer input would exceed the {MAX_PENDING_POINTER_EVENTS} pending-event limit"));
    }
    app.control_synthetic.extend(events);
    ctx.request_repaint();
    ok(Value::Null)
}

/// `ui.dialog.set`: sets one field of the open dialog.
fn set_dialog_field(app: &mut DesignApp, p: &Value) -> Outcome {
    let Some(d) = app.ui.dialog.as_mut() else { return err("no dialog open") };
    let Some(field) = p.get("field").and_then(Value::as_str) else { return err("missing `field`") };
    if let Some(why) = crate::dialogs::print_dialog::field_refusal(&d.id, [field]) {
        return err(why);
    }
    if d.set_field(field, p.get("value").cloned().unwrap_or(Value::Null)) {
        app.session.reset_find_scope();
    }
    ok(serde_json::to_value(&*d).unwrap_or_default())
}

/// `ui.set {page}`: show page `abs`, refused on a hidden spread.
fn set_page(app: &mut DesignApp, abs: usize) -> Result<Value, String> {
    if let Some(refused) = crate::canvas::hidden::refusal(app, abs) {
        return Err(refused);
    }
    crate::canvas::go_to_page(app, abs);
    Ok(Value::Null)
}

fn handle_request(app: &mut DesignApp, ctx: &egui::Context, req: &ControlRequest) -> Outcome {
    let p = &req.params;
    let s = |k: &str| p.get(k).and_then(Value::as_str);
    match req.method.as_str() {
        "ui.menu.invoke" if p.get("params").is_none_or(Value::is_null) => {
            // Exactly like choosing the menu item (commands ending in "…" open their dialog).
            let Some(id) = s("command").or(s("id")) else { return err("missing `command`") };
            menus::activate(app, id, &Value::Null);
            ok(json!({"dialog": app.ui.dialog.as_ref().map(|d| d.id.clone())}))
        }
        "engine.execute" | "ui.menu.invoke" | "command" => {
            let Some(id) = s("command").or(s("id")) else { return err("missing `command`") };
            let params = p.get("params").cloned().unwrap_or(json!({}));
            let params = if params.is_null() { json!({}) } else { params };
            // A key the command's description doesn't name is an error, not a default (#776).
            if let Err(e) = designcraft_engine::check_params(id, &params) {
                return err(e.to_string());
            }
            wrap(app.run(id, params))
        }
        "engine.commands" => ok(all_commands(app)),
        "document.inspect" => wrap(app.run("document.inspect", json!({}))),
        "ui.inspect" => ok(inspect(app, ctx)),
        "ui.objectStyleWitness" => wrap(object_style_witness::control(ctx, p)),
        "ui.docking" => ok(crate::panel_docking::inspect(app, ctx)),
        "ui.menu.list" => ok(serde_json::to_value(menus::MENUS).unwrap_or_default()),
        "ui.tool.select" => wrap(app.run("tool.select", json!({"tool": s("tool").unwrap_or("")}))),
        "ui.tool.list" => ok(serde_json::to_value(designcraft_tools::TOOL_GROUPS).unwrap_or_default()),
        "ui.pointer" => control_pointer(app, ctx, p),
        "ui.key" => {
            let Some(k) = s("key").and_then(key_from) else { return err("unknown or missing `key`") };
            let b = |n: &str| p.get(n).and_then(Value::as_bool).unwrap_or(false);
            let m = egui::Modifiers {
                alt: b("alt"),
                ctrl: b("ctrl"),
                shift: b("shift"),
                mac_cmd: b("cmd") && cfg!(target_os = "macos"),
                command: b("cmd"),
            };
            app.control_synthetic.push(egui::Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: m });
            app.control_synthetic.push(egui::Event::Key { key: k, physical_key: None, pressed: false, repeat: false, modifiers: m });
            if let Some(t) = s("text") {
                app.control_synthetic.push(egui::Event::Text(t.to_string()));
            }
            ctx.request_repaint();
            ok(Value::Null)
        }
        // What Ctrl/Cmd+V delivers from the system clipboard: text, SVG markup copied in an
        // illustration app (pasted as editable paths when no text is being edited), or an image
        // (`image`: an image file as base64, pasted as a placed image).
        "ui.paste" => {
            let event = match (s("text"), s("image")) {
                (Some(text), None) => egui::Event::Paste(text.to_string()),
                (None, Some(image)) => {
                    if let Err(e) = designcraft_engine::cmd::check_pasted_base64(image) {
                        return err(format!("`image`: {e}"));
                    }
                    let bytes = designcraft_engine::cmd::base64_decode(image);
                    let Some((w, h, rgba)) = designcraft_engine::cmd::pasted_pixels(&bytes) else {
                        return err("`image` is not an image file that can be pasted");
                    };
                    let size = [w, h].map(|n| usize::try_from(n).unwrap_or(0));
                    egui::Event::PasteImage(std::sync::Arc::new(egui::ColorImage::from_rgba_unmultiplied(size, &rgba)))
                }
                (Some(_), Some(_)) => return err("give `text` or `image`, not both"),
                (None, None) => return err("missing `text` or `image`"),
            };
            app.control_synthetic.push(event);
            ctx.request_repaint();
            ok(Value::Null)
        }
        // Another application's copy: Paste commands run afterwards by control read it, until a
        // Copy or Cut under control replaces it. The system clipboard is never touched.
        "ui.clipboard.set" => {
            let Some(text) = s("text") else { return err("missing `text`") };
            app.control_clipboard.set_from_elsewhere(text.to_string());
            ok(Value::Null)
        }
        // What the control clipboard holds: the text of the last Copy or Cut under control, or of
        // `ui.clipboard.set`.
        "ui.clipboard.get" => ok(json!({"text": app.control_clipboard.text()})),
        "ui.move" => {
            let pos = egui::pos2(p.get("x").and_then(Value::as_f64).unwrap_or(0.0) as f32, p.get("y").and_then(Value::as_f64).unwrap_or(0.0) as f32);
            app.control_synthetic.push(egui::Event::PointerMoved(pos));
            ctx.request_repaint();
            ok(Value::Null)
        }
        "ui.click" | "ui.drag" => control_click(app, ctx, req),
        "ui.text" => {
            let Some(text) = s("text") else { return err("missing `text`") };
            // Focused widgets retain the synthetic keyboard route. Document automation uses
            // the explicit caret independently of the active tool, unlike ordinary typing.
            if ctx.text_edit_focused() || app.ui.dialog.is_some() || app.ui.palette.is_some() {
                app.control_synthetic.push(egui::Event::Text(text.to_string()));
                ctx.request_repaint();
                ok(Value::Null)
            } else {
                if app.session.active().is_none_or(|st| st.selection.text.is_none_or(|t| st.doc.text_story(t.story, t.cell).is_none())) {
                    return err("no valid text insertion point: use text.select or text.placeCaret first");
                }
                wrap(app.run("text.insert", json!({"text": text})))
            }
        }
        "ui.ime" => {
            let n = |v: &Value| v.as_u64().and_then(|n| usize::try_from(n).ok());
            if let Some(text) = s("preedit") {
                let active = p.get("active").and_then(Value::as_array).and_then(|a| Some(n(a.first()?)?..n(a.get(1)?)?));
                app.control_synthetic.push(egui::Event::Ime(egui::ImeEvent::Preedit { text: text.to_string(), active_range_chars: active }));
            }
            if let Some(text) = s("commit") {
                app.control_synthetic.push(egui::Event::Ime(egui::ImeEvent::Commit(text.to_string())));
            }
            ctx.request_repaint();
            ok(Value::Null)
        }
        "ui.set" => {
            let mut r = Ok(Value::Null);
            r = both(r, set_theme(app, p).map(|()| Value::Null));
            if let Some(pn) = s("panel") {
                r = both(r, app.run("window.panel", json!({"panel": pn})));
            }
            if let Some(st) = s("status") {
                app.status(st);
            }
            for (k, flag) in [
                ("rulers", "view.rulers"),
                ("frameEdges", "view.frameEdges"),
                ("guides", "view.guides"),
                ("baselineGrid", "view.baselineGrid"),
                ("documentGrid", "view.documentGrid"),
                ("textThreads", "view.textThreads"),
                ("linkBadge", "view.linkBadge"),
            ] {
                if let Some(want) = p.get(k).and_then(Value::as_bool) {
                    let cur = match k {
                        "rulers" => app.ui.rulers,
                        "frameEdges" => app.ui.frame_edges,
                        "guides" => app.ui.guides,
                        "baselineGrid" => app.ui.baseline_grid,
                        "documentGrid" => app.ui.document_grid,
                        "linkBadge" => app.ui.link_badge,
                        _ => app.ui.text_threads,
                    };
                    if cur != want {
                        r = both(r, app.run(flag, json!({})));
                    }
                }
            }
            if let Some(m) = s("screenMode") {
                r = both(r, app.run("view.screenMode", json!({"mode": m})));
            }
            if let Some(z) = p.get("zoom").and_then(Value::as_f64) {
                r = both(r, app.run("view.zoom", json!({"zoom": z})));
            }
            if let Some(page) = p.get("page").filter(|v| !v.is_null()) {
                let count = app.session.active().map_or(0, |d| d.doc.page_count());
                r = both(r, page_position(page, count).and_then(|abs| set_page(app, abs)));
            }
            if let Some(f) = s("fit") {
                r = both(r, app.run(if f == "page" { "view.fitPage" } else { "view.fitSpread" }, json!({})));
            }
            if let Some(v) = p.get("controlBar").and_then(Value::as_bool) {
                app.ui.control_bar = v;
            }
            if let Some(dock) = p.get("controlBarDock").filter(|v| !v.is_null()) {
                r = both(r, app.run("window.controlBarDock", json!({"dock": dock})));
            }
            if p.get("closePanel").is_some() {
                r = both(r, crate::panel_docking::close_visible(app).map(|_| Value::Null));
            }
            if let Some(v) = p.get("dockExpanded").and_then(Value::as_bool) {
                r = both(r, crate::panel_docking::set_iconic(app, !v));
            }
            wrap(r)
        }
        "ui.dialog.set" => set_dialog_field(app, p),
        "ui.dialog.open" => {
            let Some(id) = s("id") else { return err("missing `id`") };
            if let Some(why) =
                crate::dialogs::print_dialog::field_refusal(id, p.get("fields").and_then(Value::as_object).into_iter().flat_map(|f| f.keys()))
            {
                return err(why);
            }
            // Replacing a modal cancels its transaction just like its Cancel button.
            // In particular, an uncommitted style preview must not leak into the new dialog.
            crate::dialogs::cancel(app);
            if id == "findChange" || app.ui.dialog.as_ref().is_some_and(|d| d.id == "findChange") {
                app.session.reset_find_scope();
            }
            let fields = p.get("fields").cloned().unwrap_or(Value::Null);
            let d = match id {
                "frameSize" => crate::dialogs::frame_size_dialog(app, fields),
                // Bound to the target cells and document, as Table › Cell Options opens it.
                "cellOptions" => match crate::dialogs::cell_options_dialog(app, fields) {
                    Ok(d) => d,
                    Err(e) => return err(e),
                },
                "diagonalLines" => match crate::dialogs::diagonal_lines_dialog(app, fields) {
                    Ok(d) => d,
                    Err(e) => return err(e),
                },
                "contactSheet" => crate::dialogs::contact_sheet_dialog(app, fields),
                "print" => crate::dialogs::print_dialog::draft(app, fields),
                "printBooklet" => crate::dialogs::print_booklet_dialog(app, fields),
                "applyParent" => crate::dialogs::apply_parent_dialog(app, fields),
                "newParent" | "parentOptions" => crate::dialogs::parent_dialog(app, id, fields),
                "fittingOptions" => {
                    let mut d = crate::dialogs::Dialog::new(id, fields);
                    d.unit = app.session.active().map_or(designcraft_geom::Unit::Picas, |s| s.doc.settings.horizontal_units);
                    d.vertical_unit = Some(d.unit);
                    d
                }
                // The Table Style starts on the document's default table style, as the menu opens them.
                "insertTable" | "convertTextToTable" => crate::dialogs::default_style_dialog(app, id, &fields),
                "deleteObjectStyle" => {
                    let mut d = crate::dialogs::Dialog::new(id, fields);
                    d.fields.insert("doc".into(), crate::object_style_dialog::document_key(app));
                    d
                }
                "preferences" => crate::dialogs::preferences_dialog(app, fields),
                _ => crate::dialogs::Dialog::new(id, fields),
            };
            let v = serde_json::to_value(&d).unwrap_or_default();
            app.ui.dialog = Some(d);
            ok(v)
        }
        "ui.dialog.confirm" => wrap(crate::dialogs::confirm(app)),
        "ui.dialog.cancel" => {
            crate::dialogs::cancel(app);
            ok(Value::Null)
        }
        "ui.resize" => {
            let w = p.get("width").and_then(Value::as_f64).unwrap_or(1440.0) as f32;
            let h = p.get("height").and_then(Value::as_f64).unwrap_or(900.0) as f32;
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(w, h)));
            ok(Value::Null)
        }
        "ui.focus" => {
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            ok(Value::Null)
        }
        "ui.screenshot" => {
            if p.get("focus").and_then(Value::as_bool).unwrap_or(true) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
            ctx.request_repaint();
            Outcome::Screenshot { path: s("path").map(str::to_string), inline: p.get("inline").and_then(Value::as_bool).unwrap_or(false) }
        }
        "ui.render" => {
            let Some(st) = app.session.active() else { return err("no document") };
            let current = match crate::canvas::current_page(app) {
                Some(page) => page,
                None if !st.editing_parents || p.get("page").is_some() => 0,
                None => return err("select a document page or give an explicit page"),
            };
            let page = match page_index(p, current, st.doc.page_count()) {
                Ok(page) => page,
                Err(e) => return err(e),
            };
            let scale = p.get("scale").and_then(Value::as_f64).unwrap_or(1.0);
            let Some(img) = app.canvas.renderer.render_page(
                &st.doc,
                &app.session.cache,
                page,
                scale,
                p.get("bleed").and_then(Value::as_bool).unwrap_or(false),
                &designcraft_render::RenderOptions { printing_only: true, ..Default::default() },
            ) else {
                return err("no such page");
            };
            let png = img.to_png();
            match s("path") {
                Some(path) => match app.services.write.as_mut() {
                    Some(w) => wrap(w(path, &png).map(|_| json!({"path": path, "width": img.width, "height": img.height}))),
                    None => err("no writer"),
                },
                None => ok(json!({"width": img.width, "height": img.height, "pngBase64": designcraft_engine::cmd::base64_encode(&png)})),
            }
        }
        "app.open" => wrap(app.open_scripted(s("path"))),
        "app.save" => wrap(app.run("file.save", json!({"path": s("path")}))),
        "app.export" => wrap(app.run("app.exportPng", p.clone())),
        "app.quit" => {
            // Automation must not wait on a prompt: quit without asking about unsaved changes.
            app.quit_without_asking = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            ok(Value::Null)
        }
        other => err(format!("unknown method `{other}`")),
    }
}

pub fn save_screenshot(app: &mut DesignApp, image: &egui::ColorImage, path: Option<&str>, inline: bool) -> Value {
    let [w, h] = image.size;
    if path.is_none() && !inline {
        return json!({"ok": true, "result": {"width": w, "height": h}});
    }
    let rgba: Vec<u8> = image.pixels.iter().flat_map(|c| c.to_array()).collect();
    let img = designcraft_render::Rendered { width: w as u32, height: h as u32, pixels: rgba };
    let png = img.to_png();
    let Some(path) = path else {
        return json!({"ok": true, "result": {"width": w, "height": h, "pngBase64": designcraft_engine::cmd::base64_encode(&png)}});
    };
    match app.services.write.as_mut() {
        Some(wr) => match wr(path, &png) {
            Ok(()) => json!({"ok": true, "result": {"path": path, "width": w, "height": h}}),
            Err(e) => json!({"ok": false, "error": e}),
        },
        None => json!({"ok": false, "error": "no writer configured"}),
    }
}

/// The absolute index of the page at 1-based position `page` of `count`: a whole number, however JSON writes it.
pub(crate) fn page_position(page: &Value, count: usize) -> Result<usize, String> {
    let whole = page.as_u64().or_else(|| page.as_f64().filter(|n| n.fract() == 0.0 && (0.0..=count as f64).contains(n)).map(|n| n as u64));
    let position = whole.and_then(|n| usize::try_from(n).ok()).filter(|n| (1..=count).contains(n));
    position.map(|n| n - 1).ok_or_else(|| format!("no page {page} (the document has {count} pages, counted from 1)"))
}

/// Parse explicit page indices without treating invalid values as omission.
pub(crate) fn page_index(p: &Value, default: usize, count: usize) -> Result<usize, String> {
    let page = match p.get("page") {
        None => default,
        Some(v) => v.as_u64().and_then(|n| usize::try_from(n).ok()).ok_or("`page` must be a nonnegative integer representable as a page index")?,
    };
    if page >= count {
        return Err(format!("no page {page} (the document has {count} pages, indices are 0-based)"));
    }
    Ok(page)
}

#[cfg(test)]
mod automation_contract_tests {
    use super::*;

    #[test]
    fn move_pages_control_accepts_one_based_arrays_and_ranges() {
        for pages in [json!([2, 4]), json!("2, 4")] {
            let (app, response) = confirm_move_pages(pages);
            assert_eq!(response["ok"], true, "{response}");
            assert!(app.ui.dialog.is_none());
            assert_eq!(app.session.journal.last().unwrap().1, json!({"pages": [1, 3], "before": 0}));
        }
    }

    #[test]
    fn move_pages_control_refuses_missing_or_invalid_pages() {
        for pages in [json!(null), json!([]), json!([0]), json!([5]), json!([2, null]), json!([2, "4"])] {
            let (app, response) = confirm_move_pages(pages.clone());
            assert_eq!(response["ok"], false, "{pages}: {response}");
            assert!(app.ui.dialog.is_some());
            assert!(app.session.doc().unwrap().history.undo.is_empty());
        }
    }

    fn confirm_move_pages(pages: Value) -> (DesignApp, Value) {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.session.execute("file.new", &json!({"pages": 4, "facingPages": false})).unwrap();
        let ctx = crate::test_window::context();
        let open = call(&mut app, &ctx, "ui.dialog.open", json!({"id": "cmd:layout.pages.move", "fields": {"before": 1}}));
        assert_eq!(open["ok"], true, "{open}");
        let set = call(&mut app, &ctx, "ui.dialog.set", json!({"field": "pages", "value": pages}));
        assert_eq!(set["ok"], true, "{set}");
        let response = call(&mut app, &ctx, "ui.dialog.confirm", json!({}));
        (app, response)
    }

    #[test]
    fn replacing_a_style_preview_dialog_restores_the_document_and_undo_recording() {
        let mut app = app();
        let ctx = crate::test_window::context();
        let before = app.session.doc().unwrap().doc.clone();
        let history = app.session.doc().unwrap().history.undo.len();
        app.session.begin_interaction("Style Options").unwrap();
        app.session.preview("style.paragraph.edit", json!({"name":designcraft_doc::BASIC_PARAGRAPH,"chars":{"size":24}})).unwrap();
        let mut d = crate::dialogs::Dialog::new(
            "paragraphStyleOptions",
            json!({
                "name":designcraft_doc::BASIC_PARAGRAPH,"preview":true,"_previewed":{"chars":{"size":24}}
            }),
        );
        crate::dialogs::record_preview_owner(&app, &mut d);
        app.ui.dialog = Some(d);
        assert_ne!(app.session.doc().unwrap().doc, before);
        let response = call(&mut app, &ctx, "ui.dialog.open", json!({"id":"characterStyleOptions","fields":{"new":true}}));
        assert_eq!(response["ok"], true);
        assert_eq!(app.session.doc().unwrap().doc, before);
        assert!(app.session.doc().unwrap().interaction.is_none());
        assert_eq!(app.session.doc().unwrap().history.undo.len(), history);
        app.run("style.paragraph.edit", json!({"name":designcraft_doc::BASIC_PARAGRAPH,"chars":{"size":18}})).unwrap();
        assert_eq!(app.session.doc().unwrap().history.undo.len(), history + 1);
    }
    #[test]
    fn diagonal_lines_opened_through_the_control_channel_applies_to_its_target_cells() {
        let mut app = app();
        let ctx = crate::test_window::context();
        app.run("frame.create", json!({"rect": [72, 72, 400, 400], "content": "text", "caret": true})).unwrap();
        let tid = app.run("table.insert", json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
        app.run("table.select", json!({"rows": [0, 0], "cols": [0, 0]})).unwrap();
        let response = call(&mut app, &ctx, "ui.dialog.open", json!({"id": "diagonalLines", "fields": {"lines": "crossed"}}));
        assert_eq!(response["ok"], true, "{response}");
        app.run("table.select", json!({"rows": [1, 1], "cols": [1, 1]})).unwrap();
        let response = call(&mut app, &ctx, "ui.dialog.confirm", json!({}));
        assert_eq!(response["ok"], true, "{response}");
        let st = app.session.active().unwrap();
        let t = st.doc.stories.values().find_map(|s| s.tables.get(&tid)).unwrap();
        let lines: Vec<_> = t.cells.iter().map(|c| c.diagonal.lines).collect();
        use designcraft_doc::DiagonalLines::{Crossed, None as No};
        assert_eq!(lines, [Crossed, No, No, No]);
    }

    /// `ui.dialog.open` opens Print as the menu does, on the document's stored settings, so confirming it stores no
    /// defaults over them.
    #[test]
    fn the_print_dialog_opens_on_the_stored_settings() {
        let mut app = app();
        let ctx = crate::test_window::context();
        app.run("document.outputSettings", json!({"kind": "print", "settings": {"copies": 4, "scaling": "exact"}})).unwrap();
        let response = call(&mut app, &ctx, "ui.dialog.open", json!({"id": "print", "fields": {"copies": 6}}));
        assert_eq!(response["ok"], true, "{response}");
        assert_eq!(app.ui.dialog.as_ref().unwrap().s("scaling"), "exact");
        call(&mut app, &ctx, "ui.dialog.set", json!({"field": "save", "value": true}));
        assert_eq!(call(&mut app, &ctx, "ui.dialog.confirm", json!({}))["ok"], true);
        let kept = app.run("document.outputSettings", json!({"kind": "print"})).unwrap();
        assert_eq!((&kept["settings"]["copies"], &kept["settings"]["scaling"]), (&json!(6), &json!("exact")));
    }

    /// A printer option given by the key of its row prints like one given in `driverOptions`, and null takes it out.
    #[test]
    fn a_printer_option_is_set_by_its_rows_key() {
        let mut app = app();
        let ctx = crate::test_window::context();
        let (row, whole) = (json!({"driverOptions.OutputMode": "Photo"}), json!({"driverOptions": {"OutputMode": "Photo"}}));
        let sent = |app: &DesignApp| crate::dialogs::print_dialog::print_params(app.ui.dialog.as_ref().unwrap()).get("driverOptions").cloned();
        let opened = call(&mut app, &ctx, "ui.dialog.open", json!({"id": "print", "fields": row}));
        assert_eq!(opened["ok"], cfg!(unix), "only CUPS printers have options: {opened}");
        if cfg!(unix) {
            assert_eq!(sent(&app), Some(whole["driverOptions"].clone()));
        }
        call(&mut app, &ctx, "ui.dialog.open", json!({"id": "print"}));
        let set = call(&mut app, &ctx, "ui.dialog.set", json!({"field": "driverOptions.OutputMode", "value": "Photo"}));
        assert_eq!(set["ok"], cfg!(unix), "{set}");
        assert_eq!(sent(&app), cfg!(unix).then(|| whole["driverOptions"].clone()));
        call(&mut app, &ctx, "ui.dialog.set", json!({"field": "driverOptions.OutputMode", "value": null}));
        assert_eq!(sent(&app), None);
    }

    /// The Print draft's own notes say which document it belongs to and what stays stored: a client can't set them.
    #[test]
    fn the_print_dialogs_own_notes_are_refused() {
        let mut app = app();
        let ctx = crate::test_window::context();
        call(&mut app, &ctx, "ui.dialog.open", json!({"id": "print"}));
        let before = app.ui.dialog.as_ref().unwrap().fields.clone();
        for note in ["doc", "openedSettings", "carriedSettings", "printerChosen"] {
            assert_eq!(call(&mut app, &ctx, "ui.dialog.set", json!({"field": note, "value": {"copies": 9}}))["ok"], false, "{note}");
            assert_eq!(call(&mut app, &ctx, "ui.dialog.open", json!({"id": "print", "fields": { note: 1 }}))["ok"], false, "{note}");
        }
        assert_eq!(app.ui.dialog.as_ref().unwrap().fields, before);
    }

    /// `ui.dialog.open` opens Place Contact Sheet as the menu does: bare numbers are in the
    /// document's ruler unit, so `1` on an inch document is an inch, not a pica.
    #[test]
    fn a_contact_sheet_opened_over_the_control_channel_uses_the_document_unit() {
        let mut app = app();
        let ctx = crate::test_window::context();
        app.run("document.preferences", json!({"horizontalUnits": "inches"})).unwrap();
        let response = call(&mut app, &ctx, "ui.dialog.open", json!({"id": "contactSheet", "fields": {"margin": "1"}}));
        assert_eq!(response["ok"], true, "{response}");
        let d = app.ui.dialog.as_ref().unwrap();
        assert_eq!(d.unit, designcraft_geom::Unit::Inches);
    }

    /// `ui.dialog.open` opens Preferences as the menu does: a bare number in a measure is in the unit the measures
    /// show in, here the inch document's.
    #[test]
    fn preferences_opened_over_the_control_channel_use_the_document_unit() {
        let mut app = app();
        let ctx = crate::test_window::context();
        app.run("document.preferences", json!({"horizontalUnits": "inches"})).unwrap();
        let response = call(&mut app, &ctx, "ui.dialog.open", json!({"id": "preferences", "fields": {"section": "grids"}}));
        assert_eq!(response["ok"], true, "{response}");
        assert_eq!(app.ui.dialog.as_ref().unwrap().unit, designcraft_geom::Unit::Inches);
    }

    #[test]
    fn apply_parent_opened_over_the_control_channel_refuses_a_switched_document() {
        let mut app = app();
        let ctx = crate::test_window::context();
        let doc0_parent = app.session.documents()[0].doc.parents[0].id;
        app.run("file.new", json!({"pages": 3, "facingPages": false})).unwrap();
        let doc1_parent = app.session.documents()[1].doc.parents[0].id;
        app.run("file.activate", json!({"index": 0})).unwrap();

        let opened = call(&mut app, &ctx, "ui.dialog.open", json!({"id": "applyParent", "fields": {"parent": "", "pages": "all"}}));
        assert_eq!(opened["ok"], true, "{opened}");

        let switched = call(&mut app, &ctx, "engine.execute", json!({"command": "file.activate", "params": {"index": 1}}));
        assert_eq!(switched["ok"], true, "{switched}");

        let refused = call(&mut app, &ctx, "ui.dialog.confirm", json!({}));
        assert_eq!(refused["ok"], false, "{refused}");
        // Paste in Place at the caret would paste the copy that `set` replaced: refused.
        let (req, _) = ControlRequest::new("engine.execute", json!({"command": "edit.pasteInPlace", "params": {}}));
        let Outcome::Done(refused) = handle(&mut app, &ctx, &req) else { panic!("unexpected screenshot") };
        assert_eq!(refused["ok"], false, "{refused}");
        assert_eq!(app.session.documents()[1].doc.page(0).unwrap().parent, Some(doc1_parent));
        assert_eq!(app.session.documents()[0].doc.page(0).unwrap().parent, Some(doc0_parent));
        let d = app.ui.dialog.as_ref().expect("applyParent keeps draft open on refusal");
        assert_eq!((d.id.as_str(), d.s("pages").as_str(), d.s("parent").as_str()), ("applyParent", "all", ""));
        assert!(!d.s("status").is_empty());

        let back = call(&mut app, &ctx, "engine.execute", json!({"command": "file.activate", "params": {"index": 0}}));
        assert_eq!(back["ok"], true, "{back}");
        let confirmed = call(&mut app, &ctx, "ui.dialog.confirm", json!({}));
        assert_eq!(confirmed["ok"], true, "{confirmed}");
        assert!(app.ui.dialog.is_none());
        assert_eq!(app.session.documents()[0].doc.page(0).unwrap().parent, None);
    }

    #[test]
    fn apply_parent_control_clears_status_on_set_and_matches_non_string_fields() {
        let mut app = app();
        let ctx = crate::test_window::context();
        app.run("layout.pages.insert", json!({"count": 2})).unwrap();
        let doc_parent = app.session.doc().unwrap().doc.parents[0].id;

        // ui.dialog.set clears stale refusal status.
        assert_eq!(call(&mut app, &ctx, "ui.dialog.open", json!({"id": "applyParent", "fields": {"parent": "", "pages": "2-9"}}))["ok"], true);
        assert_eq!(call(&mut app, &ctx, "ui.dialog.confirm", json!({}))["ok"], false);
        assert!(app.ui.dialog.as_ref().unwrap().fields.contains_key("status"));
        assert_eq!(call(&mut app, &ctx, "ui.dialog.set", json!({"field": "pages", "value": "2"}))["ok"], true);
        assert!(!app.ui.dialog.as_ref().unwrap().fields.contains_key("status"));

        // Non-string scalar `pages: 3` displays `"3"` and confirms `"3"` (page 3), while `[0, 1]` displays as JSON and refuses.
        assert_eq!(call(&mut app, &ctx, "ui.dialog.open", json!({"id": "applyParent", "fields": {"parent": null, "pages": 3}}))["ok"], true);
        let d = app.ui.dialog.as_ref().unwrap();
        assert_eq!((crate::dialogs::apply_parent_selected(d).as_str(), crate::dialogs::apply_parent_pages_text(d).as_str()), ("", "3"));
        assert_eq!(call(&mut app, &ctx, "ui.dialog.confirm", json!({}))["ok"], true);
        let doc = &app.session.doc().unwrap().doc;
        assert_eq!(
            (doc.page(0).unwrap().parent, doc.page(1).unwrap().parent, doc.page(2).unwrap().parent),
            (Some(doc_parent), Some(doc_parent), None)
        );

        assert_eq!(call(&mut app, &ctx, "ui.dialog.open", json!({"id": "applyParent", "fields": {"parent": null, "pages": [0, 1]}}))["ok"], true);
        assert_eq!(call(&mut app, &ctx, "ui.dialog.confirm", json!({}))["ok"], false);
        assert_eq!(app.session.doc().unwrap().doc.page(0).unwrap().parent, Some(doc_parent));
    }
    /// #3643: `app.open` opens a book file as File › Open does, in the Book panel, rather than
    /// reading it as a document.
    #[test]
    fn app_open_opens_a_book_file_as_a_book() {
        let mut app = app();
        let ctx = crate::test_window::context();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Guide.dcbook").to_string_lossy().to_string();
        app.run("book.new", json!({"path": path})).unwrap();
        app.run("book.close", json!({})).unwrap();
        let documents = app.session.documents().len();
        let response = call(&mut app, &ctx, "app.open", json!({"path": path}));
        assert_eq!(response["ok"], true, "{response}");
        assert_eq!(app.session.book.as_ref().map(|b| b.path.as_str()), Some(path.as_str()));
        assert_eq!(app.session.documents().len(), documents, "no document opened");
    }
    fn app() -> DesignApp {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.session.execute("file.new", &json!({"pages":2})).unwrap();
        app
    }
    fn call(app: &mut DesignApp, ctx: &egui::Context, method: &str, params: Value) -> Value {
        let (req, _) = ControlRequest::new(method, params);
        match handle(app, ctx, &req) {
            Outcome::Done(v) => v,
            Outcome::Screenshot { .. } => panic!("unexpected screenshot"),
        }
    }
    fn frame(app: &mut DesignApp, ctx: &egui::Context, events: Vec<egui::Event>) {
        framed(app, ctx, events).textures_delta.clear();
    }
    /// [`frame`], returning the frame's output.
    fn framed(app: &mut DesignApp, ctx: &egui::Context, events: Vec<egui::Event>) -> egui::FullOutput {
        ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))),
                events,
                ..Default::default()
            },
            |ui| {
                app.logic(ui.ctx());
                app.ui(ui);
            },
        )
    }
    #[test]
    fn oversized_pointer_requests_leave_pending_events_unchanged() {
        let mut app = app();
        let ctx = crate::test_window::context();
        let pending = vec![egui::Event::PointerMoved(egui::pos2(12.0, 34.0))];
        for (method, params) in [
            ("ui.click", json!({"count": 5002})),
            ("ui.drag", json!({"steps": 10000, "count": 2})),
            ("ui.drag", json!({"steps": 10001})),
            ("ui.click", json!({"count": u64::MAX})),
            ("ui.drag", json!({"steps": u64::MAX})),
            ("ui.drag", json!({"count": u64::MAX, "steps": u64::MAX})),
        ] {
            app.control_synthetic = pending.clone();
            let reply = call(&mut app, &ctx, method, params);
            assert_eq!(reply["ok"], false, "{method}: {reply}");
            assert_eq!(app.control_synthetic, pending, "a rejected gesture must not leave a press queued");
        }
    }
    #[test]
    fn pointer_counts_require_positive_json_integers() {
        let mut app = app();
        let ctx = crate::test_window::context();
        let pending = vec![egui::Event::PointerMoved(egui::pos2(12.0, 34.0))];
        app.control_synthetic = pending.clone();
        for value in [json!(0), json!(-1), json!(1.5), Value::Null, json!("2"), json!(true), json!(18446744073709551616_f64)] {
            for (method, field) in [("ui.click", "count"), ("ui.drag", "count"), ("ui.drag", "steps")] {
                let mut params = json!({});
                params[field] = value.clone();
                let reply = call(&mut app, &ctx, method, params);
                assert_eq!(reply["ok"], false, "{method}, {field}={value}: {reply}");
                assert!(reply["error"].as_str().unwrap().contains(field));
                assert_eq!(app.control_synthetic, pending);
            }
        }
    }
    #[test]
    fn pointer_gestures_accept_the_exact_event_budget() {
        let mut app = app();
        let ctx = crate::test_window::context();
        for (method, params) in [
            ("ui.click", json!({"count": 255})),
            ("ui.drag", json!({"steps": 9492, "count": 255})),
            ("ui.drag", json!({"steps": 10000})),
            ("ui.drag", json!({"steps": 9998, "count": 2})),
        ] {
            // A full click count fits on top of 9,492 pending events.
            let pending = if method == "ui.click" { 10_003 - 511 } else { 0 };
            app.control_synthetic = vec![egui::Event::PointerMoved(egui::pos2(12.0, 34.0)); pending];
            assert_eq!(call(&mut app, &ctx, method, params)["ok"], true, "{method}");
            assert_eq!(app.control_synthetic.len(), 10003);
            assert!(matches!(app.control_synthetic.last(), Some(egui::Event::PointerButton { pressed: false, .. })));
            let queued = app.control_synthetic.clone();
            assert_eq!(call(&mut app, &ctx, "ui.click", json!({}))["ok"], false);
            assert_eq!(app.control_synthetic, queued, "a full queue retains its release events");
        }
    }
    #[test]
    fn pointer_budget_counts_pending_input_and_recovers_when_it_drains() {
        let mut app = app();
        let ctx = crate::test_window::context();
        assert_eq!(call(&mut app, &ctx, "ui.drag", json!({"steps": 9998}))["ok"], true);
        assert_eq!(app.control_synthetic.len(), 10001);
        let queued = app.control_synthetic.clone();
        assert_eq!(call(&mut app, &ctx, "ui.click", json!({}))["ok"], false);
        assert_eq!(app.control_synthetic, queued);
        // The ordinary input hook consumes one pointer event per frame, freeing
        // enough room for a complete click without dropping earlier input.
        app.raw_input_hook(&ctx, &mut egui::RawInput::default());
        assert_eq!(app.control_synthetic.len(), 10000);
        assert_eq!(call(&mut app, &ctx, "ui.click", json!({}))["ok"], true);
        assert_eq!(app.control_synthetic.len(), 10003);

        app.control_synthetic.clear();
        assert_eq!(call(&mut app, &ctx, "ui.move", json!({"x": 12, "y": 34}))["ok"], true);
        let queued = app.control_synthetic.clone();
        assert_eq!(call(&mut app, &ctx, "ui.drag", json!({"steps": 10000}))["ok"], false);
        assert_eq!(app.control_synthetic, queued);
        assert_eq!(call(&mut app, &ctx, "ui.drag", json!({"steps": 9999}))["ok"], true);
        assert_eq!(app.control_synthetic.len(), 10003);
    }
    #[test]
    fn ordinary_pointer_gestures_keep_their_defaults_and_event_order() {
        let mut app = app();
        let ctx = crate::test_window::context();
        let a = egui::pos2(10.0, 20.0);
        let end = egui::pos2(30.0, 40.0);
        assert_eq!(call(&mut app, &ctx, "ui.click", json!({"x": 10, "y": 20}))["ok"], true);
        assert_eq!(
            app.control_synthetic,
            vec![
                egui::Event::PointerMoved(a),
                egui::Event::PointerButton { pos: a, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE },
                egui::Event::PointerButton { pos: a, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE },
            ]
        );
        app.control_synthetic.clear();
        assert_eq!(call(&mut app, &ctx, "ui.drag", json!({"x": 10, "y": 20, "toX": 30, "toY": 40}))["ok"], true);
        assert_eq!(app.control_synthetic.len(), 11, "default drag has eight steps");
        assert_eq!(app.control_synthetic.get(9), Some(&egui::Event::PointerMoved(end)));

        app.control_synthetic.clear();
        assert_eq!(
            call(
                &mut app,
                &ctx,
                "ui.drag",
                json!({"x": 10, "y": 20, "toX": 30, "toY": 40, "steps": 2, "count": 2, "button": "right", "shift": true})
            )["ok"],
            true
        );
        let modifiers = egui::Modifiers { shift: true, ..Default::default() };
        let button = egui::PointerButton::Secondary;
        assert_eq!(
            app.control_synthetic,
            vec![
                egui::Event::PointerMoved(a),
                egui::Event::PointerButton { pos: a, button, pressed: true, modifiers },
                egui::Event::PointerMoved(egui::pos2(20.0, 30.0)),
                egui::Event::PointerMoved(end),
                egui::Event::PointerButton { pos: end, button, pressed: false, modifiers },
                egui::Event::PointerButton { pos: end, button, pressed: true, modifiers },
                egui::Event::PointerButton { pos: end, button, pressed: false, modifiers },
            ]
        );
    }
    #[test]
    fn control_typing_uses_explicit_caret_but_retains_widget_events() {
        let mut app = app();
        let ctx = crate::test_window::context();
        assert_eq!(call(&mut app, &ctx, "ui.text", json!({"text":"X"}))["ok"], false);
        let f = app.session.execute("frame.create", &json!({"rect":[36,36,300,200],"content":"text","text":"Hello"})).unwrap();
        app.session.execute("text.select", &json!({"story":f["story"],"anchor":5})).unwrap();
        assert_eq!(app.session.tool_id(), "selection");
        assert_eq!(call(&mut app, &ctx, "ui.text", json!({"text":"X"}))["ok"], true);
        assert_eq!(app.session.execute("story.get", &json!({"story":f["story"]})).unwrap()["text"], "HelloX");
        app.session.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(app.session.execute("story.get", &json!({"story":f["story"]})).unwrap()["text"], "Hello");
        app.select_tool("type");
        assert!(app.session.wants_text(), "the document would receive ordinary typing without widget focus");
        app.ui.palette = Some(String::new());
        for _ in 0..3 {
            frame(&mut app, &ctx, vec![]);
        }
        assert!(ctx.text_edit_focused());
        assert_eq!(call(&mut app, &ctx, "ui.text", json!({"text":"field"}))["ok"], true);
        let events = std::mem::take(&mut app.control_synthetic);
        frame(&mut app, &ctx, events);
        // Quick Apply is the framework's command palette: its search field keeps the query (`ui.palette` only says that
        // it is open), so the field's accessibility node shows what was typed into it.
        assert!(app.ui.palette.is_some(), "Quick Apply stays open");
        ctx.enable_accesskit();
        let mut output = framed(&mut app, &ctx, vec![]);
        output.textures_delta.clear();
        let typed = output.platform_output.accesskit_update.is_some_and(|update| update.nodes.iter().any(|(_, node)| node.value() == Some("field")));
        assert!(typed, "the focused Quick Apply field took the typing");
        assert_eq!(app.session.execute("story.get", &json!({"story":f["story"]})).unwrap()["text"], "Hello");
    }
    #[test]
    fn parent_resize_no_canvas_render_keeps_document_page_zero_default() {
        let mut app = app();
        let ctx = crate::test_window::context();
        app.run("layout.pageSize", json!({"pages": [2], "width": 700})).unwrap();
        assert!(app.canvas_rect.is_none());
        let before = app.session.doc().unwrap().doc.clone();
        let omitted = call(&mut app, &ctx, "ui.render", json!({"scale": 0.1}));
        assert_eq!(omitted["ok"], true, "{omitted}");
        let first = call(&mut app, &ctx, "ui.render", json!({"page": 0, "scale": 0.1}));
        let second = call(&mut app, &ctx, "ui.render", json!({"page": 1, "scale": 0.1}));
        assert_eq!(omitted, first);
        assert_ne!(omitted, second);
        assert_eq!(app.session.doc().unwrap().doc, before);
    }

    #[test]
    fn parent_resize_no_canvas_delete_uses_first_document_page() {
        let mut app = app();
        assert!(app.canvas_rect.is_none());
        let before = app.session.doc().unwrap().doc.clone();
        app.run("app.deletePage", json!({})).unwrap();
        let after = &app.session.doc().unwrap().doc;
        assert_eq!(after.page_count(), 1);
        assert_eq!(after.page(0).unwrap().id, before.page(1).unwrap().id);
        assert_eq!(after.parents, before.parents);
        assert!(app.ui.dialog.is_none());
    }

    #[test]
    fn parent_resize_no_canvas_delete_keeps_the_object_warning() {
        let mut app = app();
        app.run("frame.create", json!({"rect": [36, 36, 100, 100]})).unwrap();
        assert!(app.canvas_rect.is_none());
        let before = app.session.doc().unwrap().doc.clone();
        app.run("app.deletePage", json!({})).unwrap();
        let dialog = app.ui.dialog.as_ref().unwrap();
        assert_eq!(dialog.id, "deletePages");
        assert_eq!(dialog.fields["pages"], json!([0]));
        assert_eq!(app.session.doc().unwrap().doc, before);
    }

    #[test]
    fn parent_resize_no_canvas_duplicate_uses_first_document_spread() {
        let mut app = app();
        assert!(app.canvas_rect.is_none());
        let before = app.session.doc().unwrap().doc.clone();
        let ids: Vec<_> = before.spreads.iter().flat_map(|sp| sp.pages.iter().map(|p| p.id)).collect();
        let result = app.run("app.duplicateSpread", json!({})).unwrap();
        let after = &app.session.doc().unwrap().doc;
        let first = result["page"].as_u64().unwrap() as usize;
        assert_eq!(first, before.spreads[0].pages.len());
        assert_eq!(after.page_count(), before.page_count() + first);
        for i in first..first * 2 {
            assert!(!ids.contains(&after.page(i).unwrap().id));
        }
        let retained: Vec<_> = after.spreads.iter().flat_map(|sp| sp.pages.iter().map(|p| p.id)).filter(|id| ids.contains(id)).collect();
        assert_eq!(retained, ids);
        assert_eq!(after.parents, before.parents);
    }

    #[test]
    fn parent_resize_mode_does_not_default_document_actions_to_page_zero() {
        for canvas in [None, Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0)))] {
            let mut app = app();
            let ctx = crate::test_window::context();
            app.canvas_rect = canvas;
            app.run("layout.parents.edit", json!({"on":true,"parent":"A"})).unwrap();
            let before = app.session.doc().unwrap().doc.clone();
            assert!(app.run("app.deletePage", json!({})).is_err());
            assert!(app.run("app.duplicateSpread", json!({})).is_err());
            assert_eq!(call(&mut app, &ctx, "ui.render", json!({"scale":0.1}))["ok"], false);
            assert_eq!(call(&mut app, &ctx, "ui.render", json!({"page":0,"scale":0.1}))["ok"], true);
            assert_eq!(app.session.doc().unwrap().doc, before);
        }
    }

    #[test]
    fn control_pages_validate_before_writer_and_preserve_omission() {
        let mut app = app();
        let ctx = crate::test_window::context();
        let writes = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = writes.clone();
        app.services.write = Some(Box::new(move |_, bytes| {
            sink.lock().unwrap().push(bytes.to_vec());
            Ok(())
        }));
        app.session.execute("frame.create", &json!({"rect":[36,36,300,200]})).unwrap();
        app.canvas_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0)));
        crate::canvas::go_to_page(&mut app, 1);
        assert_eq!(crate::canvas::current_page(&app), Some(1));
        for method in ["ui.render", "app.export"] {
            for page in
                [json!(-1), json!(-2), json!(1.5), Value::Null, json!("0"), json!(true), json!(u64::MAX), json!(18446744073709551616_f64), json!(99)]
            {
                assert_eq!(call(&mut app, &ctx, method, json!({"page":page,"path":"unchanged.png","scale":0.1}))["ok"], false, "{method}: {page}");
                assert!(writes.lock().unwrap().is_empty());
            }
            assert_eq!(call(&mut app, &ctx, method, json!({"path":"omitted.png","scale":0.1}))["ok"], true);
            assert_eq!(call(&mut app, &ctx, method, json!({"page":1,"path":"explicit.png","scale":0.1}))["ok"], true);
            let mut bytes = writes.lock().unwrap();
            assert_eq!(bytes.len(), 2);
            assert_eq!(bytes[0], bytes[1]);
            bytes.clear();
        }
        assert!(app.run("app.exportPng", json!({"page":Value::Null,"path":"unchanged.png"})).is_err());
        assert!(writes.lock().unwrap().is_empty());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    #[test]
    fn control_paste_never_reads_the_system_clipboard() {
        let calls = Arc::new(AtomicUsize::new(0));
        let seen = calls.clone();
        let services = crate::Services {
            clipboard_text: Some(Box::new(move || {
                seen.fetch_add(1, Ordering::SeqCst);
                Some("SECRET".into())
            })),
            ..Default::default()
        };
        let mut app = DesignApp::new(designcraft_engine::Session::new(), services);
        app.run("file.new", json!({})).unwrap();
        let r = app.run("frame.create", json!({"rect": [72, 72, 300, 200], "content": "text", "text": "words"})).unwrap();
        let sid = r["story"].as_u64().unwrap();
        assert!(app.session.active().unwrap().selection.text.is_some(), "the new frame is being typed in");
        let text = |app: &DesignApp| app.session.active().unwrap().doc.story(designcraft_doc::StoryId(sid)).unwrap().text.clone();
        let ctx = crate::test_window::context();
        let (req, _rx) = ControlRequest::new("engine.execute", json!({"command": "edit.paste"}));
        let _ = handle(&mut app, &ctx, &req);
        assert_eq!(calls.load(Ordering::SeqCst), 0, "the control channel must not read the system clipboard");
        assert!(!text(&app).contains("SECRET"));
        assert!(!app.in_control);
        // The same command chosen by the user does paste the system clipboard.
        let _ = app.run("edit.paste", json!({}));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(text(&app).contains("SECRET"));
    }

    #[test]
    fn control_clipboard_holds_another_apps_copy_and_what_copy_wrote() {
        let (user, services) = crate::test_clipboard::fake_clipboard(Some("USER CLIPBOARD"), None);
        let mut app = DesignApp::new(designcraft_engine::Session::new(), services);
        let ctx = crate::test_window::context();
        let call = |app: &mut DesignApp, method: &str, params: Value| {
            let (req, _) = ControlRequest::new(method, params);
            match handle(app, &ctx, &req) {
                Outcome::Done(v) => v,
                Outcome::Screenshot { .. } => panic!("unexpected screenshot"),
            }
        };
        let run = |app: &mut DesignApp, command: &str, params: Value| {
            let r = call(app, "engine.execute", json!({"command": command, "params": params}));
            assert_eq!(r["ok"], true, "{command}: {r}");
            r["result"].clone()
        };
        run(&mut app, "file.new", json!({}));
        let rows = "a\tb\nc\td";
        let story = run(&mut app, "frame.create", json!({"rect": [72, 72, 300, 200], "content": "text", "text": rows}))["story"].clone();
        let sid = designcraft_doc::StoryId(story.as_u64().unwrap());
        let text = |app: &DesignApp| app.session.active().unwrap().doc.story(sid).unwrap().text.clone();

        run(&mut app, "text.select", json!({"story": story, "anchor": 0, "focus": rows.chars().count()}));
        run(&mut app, "edit.copy", json!({}));
        let copied = call(&mut app, "ui.clipboard.get", json!({}))["result"]["text"].as_str().unwrap().to_string();
        assert!(copied.contains('\t'), "Copy's text is what a spreadsheet would receive: {copied:?}");

        // Another application copies: Paste now takes that, not the copy made here.
        let foreign = "from another app";
        assert_eq!(call(&mut app, "ui.clipboard.set", json!({"text": foreign}))["ok"], true);
        let held = call(&mut app, "ui.clipboard.get", json!({}))["result"]["text"].as_str().unwrap().to_string();
        assert_ne!(held, copied);
        assert_eq!(held, foreign);
        run(&mut app, "edit.paste", json!({}));
        assert!(text(&app).contains(foreign) && !text(&app).contains('\t'), "{:?}", text(&app));

        // The user's clipboard was neither read nor written.
        let user = user.borrow();
        assert!(user.written.is_empty(), "control copies must not reach the system clipboard");
        assert_eq!(user.text.as_deref(), Some("USER CLIPBOARD"));
        assert!(call(&mut app, "ui.clipboard.set", json!({}))["ok"] == false, "`text` is required");
    }

    #[test]
    fn control_paste_with_its_own_text_pastes_that_text() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        let ctx = crate::test_window::context();
        let run = |app: &mut DesignApp, command: &str, params: Value| {
            let (req, _) = ControlRequest::new("engine.execute", json!({"command": command, "params": params}));
            match handle(app, &ctx, &req) {
                Outcome::Done(v) => {
                    assert_eq!(v["ok"], true, "{command}: {v}");
                    v["result"].clone()
                }
                Outcome::Screenshot { .. } => panic!("unexpected screenshot"),
            }
        };
        run(&mut app, "file.new", json!({}));
        // Objects copied under control after the clipboard was set from elsewhere.
        let (req, _) = ControlRequest::new("ui.clipboard.set", json!({"text": "elsewhere"}));
        let _ = handle(&mut app, &ctx, &req);
        let shape = run(&mut app, "frame.create", json!({"rect": [10, 10, 60, 60]}))["id"].clone();
        run(&mut app, "selection.set", json!({"ids": [shape]}));
        run(&mut app, "edit.copy", json!({}));
        let story = run(&mut app, "frame.create", json!({"rect": [72, 72, 300, 200], "content": "text", "text": "ab"}))["story"].clone();
        run(&mut app, "text.select", json!({"story": story, "anchor": 2}));
        let pasted = run(&mut app, "edit.paste", json!({"text": "typed"}));
        let sid = designcraft_doc::StoryId(story.as_u64().unwrap());
        assert_eq!(app.session.active().unwrap().doc.story(sid).unwrap().text, "abtyped", "{pasted}");
        // Empty text is no text: with another app's copy on the clipboard there is nothing to paste.
        let (req, _) = ControlRequest::new("ui.clipboard.set", json!({"text": "new"}));
        let _ = handle(&mut app, &ctx, &req);
        let (req, _) = ControlRequest::new("engine.execute", json!({"command": "edit.paste", "params": {"text": ""}}));
        let Outcome::Done(refused) = handle(&mut app, &ctx, &req) else { panic!("unexpected screenshot") };
        assert_eq!(refused["ok"], false, "{refused}");
        assert_eq!(app.session.active().unwrap().doc.story(sid).unwrap().text, "abtyped");
    }
}

#[cfg(test)]
mod deferred_clipboard_tests {
    use super::*;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    #[test]
    fn synthetic_paste_keeps_mock_clipboard_private() {
        let reads = Arc::new(AtomicUsize::new(0));
        let observed = reads.clone();
        let mut app = DesignApp::new(
            designcraft_engine::Session::new(),
            crate::Services {
                clipboard_text: Some(Box::new(move || {
                    observed.fetch_add(1, Ordering::SeqCst);
                    Some("SYNTHETIC_CLIPBOARD_SENTINEL".to_string())
                })),
                ..Default::default()
            },
        );
        app.run("file.new", json!({})).unwrap();
        let frame = app.run("frame.create", json!({"content":"text", "text":"Original", "rect":[72,72,200,100], "caret":false})).unwrap();
        app.run("selection.set", json!({"ids":[frame["id"]]})).unwrap();
        assert!(!app.session.wants_text());
        let ctx = crate::test_window::context();
        let (req, _) = ControlRequest::new("ui.key", json!({"key":"V", "cmd":true}));
        assert!(matches!(handle(&mut app, &ctx, &req), Outcome::Done(v) if v["ok"]==true));
        assert!(!app.in_control);
        for step in 0..3 {
            let mut raw = egui::RawInput { time: Some(step as f64 * 0.05), ..Default::default() };
            app.raw_input_hook(&ctx, &mut raw);
            ctx.run_ui(raw, |ui| menus::shortcuts(&mut app, ui.ctx())).textures_delta.clear();
        }
        let texts: Vec<String> = app.session.active().unwrap().doc.stories.values().map(|story| story.text.clone()).collect();
        assert_eq!(reads.load(Ordering::SeqCst), 0, "synthetic command read mocked system clipboard; stories={texts:?}");
        assert!(!texts.iter().any(|text| text.contains("SYNTHETIC_CLIPBOARD_SENTINEL")));
        // Once control input is drained, an ordinary user paste still reads its clipboard.
        let mut raw = egui::RawInput::default();
        app.raw_input_hook(&ctx, &mut raw);
        app.run("edit.paste", json!({})).unwrap();
        assert_eq!(reads.load(Ordering::SeqCst), 1);
    }

    /// Regression: the window's ⌘V sent by a control client (`ui.key`) asks the profile question
    /// with Ask When Pasting on, every time, as a person's ⌘V does; Cancel pastes nothing.
    #[test]
    fn control_paste_key_asks_the_profile_question_each_time() {
        use designcraft_color::cms;
        let _settings = designcraft_engine::colormgmt::lock_settings();
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        let other = if cms::working().cmyk == cms::GENERIC_CMYK { cms::COATED_FOGRA39 } else { cms::GENERIC_CMYK };
        app.session.execute("file.new", &json!({})).unwrap();
        app.session.execute("color.assignProfiles", &json!({"cmyk": other})).unwrap();
        let frame = app.session.execute("frame.create", &json!({"rect": [72, 72, 172, 172]})).unwrap()["id"].clone();
        app.session.execute("object.color", &json!({"color": {"c": 60, "m": 10, "y": 0, "k": 0}, "ids": [frame]})).unwrap();
        app.session.execute("selection.set", &json!({"ids": [frame]})).unwrap();
        app.session.execute("edit.copy", &json!({})).unwrap();
        app.session.execute("file.new", &json!({})).unwrap();
        app.session.execute("color.assignProfiles", &json!({"cmyk": "working"})).unwrap();
        app.session.execute("color.settings", &json!({"askPasteMismatch": true})).unwrap();
        let ctx = crate::test_window::context();
        for paste in 0..2 {
            let (req, _) = ControlRequest::new("ui.key", json!({"key": "V", "cmd": true}));
            assert!(matches!(handle(&mut app, &ctx, &req), Outcome::Done(v) if v["ok"] == true));
            for step in 0..3 {
                let mut raw = egui::RawInput { time: Some(f64::from(paste * 3 + step) * 0.05), ..Default::default() };
                app.raw_input_hook(&ctx, &mut raw);
                ctx.run_ui(raw, |ui| menus::shortcuts(&mut app, ui.ctx())).textures_delta.clear();
            }
            assert_eq!(app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some("profileAlert"), "paste {paste} asks");
            crate::dialogs::cancel(&mut app);
            assert!(app.session.active().unwrap().doc.spreads[0].items.is_empty(), "paste {paste}: Cancel pastes nothing");
        }
    }

    #[test]
    fn deferred_control_widget_copy_leaves_native_clipboard_output_alone() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        let ctx = crate::test_window::context();
        let (req, _) = ControlRequest::new("ui.move", json!({"x":10,"y":10}));
        let _ = handle(&mut app, &ctx, &req);
        let mut raw = egui::RawInput::default();
        app.raw_input_hook(&ctx, &mut raw);
        let mut private = ctx.run_ui(raw, |ui| ui.ctx().copy_text("control field".into()));
        assert!(!private.platform_output.commands.iter().any(|cmd| matches!(cmd, egui::OutputCommand::CopyText(_))));
        private.textures_delta.clear();
        let mut raw = egui::RawInput::default();
        app.raw_input_hook(&ctx, &mut raw);
        let mut native = ctx.run_ui(raw, |ui| ui.ctx().copy_text("native field".into()));
        assert!(native.platform_output.commands.iter().any(|cmd| matches!(cmd, egui::OutputCommand::CopyText(text) if text=="native field")));
        native.textures_delta.clear();
    }

    #[test]
    fn control_click_rejects_unbounded_counts_before_queuing_input() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        let ctx = crate::test_window::context();
        for count in [json!(u64::MAX), json!(256), json!(0), json!(-1), json!(1.5)] {
            let (req, _) = ControlRequest::new("ui.click", json!({"x":10,"y":10,"count":count}));
            assert!(matches!(handle(&mut app, &ctx, &req), Outcome::Done(v) if v["ok"]==false));
            assert!(app.control_synthetic.is_empty());
            assert!(app.synthetic.is_empty());
            assert!(!app.in_control);
        }
    }

    #[test]
    fn control_ime_and_paste_keep_their_order_with_control_keys() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        let ctx = crate::test_window::context();
        for (method, params) in [("ui.ime", json!({"preedit":"ni"})), ("ui.key", json!({"key":"A"})), ("ui.paste", json!({"text":"p"}))] {
            let (req, _) = ControlRequest::new(method, params);
            assert!(matches!(handle(&mut app, &ctx, &req), Outcome::Done(v) if v["ok"]==true), "{method}");
        }
        assert!(app.synthetic.is_empty(), "native menu events stay in their own queue");
        let kinds: Vec<_> = app
            .control_synthetic
            .iter()
            .map(|e| match e {
                egui::Event::Ime(_) => "ime",
                egui::Event::Key { .. } => "key",
                egui::Event::Paste(_) => "paste",
                _ => "other",
            })
            .collect();
        assert_eq!(kinds, ["ime", "key", "key", "paste"]);
    }
}

/// Passive, root-viewport diagnostics for the Object Styles GUI transition. Off unless explicitly enabled.
pub(crate) mod object_style_witness {
    use egui::{Context, Event, Id, Key, Response, Ui, ViewportId};
    use serde::Serialize;
    use serde_json::{Value, json};
    use std::collections::VecDeque;

    const RECORD_CAP: usize = 64;
    const EVENT_SCAN_CAP: usize = 64;
    const KEY_CAP: usize = 8;
    const AX_SCAN_CAP: usize = 2048;
    fn enabled_key() -> Id {
        Id::unique("design-object-style-witness-enabled")
    }
    fn state_key() -> Id {
        Id::unique("design-object-style-witness-state")
    }

    #[derive(Clone, Debug, Serialize)]
    struct KeyFact {
        key: u8, // 1 Down, 2 Up, 3 Left, 4 Right, 5 Escape, 6 Enter, 7 Space, 8 Tab.
        pressed: bool,
        repeat: bool,
        shift: bool,
        alt: bool,
        ctrl: bool,
        command: bool,
    }

    #[derive(Clone, Debug, Serialize)]
    struct Chooser {
        id: u64,
        ax_node_in_output: bool,
        combo_role: Option<bool>,
        expanded: Option<bool>,
    }

    #[derive(Clone, Debug, Serialize)]
    struct Pass {
        pass: u64,
        frame: u64,
        keys: Vec<KeyFact>,
        truncated: bool,
        focus_start: Option<u64>,
        focus_end: Option<u64>,
        host_open_start: bool,
        host_open_end: bool,
        chooser: Option<Chooser>,
        app_ui_completed: bool,
        ax_focus: Option<u64>,
        ax_scan_truncated: bool,
        discard_requested: bool,
    }

    #[derive(Clone, Default)]
    struct State {
        pending: Option<Pass>,
        records: VecDeque<Pass>,
        dropped: u64,
    }

    pub(crate) fn enabled(ctx: &Context) -> bool {
        ctx.viewport_id() == ViewportId::ROOT && ctx.data(|data| data.get_temp::<bool>(enabled_key()).unwrap_or(false))
    }

    /// This endpoint only changes diagnostics. Reading never advances a frame or mutates app/input state.
    pub(crate) fn control(ctx: &Context, params: &Value) -> Result<Value, String> {
        for name in ["enable", "reset"] {
            if params.get(name).is_some_and(|value| !value.is_boolean()) {
                return Err(format!("`{name}` must be a boolean"));
            }
        }
        ctx.data_mut(|data| {
            if params.get("enable").and_then(Value::as_bool) == Some(false) {
                data.remove::<bool>(enabled_key());
                data.remove::<State>(state_key());
            } else {
                if params.get("reset").and_then(Value::as_bool) == Some(true) {
                    data.remove::<State>(state_key());
                }
                if params.get("enable").and_then(Value::as_bool) == Some(true) {
                    data.insert_temp(enabled_key(), true);
                }
            }
        });
        // Installed only after explicit opt-in. This plugin never mutates its output argument.
        if params.get("enable").and_then(Value::as_bool) == Some(true) && ctx.plugin_opt::<OutputWitness>().is_none() {
            ctx.add_plugin(OutputWitness);
        }
        let on = enabled(ctx);
        let state = ctx.data(|data| data.get_temp::<State>(state_key())).unwrap_or_default();
        Ok(json!({"enabled": on, "recordCap": RECORD_CAP, "eventScanCap": EVENT_SCAN_CAP,
            "keyCap": KEY_CAP, "axScanCap": AX_SCAN_CAP, "dropped": state.dropped, "records": state.records}))
    }

    /// Observe only the public original raw batch after the font gate, before app UI consumers.
    /// SDK-withdrawn events may be absent from InputState::events, so do not use that mutable list.
    pub(crate) fn begin(ctx: &Context, host_open: bool) {
        if !enabled(ctx) {
            return;
        } // No event, focus or node scan on the default production path.
        let (keys, truncated) = ctx.input(|input| {
            let mut keys = Vec::with_capacity(KEY_CAP);
            let mut truncated = input.raw.events.len() > EVENT_SCAN_CAP;
            for event in input.raw.events.iter().take(EVENT_SCAN_CAP) {
                let Event::Key { key, pressed, repeat, modifiers, .. } = event else { continue };
                let key = match key {
                    Key::ArrowDown => 1,
                    Key::ArrowUp => 2,
                    Key::ArrowLeft => 3,
                    Key::ArrowRight => 4,
                    Key::Escape => 5,
                    Key::Enter => 6,
                    Key::Space => 7,
                    Key::Tab => 8,
                    _ => continue,
                };
                if keys.len() == KEY_CAP {
                    truncated = true;
                    continue;
                }
                keys.push(KeyFact {
                    key,
                    pressed: *pressed,
                    repeat: *repeat,
                    shift: modifiers.shift,
                    alt: modifiers.alt,
                    ctrl: modifiers.ctrl,
                    command: modifiers.command,
                });
            }
            (keys, truncated)
        });
        let pass = Pass {
            pass: ctx.cumulative_pass_nr(),
            frame: ctx.cumulative_frame_nr(),
            keys,
            truncated,
            focus_start: ctx.memory(|memory| memory.focused()).map(|id| id.value()),
            focus_end: None,
            host_open_start: host_open,
            host_open_end: false,
            chooser: None,
            app_ui_completed: false,
            ax_focus: None,
            ax_scan_truncated: false,
            discard_requested: false,
        };
        ctx.data_mut(|data| data.get_temp_mut_or_default::<State>(state_key()).pending = Some(pass));
    }

    /// Keep only the actual returned chooser id; its finished AX facts are read from FullOutput.
    /// No AX node is created, patched, inferred, or scanned during ordinary chooser layout.
    pub(crate) fn chooser(ui: &Ui, response: &Response) {
        let ctx = ui.ctx();
        if !enabled(ctx) || ui.is_sizing_pass() || !ui.is_visible() {
            return;
        }
        let chooser = Chooser { id: response.id.value(), ax_node_in_output: false, combo_role: None, expanded: None };
        let pass_nr = ctx.cumulative_pass_nr();
        ctx.data_mut(|data| {
            if let Some(pass) = &mut data.get_temp_mut_or_default::<State>(state_key()).pending
                && pass.pass == pass_nr
            {
                pass.chooser = Some(chooser);
            }
        });
    }

    /// Mark ordinary app layout/commands complete. SDK end hooks still get their original turn.
    pub(crate) fn finish(ctx: &Context, host_open: bool) {
        if !enabled(ctx) {
            return;
        }
        let pass_nr = ctx.cumulative_pass_nr();
        ctx.data_mut(|data| {
            if let Some(pass) = &mut data.get_temp_mut_or_default::<State>(state_key()).pending
                && pass.pass == pass_nr
            {
                pass.host_open_end = host_open;
                pass.app_ui_completed = true;
            }
        });
    }

    struct OutputWitness;
    impl egui::Plugin for OutputWitness {
        fn debug_name(&self) -> &'static str {
            "passive Object Styles witness"
        }

        // Called after all end-pass hooks and Context::end_pass have produced the real AX update.
        // No input/output field, focus, layer, or frame request is written by this hook.
        fn output_hook(&mut self, ctx: &Context, output: &mut egui::FullOutput) {
            if !enabled(ctx) {
                return;
            }
            let completed = ctx.cumulative_pass_nr_for(ViewportId::ROOT);
            let mut pass = ctx.data_mut(|data| {
                let state = data.get_temp_mut_or_default::<State>(state_key());
                let ready = state.pending.as_ref().is_some_and(|pass| pass.app_ui_completed && pass.pass.checked_add(1) == Some(completed));
                if ready { state.pending.take() } else { None }
            });
            let Some(mut pass) = pass.take() else { return };
            pass.focus_end = ctx.memory(|memory| memory.focused()).map(|id| id.value());
            pass.discard_requested = !output.platform_output.request_discard_reasons.is_empty();
            if let Some(tree) = &output.platform_output.accesskit_update {
                pass.ax_focus = Some(tree.focus.0);
                pass.ax_scan_truncated = tree.nodes.len() > AX_SCAN_CAP;
                if let Some(chooser) = &mut pass.chooser
                    && let Some((_, node)) = tree.nodes.iter().take(AX_SCAN_CAP).find(|(id, _)| id.0 == chooser.id)
                {
                    chooser.ax_node_in_output = true;
                    chooser.combo_role = Some(node.role() == egui::accesskit::Role::ComboBox);
                    chooser.expanded = node.is_expanded();
                }
            }
            ctx.data_mut(|data| {
                let state = data.get_temp_mut_or_default::<State>(state_key());
                if state.records.len() == RECORD_CAP {
                    state.records.pop_front();
                    state.dropped = state.dropped.saturating_add(1);
                }
                state.records.push_back(pass);
            });
        }
    }
}

#[cfg(test)]
mod object_style_witness_tests {
    use super::object_style_witness as witness;
    use egui::{Context, Event, Id, Key, Modifiers, RawInput, Sense};
    use serde_json::json;

    fn key(key: Key, pressed: bool) -> Event {
        Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers: Modifiers::NONE }
    }

    #[test]
    fn default_off_does_not_observe_input_or_create_an_accessibility_node() {
        let ctx = Context::default();
        ctx.enable_accesskit();
        let mut output = ctx.run_ui(RawInput { events: vec![key(Key::Enter, true)], ..Default::default() }, |ui| {
            let response = ui.interact(ui.available_rect_before_wrap(), Id::unique("witness-off-no-ax"), Sense::hover());
            let events = ctx.input(|input| input.events.clone());
            let focus = ctx.memory(|memory| memory.focused());
            let popup = egui::Popup::is_any_open(&ctx);
            assert!(!ctx.has_accesskit_node(response.id));
            witness::begin(&ctx, true);
            witness::chooser(ui, &response);
            witness::finish(&ctx, true);
            assert_eq!(ctx.input(|input| input.events.clone()), events);
            assert_eq!(ctx.memory(|memory| memory.focused()), focus);
            assert_eq!(egui::Popup::is_any_open(&ctx), popup);
            assert!(!ctx.has_accesskit_node(response.id));
        });
        output.textures_delta.clear();
        let report = witness::control(&ctx, &json!({})).unwrap();
        assert_eq!(report["enabled"], false);
        assert_eq!(report["records"], json!([]));
    }

    #[test]
    #[allow(clippy::disallowed_types)] // the node under witness is the real `egui::ComboBox`: the ban is about app UI, not this probe
    fn enabled_reads_the_real_existing_combo_node_without_input_focus_popup_or_node_changes() {
        let ctx = Context::default();
        ctx.enable_accesskit();
        let final_owner = Id::unique("existing-host-end-pass-focus");
        ctx.on_end_pass(
            "test host end-pass focus",
            std::sync::Arc::new(move |ui| {
                ui.memory_mut(|memory| memory.request_focus(final_owner));
            }),
        );
        let before = ctx.cumulative_pass_nr();
        witness::control(&ctx, &json!({"enable": true, "reset": true})).unwrap();
        assert_eq!(ctx.cumulative_pass_nr(), before);
        let raw = RawInput {
            events: vec![key(Key::ArrowDown, true), key(Key::ArrowDown, false), Event::Text("private-text-not-retained-by-witness".to_owned())],
            ..Default::default()
        };
        let mut chooser_id = None;
        let mut output = ctx.run_ui(raw, |ui| {
            witness::begin(&ctx, true);
            ui.interact(ui.min_rect(), final_owner, Sense::click());
            // An actual response with no AX node must not gain one merely by being observed.
            let absent = ui.interact(ui.min_rect(), Id::unique("witness-enabled-no-ax"), Sense::hover());
            assert!(!ctx.has_accesskit_node(absent.id));
            witness::chooser(ui, &absent);
            assert!(!ctx.has_accesskit_node(absent.id));
            let combo = egui::ComboBox::from_id_salt("witness-real-combo").selected_text("Kept style").show_ui(ui, |_| {});
            assert!(ctx.has_accesskit_node(combo.response.id));
            chooser_id = Some(combo.response.id);
            let node = ctx.accesskit_node_builder(combo.response.id, |node| node.clone());
            // Native ComboBox publishes a role/value, but no expanded property in this pinned egui.
            assert_eq!(node.as_ref().unwrap().is_expanded(), None, "absence must remain unknown, not inferred collapsed");
            let events = ctx.input(|input| input.events.clone());
            let focus = ctx.memory(|memory| memory.focused());
            let popup = egui::Popup::is_any_open(&ctx);
            witness::chooser(ui, &combo.response);
            witness::finish(&ctx, true);
            assert_eq!(ctx.input(|input| input.events.clone()), events);
            assert_eq!(ctx.memory(|memory| memory.focused()), focus);
            assert_eq!(egui::Popup::is_any_open(&ctx), popup);
            assert_eq!(ctx.accesskit_node_builder(combo.response.id, |node| node.clone()), node, "observer keeps the entire existing node unchanged");
        });
        output.textures_delta.clear();
        let before = ctx.cumulative_pass_nr();
        let report = witness::control(&ctx, &json!({})).unwrap();
        assert_eq!(ctx.cumulative_pass_nr(), before, "read endpoint never advances input");
        let records = report["records"].as_array().unwrap();
        assert!(!records.is_empty());
        let record = records.last().unwrap();
        assert_eq!(record["keys"].as_array().unwrap().len(), 2);
        assert_eq!(record["keys"][0]["key"], 1);
        assert_eq!(record["keys"][0]["pressed"], true);
        assert_eq!(record["keys"][1]["pressed"], false);
        assert_eq!(record["chooser"]["ax_node_in_output"], true);
        assert_eq!(record["chooser"]["combo_role"], true);
        let chooser_id = chooser_id.unwrap().accesskit_id();
        let tree = output.platform_output.accesskit_update.as_ref().expect("actual native AX output");
        let (_, native_node) = tree.nodes.iter().find(|(id, _)| *id == chooser_id).expect("actual existing chooser node");
        assert_eq!(native_node.role(), egui::accesskit::Role::ComboBox);
        assert_eq!(native_node.is_expanded(), None, "this native widget does not publish expansion");
        assert!(record["chooser"].as_object().unwrap().contains_key("expanded"), "unknown must be explicit, not an omitted field");
        assert_eq!(record["chooser"]["expanded"], json!(native_node.is_expanded()), "report the actual published known/unknown fact");
        assert_eq!(record["host_open_start"], true);
        assert_eq!(record["host_open_end"], true);
        assert_eq!(record["focus_end"], json!(final_owner.value()), "observe final host focus AFTER end hooks");
        assert_eq!(record["app_ui_completed"], true);
        assert!(!report.to_string().contains("private-text-not-retained-by-witness"));
        assert!(!report.to_string().contains("Kept style"));
    }

    #[test]
    fn event_key_and_record_caps_reset_and_disable_are_explicit_and_bounded() {
        let ctx = Context::default();
        assert!(witness::control(&ctx, &json!({"enable": "yes"})).is_err());
        witness::control(&ctx, &json!({"enable": true, "reset": true})).unwrap();
        for _ in 0..73 {
            let raw = RawInput { events: (0..65).map(|_| key(Key::ArrowDown, true)).collect(), ..Default::default() };
            let mut output = ctx.run_ui(raw, |_| {
                witness::begin(&ctx, true);
                witness::finish(&ctx, true);
            });
            output.textures_delta.clear();
        }
        let report = witness::control(&ctx, &json!({})).unwrap();
        let records = report["records"].as_array().unwrap();
        assert_eq!(records.len(), 64);
        assert!(report["dropped"].as_u64().unwrap() >= 9);
        assert!(records.iter().all(|record| record["keys"].as_array().unwrap().len() <= 8 && record["truncated"] == true));
        let reset = witness::control(&ctx, &json!({"reset": true})).unwrap();
        assert_eq!(reset["enabled"], true);
        assert_eq!(reset["records"], json!([]));
        let disabled = witness::control(&ctx, &json!({"enable": false})).unwrap();
        assert_eq!(disabled["enabled"], false);
        assert_eq!(disabled["records"], json!([]));
    }
}
