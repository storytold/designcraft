//! Background canvas rendering (native): a thread that owns its own `Renderer` and renders
//! requested regions while the UI keeps drawing the previous texture (shifted/scaled).
//! On wasm the canvas renders synchronously.

use std::sync::Arc;

use designcraft_compose::Cache;
use designcraft_doc::Document;
use designcraft_geom::Affine;
use designcraft_render::{Placed, RenderOptions, Rendered};

pub struct Job {
    pub token: u64,
    pub doc: Arc<Document>,
    pub cache: Arc<Cache>,
    pub placed: Vec<Placed>,
    pub w: u32,
    pub h: u32,
    pub view: Affine,
    pub opts: RenderOptions,
}

pub struct Done {
    pub token: u64,
    pub image: Rendered,
    pub ms: f64,
    /// The render drew images still decoding ([`designcraft_render::Renderer::images_pending`]).
    pub images_pending: bool,
}

#[cfg(not(target_arch = "wasm32"))]
pub struct Worker {
    tx: std::sync::mpsc::Sender<Job>,
    rx: std::sync::mpsc::Receiver<Done>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Worker {
    pub fn spawn(ctx: egui::Context) -> Option<Self> {
        let (tx, jobs) = std::sync::mpsc::channel::<Job>();
        let (done_tx, rx) = std::sync::mpsc::channel::<Done>();
        std::thread::Builder::new()
            .name("designcraft-render".into())
            .spawn(move || {
                let mut r = designcraft_render::Renderer::new();
                while let Ok(mut job) = jobs.recv() {
                    // Only the newest job matters.
                    while let Ok(newer) = jobs.try_recv() {
                        job = newer;
                    }
                    let t0 = crate::now_ms();
                    let image = r.render(&job.doc, &job.cache, &job.placed, (job.w, job.h), job.view, &job.opts);
                    if done_tx.send(Done { token: job.token, image, ms: crate::now_ms() - t0, images_pending: r.images_pending() }).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
            })
            .ok()?;
        Some(Worker { tx, rx })
    }
    pub fn submit(&self, job: Job) {
        let _ = self.tx.send(job);
    }
    pub fn poll(&self) -> Option<Done> {
        let mut last = None;
        while let Ok(d) = self.rx.try_recv() {
            last = Some(d);
        }
        last
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use serde_json::json;

    use super::*;

    /// A render runs inside the file roots its job carries: a linked image outside them is not
    /// read and drawn.
    #[test]
    fn a_render_runs_inside_the_roots_the_job_carries() {
        let dir = tempfile::tempdir().unwrap();
        let image = dir.path().join("art.png");
        std::fs::write(&image, designcraft_render::Rendered { width: 8, height: 8, pixels: [255, 0, 0, 255].repeat(64) }.to_png()).unwrap();
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
        app.run("file.place", json!({"path": image.to_string_lossy(), "x": 10, "y": 10, "width": 50})).unwrap();
        let st = app.session.active().unwrap();
        let doc = Arc::clone(&st.doc);
        let cache = Arc::clone(&app.session.cache);
        let placed = vec![Placed { spread: designcraft_doc::SpreadRef::Doc(0), xf: Affine::IDENTITY }];
        let job = |roots| Job {
            token: 1,
            doc: Arc::clone(&doc),
            cache: Arc::clone(&cache),
            placed: placed.clone(),
            w: 200,
            h: 100,
            view: Affine::IDENTITY,
            opts: RenderOptions::default(),
            roots,
        };
        let mut renderer = designcraft_render::Renderer::new();
        let allowed = render_confined(&mut renderer, &job(None));
        let denied = render_confined(&mut renderer, &job(Some(designcraft_engine::file_access::AutomationRoots::none())));

        assert_ne!(allowed.pixels, denied.pixels, "the linked image was drawn outside the roots");
    }
}

#[cfg(target_arch = "wasm32")]
pub struct Worker;
