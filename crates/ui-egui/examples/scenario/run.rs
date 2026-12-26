//! Runs one scenario's steps on a driver and checks its expectations.

use crate::driver::{Driver, NOT_SCRIPTABLE};
use crate::format::{Scenario, Setups};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    Met,
    Failed,
    NotScriptable,
    Person,
}

impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Status::Met => "met",
            Status::Failed => "failed",
            Status::NotScriptable => "not scriptable",
            Status::Person => "person",
        }
    }
}

pub struct Failure {
    /// Where: `setup <name> step n` or `step n`.
    pub at: String,
    /// The report-relative file holding the failed query's whole result.
    pub dump: Option<String>,
    pub step: String,
    pub expected: String,
    pub actual: String,
}

pub struct Shot {
    /// Relative to the report folder.
    pub file: String,
    pub label: String,
    /// What the owner should look at, for a person step.
    pub person: Option<String>,
}

pub struct Outcome {
    pub status: Status,
    pub failure: Option<Failure>,
    /// Why it is not scriptable.
    pub reason: Option<String>,
    pub shots: Vec<Shot>,
    pub final_shot: Option<String>,
    pub notes: Vec<String>,
}

impl Outcome {
    /// A scenario during which the app or the runner panicked.
    pub fn panicked(message: String) -> Self {
        let failure =
            Failure { at: "scenario".into(), dump: None, step: String::new(), expected: "no panic".into(), actual: format!("panic: {message}") };
        Outcome { status: Status::Failed, failure: Some(failure), reason: None, shots: vec![], final_shot: None, notes: vec![] }
    }
}

/// Why a step didn't pass.
struct StepError {
    expected: String,
    actual: String,
    not_scriptable: bool,
    /// The whole query result of a failed expectation, for `dumps/<id>.json`.
    full: Option<Value>,
}

fn fail(expected: impl Into<String>, actual: impl Into<String>) -> StepError {
    StepError { expected: expected.into(), actual: actual.into(), not_scriptable: false, full: None }
}

/// A driver or engine error as a step failure; an observer this driver lacks as not scriptable.
fn from_err(what: &str, e: String) -> StepError {
    StepError { not_scriptable: e.starts_with(NOT_SCRIPTABLE), expected: format!("{what} succeeds"), actual: e, full: None }
}

const ACTIONS: &[&str] = &[
    "request",
    "cmd",
    "menu",
    "key",
    "text",
    "tool",
    "click",
    "drag",
    "pointer",
    "paste",
    "clipboard_set",
    "caret_paragraph",
    "dialog_open",
    "dialog_set",
    "dialog_confirm",
    "dialog_cancel",
    "caret",
    "select",
    "click_label",
    "focus_label",
    "click_in",
    "click_cell",
    "hover_cell",
    "drag_cell",
    "hover",
    "hover_label",
    "fixture",
    "screenshot",
    "person",
    "expect",
    "snapshot",
    "use",
];

struct Runner<'a> {
    d: &'a mut dyn Driver,
    setups: &'a Setups,
    /// `out` as an absolute path, for `$out` in step values.
    out_abs: PathBuf,
    id: String,
    vars: Map<String, Value>,
    snaps: Map<String, Value>,
    shots: Vec<Shot>,
    menus: Option<(Value, Value)>,
    depth: usize,
}

pub fn run(d: &mut dyn Driver, s: &Scenario, setups: &Setups, out: &Path) -> Outcome {
    if let Some(reason) = &s.not_scriptable {
        return Outcome {
            status: Status::NotScriptable,
            failure: None,
            reason: Some(reason.clone()),
            shots: vec![],
            final_shot: None,
            notes: vec![],
        };
    }
    let out_abs = std::path::absolute(out).unwrap_or_else(|_| out.to_path_buf());
    let mut r = Runner { d, setups, out_abs, id: s.id.clone(), vars: Map::new(), snaps: Map::new(), shots: vec![], menus: None, depth: 0 };
    let mut notes = Vec::new();
    let mut failure = None;
    let mut reason = None;
    let mut not_scriptable = false;
    let mut result = Ok(());
    if let Some(name) = &s.setup {
        result = r.run_setup(name);
    }
    if result.is_ok() && s.steps.is_empty() {
        result = Err(Box::new(("scenario".into(), String::new(), fail("at least one [[step]]", "none"))));
    }
    if result.is_ok() {
        // Announcements the setup made are not the scenario's.
        let _ = r.d.announcements();
        result = r.run_steps(&s.steps, "step");
    }
    if let Err(located) = result {
        let (at, step, e) = *located;
        if e.not_scriptable {
            not_scriptable = true;
            reason = Some(e.actual);
        } else {
            let dump = e.full.and_then(|v| {
                let file = format!("dumps/{}.json", s.id);
                let text = serde_json::to_string_pretty(&v).ok()?;
                std::fs::create_dir_all(out.join("dumps")).ok()?;
                std::fs::write(out.join(&file), text).ok()?;
                Some(file)
            });
            failure = Some(Failure { at, dump, step, expected: e.expected, actual: e.actual });
        }
    }
    let final_file = format!("shots/{}-final.png", s.id);
    let final_shot = match r.d.screenshot(&r.out_abs.join(&final_file)) {
        Ok(()) => Some(final_file),
        Err(e) => {
            notes.push(format!("final screenshot failed: {e}"));
            None
        }
    };
    let status = if not_scriptable {
        Status::NotScriptable
    } else if failure.is_some() {
        Status::Failed
    } else if r.shots.iter().any(|s| s.person.is_some()) {
        Status::Person
    } else {
        Status::Met
    };
    Outcome { status, failure, reason, shots: r.shots, final_shot, notes }
}

