//! The app hosted in this process, as `examples/ui_shot.rs` hosts it: an `egui_kittest` harness
//! with offscreen wgpu, the window's control channel and its raw-input hook. Frames are stepped
//! one at a time, so a request waits for its reply and for its queued input instead of sleeping.

use crate::driver::{Driver, unwrap_reply};
use designcraft_engine::Session;
use designcraft_engine::clipboard::OwnCopy;
use designcraft_ui_egui::{ControlRequest, DesignApp, Services};
use egui::accesskit::{Live, Role, Toggled};
use egui_kittest::kittest::NodeT;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Frames a request may take to be answered.
const REPLY_FRAMES: usize = 600;
/// Frames the queued input of one request may take to be delivered.
const DRAIN_FRAMES: usize = 20_000;
/// Quiet frames after the last injected event before a request counts as settled.
const QUIET_FRAMES: usize = 3;

/// The test clipboard: what the app last copied, and every text it copied.
#[derive(Default)]
struct Clip {
    text: Option<String>,
    own: Option<OwnCopy>,
    log: Vec<String>,
    /// Another application copied (`ui.clipboard.set`): the system clipboard no longer holds a copy
    /// made here. Until then it is taken to, as a person's Copy leaves it, because control's own
    /// Copy never writes the system clipboard but the menu paths of Paste After and Paste Before
    /// check it.
    foreign: bool,
    /// What the emulated system clipboard reports as this app's copy.
    held: Option<OwnCopy>,
}

pub struct InProcess {
    harness: egui_kittest::Harness<'static, DesignApp>,
    tx: std::sync::mpsc::Sender<ControlRequest>,
    clip: Rc<RefCell<Clip>>,
    /// Announcement texts not yet read, and the status node's parts on the last frame.
    announced: Vec<String>,
    status_parts: Vec<String>,
}

impl InProcess {
    /// A fresh window with no document open, `width`×`height` points at 2×.
    pub fn new(width: f32, height: f32) -> Self {
        let clip = Rc::new(RefCell::new(Clip {
            held: Some(OwnCopy::Text(Arc::new(designcraft_doc::Story::new(designcraft_doc::StoryId(0))))),
            ..Default::default()
        }));
        let services = Services {
            write: Some(Box::new(|p: &str, b: &[u8]| std::fs::write(p, b).map_err(|e| e.to_string()))),
            read: Some(Box::new(|p: &str| std::fs::read(p).map_err(|e| e.to_string()))),
            clipboard_text: Some(Box::new({
                let clip = clip.clone();
                move || clip.borrow().text.clone()
            })),
            clipboard_write: Some(Box::new({
                let clip = clip.clone();
                move |formats, own| {
                    let mut c = clip.borrow_mut();
                    if let Some(t) = &formats.text {
                        c.log.push(t.clone());
                    }
                    c.text = formats.text;
                    c.own = own;
                }
            })),
            clipboard_own: Some(Box::new({
                let clip = clip.clone();
                move || {
                    let c = clip.borrow();
                    if c.foreign { None } else { c.own.clone().or_else(|| c.held.clone()) }
                }
            })),
            ..Default::default()
        };
        let (tx, rx) = std::sync::mpsc::channel::<ControlRequest>();
        let mut app = DesignApp::new(Session::new(), services).with_control(rx);
        app.integrated_titlebar = cfg!(target_os = "macos");
        app.custom_titlebar = cfg!(target_os = "windows");
        // The craft UI framework's runtime goes on the context before its first pass, as the desktop shell does.
        let ctx = egui::Context::default();
        app.install_framework(&ctx);
        let ready = Arc::new(AtomicBool::new(false));
        let mut harness = egui_kittest::Harness::builder()
            .with_context(ctx)
            .with_size(egui::vec2(width, height))
            .with_step_dt(1.0 / 60.0)
            .with_pixels_per_point(2.0)
            .with_max_steps(1_000_000)
            .wgpu()
            .build_ui_state(
                {
                    let ready = ready.clone();
                    move |ui, app: &mut DesignApp| {
                        // The builder runs frames before `max_texture_side` can be raised: wait for it.
                        if !ready.load(Ordering::Relaxed) {
                            return;
                        }
                        let ctx = ui.ctx().clone();
                        app.logic(&ctx);
                        app.ui(ui);
                    }
                },
                app,
            );
        harness.input_mut().max_texture_side = Some(8192);
        ready.store(true, Ordering::Relaxed);
        let mut me = Self { harness, tx, clip, announced: vec![], status_parts: vec![] };
        for _ in 0..6 {
            me.step();
        }
        me
    }

    /// One frame, with the app's synthetic input injected like the windowed app's raw-input hook
    /// does. Returns whether the hook injected any event.
    fn step(&mut self) -> bool {
        let mut raw = std::mem::take(self.harness.input_mut());
        let before = raw.events.len();
        let ctx = self.harness.ctx.clone();
        self.harness.state_mut().raw_input_hook(&ctx, &mut raw);
        let injected = raw.events.len() > before;
        *self.harness.input_mut() = raw;
        self.harness.step();
        self.note_announcements();
        injected
    }

