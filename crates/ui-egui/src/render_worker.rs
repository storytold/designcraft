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
    /// The agent folder roots in force when the job was asked for.
    pub roots: Option<Arc<designcraft_engine::file_access::AutomationRoots>>,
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
fn render_confined(r: &mut designcraft_render::Renderer, job: &Job) -> Rendered {
    designcraft_engine::file_access::confine(job.roots.as_ref(), || r.render(&job.doc, &job.cache, &job.placed, (job.w, job.h), job.view, &job.opts))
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
                    let image = render_confined(&mut r, &job);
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
        let red = [255u8, 0, 0, 255];
        let rendered_red = |name: &str, roots, defer: bool| {
            let path = dir.path().join(name);
            std::fs::write(&path, designcraft_render::Rendered { width: 8, height: 8, pixels: red.repeat(64) }.to_png()).unwrap();
            let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
            app.run("file.new", json!({"pages": 1, "facingPages": false, "width": 200, "height": 100})).unwrap();
            app.run("file.place", json!({"path": path.to_string_lossy(), "x": 10, "y": 10, "width": 50})).unwrap();
            let st = app.session.active().unwrap();
            for asset in st.doc.assets.values() {
                asset.data.evict();
            }
            designcraft_render::images::clear();
            let job = Job {
                token: 1,
                doc: Arc::clone(&st.doc),
                cache: Arc::clone(&app.session.cache),
                placed: vec![Placed { spread: designcraft_doc::SpreadRef::Doc(0), xf: Affine::IDENTITY }],
                w: 200,
                h: 100,
                view: Affine::IDENTITY,
                opts: RenderOptions { defer_images: defer, ..Default::default() },
                roots,
            };
            let mut renderer = designcraft_render::Renderer::new();
            (0..100).any(|_| {
                let img = render_confined(&mut renderer, &job);
                if img.pixel(30, 30) == red {
                    return true;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
                false
            })
        };
        let allowed_roots = designcraft_engine::file_access::AutomationRoots::new(&[dir.path()], &[]).unwrap().unwrap();
        for defer in [false, true] {
            let allowed = rendered_red(&format!("allowed-{defer}.png"), Some(Arc::clone(&allowed_roots)), defer);
            assert!(allowed, "defer {defer}: the linked image inside the roots is drawn");
            let denied = rendered_red(&format!("denied-{defer}.png"), Some(designcraft_engine::file_access::AutomationRoots::none()), defer);
            assert!(!denied, "defer {defer}: the linked image outside the roots is not drawn");
        }
    }

    /// A restricted render does not draw linked pixels an earlier unrestricted render cached.
    #[test]
    fn a_restricted_render_does_not_draw_pixels_cached_by_an_allowed_one() {
        let dir = tempfile::tempdir().unwrap();
        let red = [255u8, 0, 0, 255];
        let path = dir.path().join("cached.png");
        std::fs::write(&path, designcraft_render::Rendered { width: 8, height: 8, pixels: red.repeat(64) }.to_png()).unwrap();
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"pages": 1, "facingPages": false, "width": 200, "height": 100})).unwrap();
        app.run("file.place", json!({"path": path.to_string_lossy(), "x": 10, "y": 10, "width": 50})).unwrap();
        let st = app.session.active().unwrap();
        for asset in st.doc.assets.values() {
            asset.data.evict();
        }
        designcraft_render::images::clear();
        let job = |roots| Job {
            token: 1,
            doc: Arc::clone(&st.doc),
            cache: Arc::clone(&app.session.cache),
            placed: vec![Placed { spread: designcraft_doc::SpreadRef::Doc(0), xf: Affine::IDENTITY }],
            w: 200,
            h: 100,
            view: Affine::IDENTITY,
            opts: RenderOptions::default(),
            roots,
        };
        let mut renderer = designcraft_render::Renderer::new();
        let allowed_roots = designcraft_engine::file_access::AutomationRoots::new(&[dir.path()], &[]).unwrap().unwrap();
        let warm = render_confined(&mut renderer, &job(Some(Arc::clone(&allowed_roots))));
        assert_eq!(warm.pixel(30, 30), red, "the allowed render warms the caches");
        let restricted = render_confined(&mut renderer, &job(Some(designcraft_engine::file_access::AutomationRoots::none())));
        assert_ne!(restricted.pixel(30, 30), red, "cached linked pixels are not drawn under roots that refuse the file");
    }

    /// A restricted render does not place a shadow image kept by an earlier render that could read
    /// the linked image.
    #[test]
    fn a_restricted_render_does_not_place_a_kept_shadow_of_a_linked_image() {
        let dir = tempfile::tempdir().unwrap();
        let red = [255u8, 0, 0, 255];
        let path = dir.path().join("shadow.png");
        std::fs::write(&path, designcraft_render::Rendered { width: 8, height: 8, pixels: red.repeat(64) }.to_png()).unwrap();
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"pages": 1, "facingPages": false, "width": 200, "height": 100})).unwrap();
        let placed = app.run("file.place", json!({"path": path.to_string_lossy(), "x": 40, "y": 20, "width": 40})).unwrap();
        let id = placed["id"].clone();
        app.run("object.effects", json!({"ids": [id], "effects": {"dropShadow": {"on": true, "size": 16.0, "distance": 8.0, "opacity": 1.0}}}))
            .unwrap();
        let st = app.session.active().unwrap();
        for asset in st.doc.assets.values() {
            asset.data.evict();
        }
        designcraft_render::images::clear();
        let job = |roots| Job {
            token: 1,
            doc: Arc::clone(&st.doc),
            cache: Arc::clone(&app.session.cache),
            placed: vec![Placed { spread: designcraft_doc::SpreadRef::Doc(0), xf: Affine::IDENTITY }],
            w: 200,
            h: 100,
            view: Affine::IDENTITY,
            opts: RenderOptions::default(),
            roots,
        };
        let mut renderer = designcraft_render::Renderer::new();
        let allowed_roots = designcraft_engine::file_access::AutomationRoots::new(&[dir.path()], &[]).unwrap().unwrap();
        let allowed = render_confined(&mut renderer, &job(Some(Arc::clone(&allowed_roots))));
        let none = designcraft_engine::file_access::AutomationRoots::none();
        let restricted = render_confined(&mut renderer, &job(Some(Arc::clone(&none))));
        let mut fresh = designcraft_render::Renderer::new();
        let reference = render_confined(&mut fresh, &job(Some(none)));
        assert_ne!(allowed.pixels, reference.pixels, "the allowed render drew the image and its shadow");
        let off = restricted.pixels.iter().zip(&reference.pixels).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
        assert!(off <= 1, "the restricted render places no kept shadow (off by {off})");
    }

    /// A restricted render does not reuse the retained CMYK view of a render that could read the
    /// linked image.
    #[test]
    fn a_restricted_render_does_not_reuse_the_ink_view_of_an_allowed_one() {
        let dir = tempfile::tempdir().unwrap();
        let red = [255u8, 0, 0, 255];
        let path = dir.path().join("ink.png");
        std::fs::write(&path, designcraft_render::Rendered { width: 8, height: 8, pixels: red.repeat(64) }.to_png()).unwrap();
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"pages": 1, "facingPages": false, "width": 200, "height": 100})).unwrap();
        let placed = app.run("file.place", json!({"path": path.to_string_lossy(), "x": 10, "y": 10, "width": 50})).unwrap();
        let id = placed["id"].clone();
        app.run("object.effects", json!({"ids": [id], "blend": "Multiply"})).unwrap();
        Arc::make_mut(&mut app.session.active_mut().unwrap().doc).settings.blend_space = designcraft_doc::BlendSpace::Cmyk;
        let st = app.session.active().unwrap();
        for asset in st.doc.assets.values() {
            asset.data.evict();
        }
        designcraft_render::images::clear();
        let job = |roots| Job {
            token: 1,
            doc: Arc::clone(&st.doc),
            cache: Arc::clone(&app.session.cache),
            placed: vec![Placed { spread: designcraft_doc::SpreadRef::Doc(0), xf: Affine::IDENTITY }],
            w: 200,
            h: 100,
            view: Affine::IDENTITY,
            opts: RenderOptions { blend_space_view: true, ..Default::default() },
            roots,
        };
        let mut renderer = designcraft_render::Renderer::new();
        let allowed_roots = designcraft_engine::file_access::AutomationRoots::new(&[dir.path()], &[]).unwrap().unwrap();
        let allowed = render_confined(&mut renderer, &job(Some(Arc::clone(&allowed_roots))));
        let none = designcraft_engine::file_access::AutomationRoots::none();
        let restricted = render_confined(&mut renderer, &job(Some(Arc::clone(&none))));
        let mut fresh = designcraft_render::Renderer::new();
        let reference = render_confined(&mut fresh, &job(Some(none)));
        assert_ne!(allowed.pixels, reference.pixels, "the allowed render drew the image through the ink path");
        let off = restricted.pixels.iter().zip(&reference.pixels).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
        assert!(off <= 1, "the restricted render draws no kept ink view (off by {off})");
    }

    /// A refused render does not remember the link as missing for a later render that may read it.
    #[test]
    fn a_denied_render_does_not_hide_the_image_from_a_later_allowed_render() {
        let dir = tempfile::tempdir().unwrap();
        let red = [255u8, 0, 0, 255];
        let path = dir.path().join("art.png");
        std::fs::write(&path, designcraft_render::Rendered { width: 8, height: 8, pixels: red.repeat(64) }.to_png()).unwrap();
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"pages": 1, "facingPages": false, "width": 200, "height": 100})).unwrap();
        app.run("file.place", json!({"path": path.to_string_lossy(), "x": 10, "y": 10, "width": 50})).unwrap();
        let st = app.session.active().unwrap();
        for asset in st.doc.assets.values() {
            asset.data.evict();
        }
        designcraft_render::images::clear();
        let job = |roots| Job {
            token: 1,
            doc: Arc::clone(&st.doc),
            cache: Arc::clone(&app.session.cache),
            placed: vec![Placed { spread: designcraft_doc::SpreadRef::Doc(0), xf: Affine::IDENTITY }],
            w: 200,
            h: 100,
            view: Affine::IDENTITY,
            opts: RenderOptions::default(),
            roots,
        };
        let mut renderer = designcraft_render::Renderer::new();
        let refused = render_confined(&mut renderer, &job(Some(designcraft_engine::file_access::AutomationRoots::none())));
        assert_ne!(refused.pixel(30, 30), red, "the refused render does not draw the image");
        let allowed_roots = designcraft_engine::file_access::AutomationRoots::new(&[dir.path()], &[]).unwrap();
        let drawn = render_confined(&mut renderer, &job(allowed_roots));
        assert_eq!(drawn.pixel(30, 30), red, "the later render inside the roots draws it");
    }
}

#[cfg(target_arch = "wasm32")]
pub struct Worker;