/// Problems a scenario has before it runs: an unknown setup, a step without exactly one known
/// action, an unknown `use`. Empty when it would load and start.
pub fn check(s: &Scenario, setups: &Setups) -> Vec<String> {
    fn steps(list: &[Value], label: &str, setups: &Setups, depth: usize, out: &mut Vec<String>) {
        for (i, step) in list.iter().enumerate() {
            let at = format!("{label} {}", i + 1);
            let Value::Object(map) = step else {
                out.push(format!("{at}: not a table"));
                continue;
            };
            if let Some(name) = map.get("use") {
                match name.as_str().and_then(|n| setups.get(n).map(|st| (n, st))) {
                    Some((n, st)) if depth < 8 => steps(st, &format!("setup {n} step"), setups, depth + 1, out),
                    Some(_) => out.push(format!("{at}: setups nested more than 8 deep")),
                    None => out.push(format!("{at}: no setup named {}", short(name, 60))),
                }
                continue;
            }
            let actions: Vec<&str> = ACTIONS.iter().copied().filter(|a| map.contains_key(*a)).collect();
            if actions.len() != 1 {
                out.push(format!("{at}: needs exactly one action, has {actions:?}"));
            }
        }
    }
    let mut out = Vec::new();
    if s.not_scriptable.is_some() {
        return out;
    }
    if let Some(name) = &s.setup {
        match setups.get(name) {
            Some(st) => steps(st, &format!("setup {name} step"), setups, 1, &mut out),
            None => out.push(format!("no setup named {name}")),
        }
    }
    if s.steps.is_empty() {
        out.push("no [[step]] (nothing would be checked)".into());
    }
    for k in &s.unknown_keys {
        out.push(format!("unknown key `{k}`"));
    }
    steps(&s.steps, "step", setups, 0, &mut out);
    out.dedup();
    out
}

/// A failed step: where, the step, and why (boxed: results stay small).
type Located = Box<(String, String, StepError)>;