    /// Steps until the hook has had nothing to inject for a few frames, then renders once: frames
    /// that aren't rendered keep their texture changes, and a pile of them times out the next
    /// render (see `ui_shot.rs`).
    fn settle(&mut self) -> Result<(), String> {
        let mut quiet = 0;
        for _ in 0..DRAIN_FRAMES {
            if self.step() {
                quiet = 0;
            } else {
                quiet += 1;
                if quiet >= QUIET_FRAMES {
                    let _ = self.harness.render();
                    return Ok(());
                }
            }
        }
        Err(format!("queued input still running after {DRAIN_FRAMES} frames"))
    }

    /// The craft runtime keeps each announcement on one live status node for a short while
    /// (its parts joined by ". "); a part that wasn't there on the previous frame is new.
    fn note_announcements(&mut self) {
        let mut parts = Vec::new();
        for node in self.harness.root().children_recursive() {
            let n = node.accesskit_node();
            if n.live() == Live::Off || n.role() != Role::Status {
                continue;
            }
            if let Some(label) = n.label() {
                let label = label.trim_end_matches('\u{200b}');
                parts.extend(label.split(". ").filter(|p| !p.is_empty()).map(str::to_string));
            }
        }
        for p in &parts {
            if !self.status_parts.contains(p) {
                self.announced.push(p.clone());
            }
        }
        self.status_parts = parts;
    }
}

impl Driver for InProcess {
    fn name(&self) -> &'static str {
        "in-process"
    }

    fn request(&mut self, method: &str, params: Value) -> Result<Value, String> {
        // The window's screenshot is taken by the native host after the frame; here it is a render.
        if method == "ui.screenshot" {
            let path = params.get("path").and_then(Value::as_str).ok_or("ui.screenshot needs `path` in-process")?;
            self.screenshot(Path::new(path))?;
            return Ok(json!({"path": path}));
        }
        if method == "ui.clipboard.set" {
            self.clip.borrow_mut().foreign = true;
        }
        let (req, reply) = ControlRequest::new(method, params);
        self.tx.send(req).map_err(|e| e.to_string())?;
        let mut answer = None;
        for _ in 0..REPLY_FRAMES {
            self.step();
            if let Ok(r) = reply.try_recv() {
                answer = Some(r);
                break;
            }
        }
        let answer = answer.ok_or_else(|| format!("{method}: no reply after {REPLY_FRAMES} frames"))?;
        self.settle()?;
        unwrap_reply(answer)
    }

    fn a11y(&mut self) -> Result<Vec<Value>, String> {
        let mut out = Vec::new();
        for node in self.harness.root().children_recursive() {
            let n = node.accesskit_node();
            if n.is_hidden() {
                continue;
            }
            let bounds = n.bounding_box().map(|_| {
                let r = node.rect();
                json!([r.min.x, r.min.y, r.max.x, r.max.y])
            });
            let checked = n.toggled().map(|t| match t {
                Toggled::True => json!(true),
                Toggled::False => json!(false),
                Toggled::Mixed => json!("mixed"),
            });
            out.push(json!({
                "role": format!("{:?}", n.role()),
                "name": n.label(),
                "value": n.value(),
                "description": n.description(),
                "enabled": !n.is_disabled(),
                "checked": checked,
                "selected": n.is_selected(),
                "focused": n.is_focused(),
                "bounds": bounds,
            }));
        }
        Ok(out)
    }

    fn announcements(&mut self) -> Result<Vec<String>, String> {
        Ok(std::mem::take(&mut self.announced))
    }

    fn cursor(&mut self) -> Result<Value, String> {
        let icon = format!("{:?}", self.harness.output().platform_output.cursor_icon);
        // The tooltip node's own text, or else its labelled descendants' (egui puts a text tooltip's
        // label in a child node).
        let text = |n: &egui_kittest::Node<'_>| n.accesskit_node().label().or_else(|| n.accesskit_node().value());
        let tooltip = self
            .harness
            .root()
            .children_recursive()
            .find(|n| n.accesskit_node().role() == Role::Tooltip && !n.accesskit_node().is_hidden())
            .and_then(|n| {
                text(&n).or_else(|| {
                    let parts: Vec<String> = n.children_recursive().filter_map(|c| text(&c)).collect();
                    (!parts.is_empty()).then(|| parts.join(" "))
                })
            });
        Ok(json!({"icon": icon, "tooltip": tooltip}))
    }

    fn clipboard_out(&mut self) -> Result<Vec<String>, String> {
        Ok(self.clip.borrow().log.clone())
    }

    fn wait(&mut self, seconds: f32) {
        // Frames are 1/60 s of app time each (the harness's step_dt).
        for _ in 0..(seconds * 60.0).ceil() as usize {
            self.step();
        }
        let _ = self.harness.render();
    }

    fn focus_node(&mut self, role: &str, name: &str, bounds: [f32; 4]) -> Result<(), String> {
        let hit = self.harness.root().children_recursive().find(|node| {
            let n = node.accesskit_node();
            if n.is_hidden() || n.bounding_box().is_none() || format!("{:?}", n.role()) != role || n.label().as_deref().unwrap_or_default() != name {
                return false;
            }
            let r = node.rect();
            [r.min.x, r.min.y, r.max.x, r.max.y] == bounds
        });
        hit.ok_or_else(|| format!("no node {role} \"{name}\" to focus"))?.focus();
        self.settle()
    }

    fn screenshot(&mut self, path: &Path) -> Result<(), String> {
        for _ in 0..3 {
            self.step();
        }
        let img = self.harness.render()?;
        img.save(path).map_err(|e| format!("save {}: {e}", path.display()))
    }
}