impl Runner<'_> {
    fn run_setup(&mut self, name: &str) -> Result<(), Located> {
        let steps =
            self.setups.get(name).cloned().ok_or_else(|| {
                Box::new((format!("setup {name}"), String::new(), fail(format!("a setup named `{name}` in a _setups file"), "none")))
            })?;
        self.depth += 1;
        if self.depth > 8 {
            return Err(Box::new((format!("setup {name}"), String::new(), fail("setups nested at most 8 deep", "more"))));
        }
        let r = self.run_steps(&steps, &format!("setup {name} step"));
        self.depth -= 1;
        r
    }

    fn run_steps(&mut self, steps: &[Value], label: &str) -> Result<(), Located> {
        for (i, step) in steps.iter().enumerate() {
            let at = format!("{label} {}", i + 1);
            if let Some(name) = step.get("use").and_then(Value::as_str) {
                self.run_setup(name)?;
                continue;
            }
            self.step(step, &at).map_err(|e| Box::new((at.clone(), short(step, 240), e)))?;
        }
        Ok(())
    }

    fn step(&mut self, raw: &Value, at: &str) -> Result<(), StepError> {
        let Value::Object(map) = raw else { return Err(fail("a table", short(raw, 80))) };
        let actions: Vec<&str> = ACTIONS.iter().copied().filter(|a| map.contains_key(*a)).collect();
        let [action] = actions[..] else {
            return Err(fail(format!("exactly one action ({})", ACTIONS.join(", ")), format!("{actions:?}")));
        };
        let step = self.substitute(raw)?;
        let arg = step.get(action).cloned().unwrap_or(Value::Null);
        let result = match action {
            "expect" => return self.expect(&arg),
            "snapshot" => {
                let name = arg.get("name").and_then(Value::as_str).ok_or_else(|| fail("snapshot.name", "none"))?.to_string();
                let v = self.query(&arg)?;
                self.snaps.insert(name, v);
                return Ok(());
            }
            "screenshot" | "person" => {
                let n = self.shots.len() + 1;
                let file = format!("shots/{}-{n:02}.png", self.id);
                self.d.screenshot(&self.out_abs.join(&file)).map_err(|e| from_err("screenshot", e))?;
                let text = arg.as_str().unwrap_or_default().to_string();
                let (label, person) = if action == "person" { (at.to_string(), Some(text)) } else { (text, None) };
                self.shots.push(Shot { file, label, person });
                return Ok(());
            }
            _ => self.action(action, &arg, &step),
        };
        match (result, step.get("expect_error").and_then(Value::as_str)) {
            (Ok(v), None) => {
                if let Some(name) = step.get("save").and_then(Value::as_str) {
                    self.vars.insert(name.to_string(), v);
                }
                Ok(())
            }
            (Ok(v), Some(want)) => Err(fail(format!("an error containing \"{want}\""), format!("success: {}", short(&v, 200)))),
            (Err(e), Some(_)) if e.not_scriptable => Err(e),
            (Err(e), Some(want)) if e.actual.contains(want) => Ok(()),
            (Err(e), Some(want)) => Err(fail(format!("an error containing \"{want}\""), e.actual)),
            (Err(e), None) => Err(e),
        }
    }

    fn req(&mut self, method: &str, params: Value) -> Result<Value, StepError> {
        self.d.request(method, params).map_err(|e| from_err(method, e))
    }

    fn action(&mut self, action: &str, arg: &Value, step: &Value) -> Result<Value, StepError> {
        let params = || step.get("params").cloned().unwrap_or_else(|| json!({}));
        match action {
            "request" => {
                let m = arg.get("method").and_then(Value::as_str).ok_or_else(|| fail("request.method", "none"))?;
                self.req(m, arg.get("params").cloned().unwrap_or_else(|| json!({})))
            }
            "cmd" => {
                let id = arg.as_str().ok_or_else(|| fail("cmd = \"command.id\"", short(arg, 80)))?;
                self.req("engine.execute", json!({"command": id, "params": params()}))
            }
            "menu" => {
                let path = arg.as_str().ok_or_else(|| fail("menu = \"Menu › Item\"", short(arg, 80)))?;
                let (id, menu_params) = self.resolve_menu(path)?;
                let mut p = json!({"command": id});
                if let Some(mp) = menu_params {
                    p["params"] = mp;
                }
                self.req("ui.menu.invoke", p)
            }
            "key" => {
                let combo = arg.as_str().ok_or_else(|| fail("key = \"Shift+ArrowRight\"", short(arg, 80)))?;
                let p = parse_key(combo)?;
                let times = step.get("repeat").and_then(Value::as_u64).unwrap_or(1);
                let mut last = Value::Null;
                for _ in 0..times {
                    last = self.req("ui.key", p.clone())?;
                }
                Ok(last)
            }
            "text" => self.req("ui.text", json!({"text": arg})),
            "tool" => self.req("ui.tool.select", json!({"tool": arg})),
            "click" => {
                let mut p = match arg {
                    Value::Array(xy) => json!({"x": xy.first(), "y": xy.get(1)}),
                    _ => arg.clone(),
                };
                need_object(&p, "click = [x, y] or { x, y, … }", arg)?;
                self.canvas_to_screen(&mut p, &[("x", "y")])?;
                merge_mods(&mut p, step);
                self.req("ui.click", p)
            }
            "drag" => {
                let mut p = arg.clone();
                need_object(&p, "drag = { x, y, toX, toY, … }", arg)?;
                self.canvas_to_screen(&mut p, &[("x", "y"), ("toX", "toY")])?;
                merge_mods(&mut p, step);
                self.req("ui.drag", p)
            }
            "hover" => {
                let mut p = match arg {
                    Value::Array(xy) => json!({"x": xy.first(), "y": xy.get(1)}),
                    _ => arg.clone(),
                };
                self.canvas_to_screen(&mut p, &[("x", "y")])?;
                self.hover(p)
            }
            "hover_label" => {
                let (x, y) = self.label_point(arg)?;
                self.hover(json!({"x": x, "y": y}))
            }
            "fixture" => {
                let name = arg.as_str().ok_or_else(|| fail("fixture = \"<name>\"", short(arg, 80)))?;
                let as_name = step.get("as").and_then(Value::as_str);
                let path =
                    crate::fixtures::write(name, as_name, &self.out_abs.join("fixtures")).map_err(|e| fail(format!("fixture {name} written"), e))?;
                Ok(json!({"path": path.to_string_lossy()}))
            }
            "pointer" => {
                // An event may name a table cell (`cell = { row, col, fx, fy, dx, dy, … }`, as in
                // `click_cell`) instead of x and y.
                let mut p = arg.clone();
                if let Some(events) = p.get_mut("events").and_then(Value::as_array_mut) {
                    for e in events {
                        if let Some(at) = e.get("cell").cloned() {
                            let (x, y) = self.cell_point(&at)?;
                            e["x"] = json!(x);
                            e["y"] = json!(y);
                            if let Some(o) = e.as_object_mut() {
                                o.remove("cell");
                            }
                        }
                    }
                }
                self.req("ui.pointer", p)
            }
            "clipboard_set" => self.req("ui.clipboard.set", if arg.is_string() { json!({"text": arg}) } else { arg.clone() }),
            "paste" => self.req("ui.paste", if arg.is_string() { json!({"text": arg}) } else { arg.clone() }),
            "dialog_open" => self.req("ui.dialog.open", if arg.is_string() { json!({"id": arg}) } else { arg.clone() }),
            "dialog_set" => self.req("ui.dialog.set", arg.clone()),
            "dialog_confirm" => self.req("ui.dialog.confirm", json!({})),
            "dialog_cancel" => self.req("ui.dialog.cancel", json!({})),
            "caret" => {
                // The caret in a cell: the cell selected, then the caret to its text's start or end.
                let mut p = table_target(arg);
                p["row"] = arg.get("row").cloned().unwrap_or(json!(0));
                p["col"] = arg.get("col").cloned().unwrap_or(json!(0));
                let at = arg.get("at").and_then(Value::as_str).unwrap_or("end");
                let dir = match at {
                    "start" => "storyStart",
                    "end" => "storyEnd",
                    other => return Err(fail("caret.at = start | end", other)),
                };
                let r = self.req("engine.execute", json!({"command": "table.select", "params": p}))?;
                self.req("engine.execute", json!({"command": "text.move", "params": {"dir": dir}}))?;
                Ok(r)
            }
            "caret_paragraph" => {
                // The caret at the start or end of a story paragraph, by its index: offsets come from
                // the story's text (paragraphs are its "\n"-separated parts; offsets are UTF-8 bytes).
                let story = arg.get("story").cloned().ok_or_else(|| fail("caret_paragraph.story", "none"))?;
                let index =
                    arg.get("index").and_then(Value::as_u64).ok_or_else(|| fail("caret_paragraph.index (a number)", short(arg, 120)))? as usize;
                let at = arg.get("at").and_then(Value::as_str).unwrap_or("start");
                if !matches!(at, "start" | "end") {
                    return Err(fail("caret_paragraph.at = start | end", at));
                }
                let got = self.req("engine.execute", json!({"command": "story.get", "params": {"story": story}}))?;
                let text = got.get("text").and_then(Value::as_str).ok_or_else(|| fail("story.get text", short(&got, 120)))?;
                let mut start = 0;
                let mut para = None;
                for (i, p) in text.split('\n').enumerate() {
                    if i == index {
                        para = Some(p);
                        break;
                    }
                    start += p.len() + 1;
                }
                let para = para.ok_or_else(|| fail(format!("a paragraph {index}"), format!("{} paragraphs", text.split('\n').count())))?;
                let at = if at == "start" { start } else { start + para.len() };
                self.req("engine.execute", json!({"command": "text.select", "params": {"story": story, "anchor": at, "focus": at}}))
            }
            "select" => {
                let mut p = table_target(arg);
                for k in ["rows", "cols", "row", "col", "what"] {
                    if let Some(v) = arg.get(k) {
                        p[k] = v.clone();
                    }
                }
                self.req("engine.execute", json!({"command": "table.select", "params": p}))
            }
            "focus_label" => {
                let find = if arg.is_string() { json!({"name": arg}) } else { arg.clone() };
                let nodes = self.d.a11y().map_err(|e| from_err("a11y", e))?;
                let node = find_node(&nodes, &find).ok_or_else(|| fail(format!("a node {}", short(&find, 120)), "none in the accessibility tree"))?;
                let b: Vec<f32> = node
                    .get("bounds")
                    .and_then(Value::as_array)
                    .map(|b| b.iter().map(|v| v.as_f64().unwrap_or(0.0) as f32).collect())
                    .unwrap_or_default();
                let bounds: [f32; 4] = b.try_into().map_err(|_| fail("bounds on the node", short(&node, 160)))?;
                let text = |k: &str| node.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
                self.d.focus_node(&text("role"), &text("name"), bounds).map_err(|e| from_err("focus_label", e))?;
                Ok(Value::Null)
            }
            "click_label" => {
                let (x, y) = self.label_point(arg)?;
                let mut p = json!({"x": x, "y": y});
                merge_mods(&mut p, step);
                self.req("ui.click", p)
            }
            "click_in" => {
                // A point inside a rect (`[x0, y0, x1, y1]`) at fractions `fx`, `fy` of its size:
                // in canvas space (document coordinates, through the active tool) or on screen.
                let r = arg
                    .get("rect")
                    .and_then(Value::as_array)
                    .filter(|r| r.len() == 4)
                    .ok_or_else(|| fail("click_in.rect = [x0, y0, x1, y1]", short(arg, 120)))?;
                let n = |i: usize| r.get(i).and_then(Value::as_f64).unwrap_or(0.0);
                let f = |k: &str| arg.get(k).and_then(Value::as_f64).unwrap_or(0.5);
                let (x, y) = (n(0) + (n(2) - n(0)) * f("fx"), n(1) + (n(3) - n(1)) * f("fy"));
                if arg.get("space").and_then(Value::as_str) == Some("screen") {
                    let mut p = json!({"x": x, "y": y});
                    merge_mods(&mut p, step);
                    self.req("ui.click", p)
                } else {
                    let mut p = json!({"events": [{"kind": "down", "x": x, "y": y}, {"kind": "up", "x": x, "y": y}]});
                    merge_mods(&mut p, step);
                    if let Some(o) = p.as_object_mut() {
                        o.remove("button");
                        o.remove("count");
                    }
                    self.req("ui.pointer", p)
                }
            }
            "click_cell" => {
                // A click at a point of a table cell's drawn rect (`table.layout`): through the
                // active tool in canvas space, or with `real = true` as real pointer input.
                let (x, y) = self.cell_point(arg)?;
                if arg.get("real").and_then(Value::as_bool) == Some(true) {
                    let mut p = json!({"x": x, "y": y, "space": "canvas"});
                    self.canvas_to_screen(&mut p, &[("x", "y")])?;
                    merge_mods(&mut p, step);
                    self.req("ui.click", p)
                } else {
                    let mut p = json!({"events": [{"kind": "down", "x": x, "y": y}, {"kind": "up", "x": x, "y": y}]});
                    merge_mods(&mut p, step);
                    if let Some(o) = p.as_object_mut() {
                        o.remove("button");
                        o.remove("count");
                    }
                    self.req("ui.pointer", p)
                }
            }
            "hover_cell" => {
                let (x, y) = self.cell_point(arg)?;
                let mut p = json!({"x": x, "y": y, "space": "canvas"});
                self.canvas_to_screen(&mut p, &[("x", "y")])?;
                self.hover(p)
            }
            "drag_cell" => {
                // A real drag from one cell point to another (`to = { … }`) or by an offset
                // (`by = [dx, dy]`); `mods` and `modsAt` as in `drag`.
                let from = arg.get("from").ok_or_else(|| fail("drag_cell.from = { row, col, … }", short(arg, 120)))?;
                let (x, y) = self.cell_point(from)?;
                let (tx, ty) = if let Some(to) = arg.get("to") {
                    self.cell_point(to)?
                } else {
                    let by = arg.get("by").and_then(Value::as_array).filter(|b| b.len() == 2);
                    let by = by.ok_or_else(|| fail("drag_cell.to = { … } or by = [dx, dy]", short(arg, 120)))?;
                    (x + by[0].as_f64().unwrap_or(0.0), y + by[1].as_f64().unwrap_or(0.0))
                };
                let mut p = json!({"x": x, "y": y, "toX": tx, "toY": ty, "space": "canvas"});
                for k in ["mods", "modsAt"] {
                    if let Some(v) = arg.get(k) {
                        p[k] = v.clone();
                    }
                }
                self.canvas_to_screen(&mut p, &[("x", "y"), ("toX", "toY")])?;
                merge_mods(&mut p, step);
                self.req("ui.drag", p)
            }
            other => Err(fail("a known action", other)),
        }
    }

    /// A point of a table cell's drawn rect on the spread, in canvas coordinates: `fx`, `fy`
    /// (fractions of the rect, default 0.5) plus `dx`, `dy` (points). The cell is named as in
    /// [`Self::cell_rect`]. `x_of = { … }` takes the x from another cell's point (the same fields).
    fn cell_point(&mut self, arg: &Value) -> Result<(f64, f64), StepError> {
        let [x0, y0, x1, y1] = self.cell_rect(arg)?;
        let f = |k: &str| arg.get(k).and_then(Value::as_f64);
        let mut x = x0 + (x1 - x0) * f("fx").unwrap_or(0.5) + f("dx").unwrap_or(0.0);
        if let Some(other) = arg.get("x_of") {
            x = self.cell_point(other)?.0;
        }
        Ok((x, y0 + (y1 - y0) * f("fy").unwrap_or(0.5) + f("dy").unwrap_or(0.0)))
    }

    /// A table cell's drawn rect `[x0, y0, x1, y1]` on the spread, in canvas coordinates, from
    /// `table.layout`. `arg` names the cell: `row`, `col`; `story`, `table` (default: the table the
    /// selection is in); `repeated` picks a repeated header or footer copy (default false); `frame`
    /// and `nth` choose among several fragments of the same cell.
    fn cell_rect(&mut self, arg: &Value) -> Result<[f64; 4], StepError> {
        let mut target = table_target(arg);
        if let Some(o) = target.as_object_mut() {
            o.remove("frame");
        }
        let layout = self.req("engine.execute", json!({"command": "table.layout", "params": target}))?;
        let num = |k: &str| arg.get(k).and_then(Value::as_u64);
        let (Some(row), Some(col)) = (num("row"), num("col")) else {
            return Err(fail("a cell { row, col, … }", short(arg, 160)));
        };
        let repeated = arg.get("repeated").and_then(Value::as_bool).unwrap_or(false);
        let frame = num("frame");
        let nth = num("nth").unwrap_or(0) as usize;
        let cell = layout
            .get("cells")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|c| {
                c.get("row").and_then(Value::as_u64) == Some(row)
                    && c.get("col").and_then(Value::as_u64) == Some(col)
                    && c.get("repeated").and_then(Value::as_bool).unwrap_or(false) == repeated
                    && frame.is_none_or(|f| c.get("frame").and_then(Value::as_u64) == Some(f))
            })
            .nth(nth)
            .ok_or_else(|| fail(format!("a drawn cell {}", short(arg, 160)), "none in table.layout"))?;
        let r: Vec<f64> =
            cell.get("rect").and_then(Value::as_array).map(|a| a.iter().map(|v| v.as_f64().unwrap_or(0.0)).collect()).unwrap_or_default();
        let page = cell.get("page").and_then(Value::as_u64).ok_or_else(|| fail("a cell on a page", short(cell, 200)))?;
        if r.len() != 4 {
            return Err(fail("a cell rect [x, y, w, h]", short(cell, 200)));
        }
        // The cell's rect is in its page's coordinates; the pointer takes the spread's.
        let doc = self.req("document.inspect", json!({}))?;
        let page_x = doc
            .get("spreads")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .flat_map(|s| s.get("pages").and_then(Value::as_array).into_iter().flatten())
            .find(|p| p.get("index").and_then(Value::as_u64) == Some(page))
            .and_then(|p| p.get("bounds").and_then(Value::as_array).and_then(|b| b.first()).and_then(Value::as_f64))
            .ok_or_else(|| fail(format!("page {page} in document.inspect"), "none"))?;
        Ok([page_x + r[0], r[1], page_x + r[0] + r[2], r[1] + r[3]])
    }

    /// The middle of the first accessibility node matching `arg` (a name, or fields to match), in
    /// screen points.
    fn label_point(&mut self, arg: &Value) -> Result<(f64, f64), StepError> {
        let mut find = if arg.is_string() { json!({"name": arg}) } else { arg.clone() };
        // `fx`, `fy`: the point's fractions of the node's bounds (default the middle), for nodes whose
        // middle is shared with another node, such as the edge proxy's lines.
        let frac = |find: &mut Value, k: &str| find.as_object_mut().and_then(|o| o.remove(k)).and_then(|v| v.as_f64()).unwrap_or(0.5);
        let (fx, fy) = (frac(&mut find, "fx"), frac(&mut find, "fy"));
        let nodes = self.d.a11y().map_err(|e| from_err("a11y", e))?;
        let node = find_node(&nodes, &find).ok_or_else(|| fail(format!("a node {}", short(&find, 120)), "none in the accessibility tree"))?;
        let b = node.get("bounds").and_then(Value::as_array).ok_or_else(|| fail("bounds on the node", short(&node, 160)))?;
        let n = |i: usize| b.get(i).and_then(Value::as_f64).unwrap_or(0.0);
        Ok((n(0) + (n(2) - n(0)) * fx, n(1) + (n(3) - n(1)) * fy))
    }

    /// Moves the real pointer to `p` (`{x, y}`, screen points) and waits out egui's tooltip delay
    /// (0.5 s after the pointer stops) with time to spare.
    fn hover(&mut self, p: Value) -> Result<Value, StepError> {
        self.req("ui.move", json!({"x": p.get("x"), "y": p.get("y")}))?;
        self.d.wait(HOVER_WAIT_S);
        Ok(Value::Null)
    }

    /// With `space = "canvas"`, turns each (x, y) key pair of `p` from canvas coordinates (the
    /// document coordinates `ui.pointer` and `table.goToRow` use) into screen points through the
    /// active view (`ui.inspect`'s `canvasRect` and `view`), so real pointer input lands on the
    /// same spot of the page whatever the window layout. Removes `space`.
    fn canvas_to_screen(&mut self, p: &mut Value, pairs: &[(&str, &str)]) -> Result<(), StepError> {
        let Some(obj) = p.as_object_mut() else { return Ok(()) };
        match obj.remove("space").as_ref().and_then(Value::as_str) {
            None | Some("screen") => return Ok(()),
            Some("canvas") => {}
            Some(other) => return Err(fail("space = \"screen\" or \"canvas\"", other)),
        }
        let ui = self.req("ui.inspect", json!({}))?;
        let rect = ui.get("canvasRect").and_then(Value::as_array).filter(|r| r.len() == 4).ok_or_else(|| fail("a canvas in ui.inspect", "none"))?;
        let view = ui.get("view").filter(|v| v.is_object()).ok_or_else(|| fail("a view in ui.inspect", "none"))?;
        if view.get("rotation").and_then(Value::as_u64).unwrap_or(0) % 4 != 0 {
            return Err(fail("an unrotated view for canvas-space pointer input", short(view, 120)));
        }
        let zoom = view.get("zoom").and_then(Value::as_f64).ok_or_else(|| fail("view.zoom", short(view, 120)))?;
        let origin = view.get("origin").ok_or_else(|| fail("view.origin", short(view, 120)))?;
        let coord = |k: &str, i: usize| origin.get(k).or_else(|| origin.get(i)).and_then(Value::as_f64).unwrap_or(0.0);
        let (ox, oy) = (coord("x", 0), coord("y", 1));
        let (left, top) = (rect[0].as_f64().unwrap_or(0.0), rect[1].as_f64().unwrap_or(0.0));
        for (kx, ky) in pairs {
            if let (Some(x), Some(y)) = (obj.get(*kx).and_then(Value::as_f64), obj.get(*ky).and_then(Value::as_f64)) {
                obj.insert(kx.to_string(), json!(left + (x - ox) * zoom));
                obj.insert(ky.to_string(), json!(top + (y - oy) * zoom));
            }
        }
        Ok(())
    }

    /// `Menu › Sub › Item` to the menu entry's command id and the params the entry carries.
    fn resolve_menu(&mut self, path: &str) -> Result<(String, Option<Value>), StepError> {
        if self.menus.is_none() {
            let menus = self.req("ui.menu.list", json!({}))?;
            let commands = self.req("engine.commands", json!({}))?;
            self.menus = Some((menus, commands));
        }
        let Some((menus, commands)) = &self.menus else { unreachable!() };
        let norm = |s: &str| s.trim().trim_end_matches('…').trim_end_matches("...").trim().to_lowercase();
        let parts: Vec<String> = path.split(['›', '>']).map(norm).collect();
        let Some((leaf, dirs)) = parts.split_last() else { return Err(fail("a menu path", path)) };
        let label_of = |id: &str| {
            commands
                .as_array()
                .and_then(|a| a.iter().find(|c| c.get("id").and_then(Value::as_str) == Some(id)))
                .and_then(|c| c.get("label").and_then(Value::as_str))
                .map(str::to_string)
        };
        for top in menus.as_array().into_iter().flatten() {
            let (Some(name), Some(entries)) = (top.get(0).and_then(Value::as_str), top.get(1).and_then(Value::as_array)) else { continue };
            let mut stack = vec![norm(name)];
            for e in entries.iter().filter_map(Value::as_str) {
                if let Some(sub) = e.strip_prefix('>') {
                    stack.push(norm(sub));
                } else if e == "<" {
                    stack.pop();
                } else if let Some((_, rest)) = e.split_once(':') {
                    let mut it = rest.splitn(3, '|');
                    let id = it.next().unwrap_or_default();
                    let label = it.next().map(str::to_string).or_else(|| label_of(id)).unwrap_or_default();
                    if stack == dirs && norm(&label) == *leaf {
                        let params = it.next().and_then(|p| serde_json::from_str(p).ok());
                        return Ok((id.to_string(), params));
                    }
                }
            }
        }
        Err(fail(format!("a menu item {path}"), "no such item in the menus"))
    }

    fn query(&mut self, q: &Value) -> Result<Value, StepError> {
        let name = q.get("query").and_then(Value::as_str).ok_or_else(|| fail("query = \"…\"", short(q, 120)))?;
        let params = q.get("params").cloned().unwrap_or_else(|| json!({}));
        let v = match name {
            "a11y" => {
                let nodes = self.d.a11y().map_err(|e| from_err("a11y", e))?;
                match q.get("find") {
                    Some(f) => find_node(&nodes, f).unwrap_or(Value::Null),
                    None => Value::Array(nodes),
                }
            }
            "announcements" => json!(self.d.announcements().map_err(|e| from_err("announcements", e))?),
            "cursor" => self.d.cursor().map_err(|e| from_err("cursor", e))?,
            "clipboard" => json!(self.d.clipboard_out().map_err(|e| from_err("clipboard", e))?),
            "selection" => self.req("document.inspect", json!({}))?.get("selection").cloned().unwrap_or(Value::Null),
            "zip_entry" => crate::exports::zip_entry(&params).map_err(|e| from_err("zip_entry", e))?,
            "pdf_text" => crate::exports::pdf_text(&params).map_err(|e| from_err("pdf_text", e))?,
            "document" => self.req("document.inspect", json!({}))?,
            "cell_rect" => {
                let [x0, y0, x1, y1] = self.cell_rect(&params)?;
                json!({"x0": x0, "y0": y0, "x1": x1, "y1": y1})
            }
            m if ["ui.", "document.", "engine.", "app.", "agent."].iter().any(|p| m.starts_with(p)) => match self.req(m, params.clone()) {
                // `document.history` and the like are engine queries, not control methods.
                Err(e) if m.starts_with("document.") && e.actual.contains("unknown method") => {
                    self.req("engine.execute", json!({"command": m, "params": params}))?
                }
                r => r?,
            },
            cmd => self.req("engine.execute", json!({"command": cmd, "params": params}))?,
        };
        Ok(v)
    }

    fn expect(&mut self, e: &Value) -> Result<(), StepError> {
        // `error = "…"`: the query must fail with that text.
        let want_error = e.get("error").map(|w| w.as_str().unwrap_or_default().to_string());
        // `saved = "name"`: check a result kept earlier with `save`, without running a query.
        let queried = match e.get("saved").and_then(Value::as_str) {
            Some(n) => self.vars.get(n).cloned().ok_or_else(|| fail(format!("a saved value {n}"), "none saved")),
            None => self.query(e),
        };
        let v = match (queried, want_error) {
            (Ok(v), None) => v,
            (Ok(v), Some(want)) => return Err(fail(format!("an error containing \"{want}\""), format!("success: {}", short(&v, 200)))),
            (Err(err), Some(want)) if !err.not_scriptable => {
                return if err.actual.contains(&want) { Ok(()) } else { Err(fail(format!("an error containing \"{want}\""), err.actual)) };
            }
            (Err(err), _) => return Err(err),
        };
        // `save = "name"` keeps the whole result for later `$name/pointer` references.
        if let Some(name) = e.get("save").and_then(Value::as_str) {
            self.vars.insert(name.to_string(), v.clone());
        }
        let path = e.get("path").and_then(Value::as_str).unwrap_or("");
        let actual = v.pointer(path).cloned();
        let shown = |a: &Option<Value>| a.as_ref().map_or("nothing at that path".to_string(), |a| short(a, 300));
        let at = if path.is_empty() { String::new() } else { format!("{path} ") };
        let snap = |name: &Value| -> Result<Option<Value>, StepError> {
            let n = name.as_str().ok_or_else(|| fail("a snapshot name", short(name, 60)))?;
            let s = self.snaps.get(n).ok_or_else(|| fail(format!("a snapshot named {n}"), "none taken"))?;
            Ok(s.pointer(path).cloned())
        };
        let mut checked = false;
        for (k, want) in e.as_object().into_iter().flatten() {
            let ok = match k.as_str() {
                "query" | "saved" | "save" | "params" | "path" | "find" | "note" => continue,
                "equals" => actual.as_ref().is_some_and(|a| json_eq(a, want)),
                "not_equals" => actual.as_ref().is_some_and(|a| !json_eq(a, want)),
                "contains" => actual.as_ref().is_some_and(|a| contains(a, want)),
                "not_contains" => actual.as_ref().is_some_and(|a| !contains(a, want)),
                "exists" => actual.as_ref().is_some_and(|a| !a.is_null()) == want.as_bool().unwrap_or(true),
                "length" => actual.as_ref().and_then(length).map(|n| n as f64) == want.as_f64(),
                "changed" => actual != snap(want)?,
                "same" => actual.is_some() && actual == snap(want)?,
                "greater" | "less" => {
                    let bound = if want.is_string() { snap(want)?.and_then(|v| v.as_f64()) } else { want.as_f64() };
                    match (actual.as_ref().and_then(Value::as_f64), bound) {
                        (Some(a), Some(b)) => (k == "greater" && a - b > NUM_TOLERANCE) || (k == "less" && b - a > NUM_TOLERANCE),
                        _ => false,
                    }
                }
                other => {
                    return Err(fail(
                        "a known check (equals, not_equals, contains, not_contains, exists, length, changed, same, greater, less)",
                        other,
                    ));
                }
            };
            checked = true;
            if !ok {
                let want_shown = match k.as_str() {
                    "changed" | "same" | "greater" | "less" if want.is_string() => {
                        format!("{at}{k} {} ({})", want.as_str().unwrap_or_default(), shown(&snap(want)?))
                    }
                    _ => format!("{at}{k} {}", short(want, 300)),
                };
                // A list of objects without the wanted one: show the closest element, cut to the wanted keys.
                let got = match (k.as_str(), actual.as_ref(), want) {
                    ("contains", Some(Value::Array(items)), Value::Object(_)) => {
                        closest(items, want).map_or_else(|| shown(&actual), |c| format!("closest element {}", short(&c, 300)))
                    }
                    _ => shown(&actual),
                };
                return Err(StepError { full: Some(v.clone()), ..fail(want_shown, got) });
            }
        }
        if !checked {
            return Err(fail("a check in expect", "none"));
        }
        Ok(())
    }

    /// `"$name"` and `"$name/json/pointer"` strings anywhere in the step become saved values.
    fn substitute(&self, v: &Value) -> Result<Value, StepError> {
        Ok(match v {
            // `$out` is the run's output folder: `"$out/book.epub"`.
            Value::String(s) if s == "$out" || s.starts_with("$out/") => Value::String(format!("{}{}", self.out_abs.display(), &s[4..])),
            Value::String(s) if s.starts_with('$') && s.len() > 1 => {
                let rest = &s[1..];
                let (name, ptr) = rest.find('/').map_or((rest, ""), |i| (&rest[..i], &rest[i..]));
                let base = self.vars.get(name).ok_or_else(|| fail(format!("a saved value ${name}"), "none saved"))?;
                base.pointer(ptr).cloned().ok_or_else(|| fail(format!("{ptr} in ${name}"), short(base, 160)))?
            }
            Value::Array(a) => Value::Array(a.iter().map(|x| self.substitute(x)).collect::<Result<_, _>>()?),
            Value::Object(o) => {
                let mut m = Map::new();
                for (k, x) in o {
                    m.insert(k.clone(), self.substitute(x)?);
                }
                Value::Object(m)
            }
            other => other.clone(),
        })
    }
}

/// Seconds a hover waits: egui shows a tooltip 0.5 s after the pointer comes to rest.
const HOVER_WAIT_S: f32 = 1.0;

/// `story` and `table` of a caret or select step, when it names them.
fn table_target(arg: &Value) -> Value {
    let mut p = json!({});
    for k in ["story", "table", "frame"] {
        if let Some(v) = arg.get(k) {
            p[k] = v.clone();
        }
    }
    p
}

/// Fails a step whose pointer argument isn't a table.
fn need_object(p: &Value, expected: &str, arg: &Value) -> Result<(), StepError> {
    if p.is_object() { Ok(()) } else { Err(fail(expected, short(arg, 80))) }
}

/// The step's `button` and `count`, and its modifier flags as `mods` (held from the press; a
/// `mods` the action already gives keeps its own keys).
fn merge_mods(p: &mut Value, step: &Value) {
    // A non-table value is rejected by the action or by the request; indexing it would panic.
    if !p.is_object() {
        return;
    }
    for k in ["button", "count"] {
        if let Some(v) = step.get(k) {
            p[k] = v.clone();
        }
    }
    for k in ["shift", "alt", "cmd", "ctrl"] {
        if let Some(v) = step.get(k) {
            if !p.get("mods").is_some_and(Value::is_object) {
                p["mods"] = json!({});
            }
            if p["mods"].get(k).is_none() {
                p["mods"][k] = v.clone();
            }
        }
    }
}

/// `"Shift+Alt+ArrowRight"` to `ui.key` params. `Cmd` is the platform's command key (Ctrl off
/// macOS).
fn parse_key(combo: &str) -> Result<Value, StepError> {
    let mut p = json!({});
    let parts: Vec<&str> = if combo == "+" || combo.ends_with("++") { vec![combo.trim_end_matches('+'), "Plus"] } else { combo.split('+').collect() };
    let Some((key, mods)) = parts.split_last() else { return Err(fail("a key", combo)) };
    for m in mods.iter().filter(|m| !m.is_empty()) {
        let k = match m.to_lowercase().as_str() {
            "shift" => "shift",
            "alt" | "option" | "opt" => "alt",
            "cmd" | "command" => "cmd",
            "ctrl" | "control" => "ctrl",
            other => return Err(fail("Shift, Alt, Cmd or Ctrl", other)),
        };
        p[k] = json!(true);
    }
    p["key"] = json!(key);
    Ok(p)
}

/// The first node whose fields match `find`: `role` and `name` exactly, `name_contains` as a
/// substring, any other field by equality.
fn find_node(nodes: &[Value], find: &Value) -> Option<Value> {
    let f = find.as_object()?;
    nodes
        .iter()
        .find(|n| {
            f.iter().all(|(k, want)| match k.as_str() {
                "name_contains" => n.get("name").and_then(Value::as_str).zip(want.as_str()).is_some_and(|(a, b)| a.contains(b)),
                _ => n.get(k).is_some_and(|a| json_eq(a, want)),
            })
        })
        .cloned()
}

/// How far apart two numbers may be and still compare equal: the engine stores many values as f32,
/// so a tint of 0.2 reads back as 0.20000000298.
const NUM_TOLERANCE: f64 = 1e-5;

fn json_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => match (x.as_f64(), y.as_f64()) {
            (Some(x), Some(y)) => (x - y).abs() <= NUM_TOLERANCE,
            _ => x == y,
        },
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(x, y)| json_eq(x, y)),
        (Value::Object(x), Value::Object(y)) => x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| json_eq(v, w))),
        _ => a == b,
    }
}

/// Every key of `want` is in `a` with a matching value.
fn subset(a: &Value, want: &Value) -> bool {
    match (a, want) {
        (Value::Object(x), Value::Object(y)) => y.iter().all(|(k, w)| x.get(k).is_some_and(|v| subset(v, w))),
        _ => json_eq(a, want),
    }
}

fn contains(a: &Value, want: &Value) -> bool {
    match a {
        Value::String(s) => want.as_str().is_some_and(|w| s.contains(w)),
        Value::Array(items) => items.iter().any(|x| subset(x, want) || (x.is_string() && want.is_string() && contains(x, want))),
        Value::Object(_) => subset(a, want),
        _ => false,
    }
}

/// The object in `items` that matches most of `want`'s keys (at least one), with only those keys.
fn closest(items: &[Value], want: &Value) -> Option<Value> {
    let keys = want.as_object()?;
    let score = |x: &Value| keys.iter().filter(|(k, w)| x.get(k.as_str()).is_some_and(|v| subset(v, w))).count();
    let best = items.iter().filter(|x| x.is_object()).max_by_key(|x| score(x)).filter(|x| score(x) > 0)?;
    Some(Value::Object(keys.keys().filter_map(|k| best.get(k).map(|v| (k.clone(), v.clone()))).collect()))
}

fn length(v: &Value) -> Option<usize> {
    match v {
        Value::Array(a) => Some(a.len()),
        Value::String(s) => Some(s.chars().count()),
        Value::Object(o) => Some(o.len()),
        _ => None,
    }
}

/// A value on one line, cut at `max` characters.
pub fn short(v: &Value, max: usize) -> String {
    let s = match v {
        Value::String(s) => format!("{s:?}"),
        _ => v.to_string(),
    };
    if s.chars().count() > max { format!("{}…", s.chars().take(max).collect::<String>()) } else { s }
}
