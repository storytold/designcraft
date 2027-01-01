//! The pictures of document pages in the print previews: drawn on a thread of their own, one at a time and only while
//! they are asked for, and kept for as long as the document stays as it is.

use std::sync::Arc;

use designcraft_doc::Document;
use designcraft_render::{RenderOptions, Renderer};

/// How many pictures are kept, besides those the previews show.
const KEPT: usize = 24;

/// What a picture shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Key {
    /// The document as it was: [`Pages::version`].
    version: u64,
    /// The page, by its position from 0.
    page: usize,
    /// The pixels of its longer side.
    side: u32,
    gray: bool,
}

/// The document the pictures are of.
#[derive(Clone, Copy)]
pub(crate) struct Pages<'a> {
    pub(crate) doc: &'a Arc<Document>,
    pub(crate) cache: &'a Arc<designcraft_compose::Cache>,
    /// Another number for each state of the document.
    pub(crate) version: u64,
}

struct Job {
    key: Key,
    doc: Arc<Document>,
    cache: Arc<designcraft_compose::Cache>,
}

struct Done {
    key: Key,
    /// `None`: the page can't be drawn.
    picture: Option<egui::ColorImage>,
}

/// What there is to show of a page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PagePicture {
    Ready(egui::TextureId),
    /// It is still being drawn.
    Drawing,
    Failed,
}

struct Kept {
    key: Key,
    texture: Option<egui::TextureHandle>,
    /// The last pass that showed it.
    shown: u64,
}

/// The pictures. Each pass asks for the ones it shows between [`begin`](Self::begin) and [`finish`](Self::finish).
#[derive(Default)]
pub(crate) struct PageTextures {
    /// The one shown last comes last.
    kept: Vec<Kept>,
    /// Counts the passes.
    pass: u64,
    /// What this pass asked for and is not there.
    wanted: Vec<Job>,
    #[cfg(not(target_arch = "wasm32"))]
    worker: Option<Worker>,
    /// The worker has a job, so what else is wanted waits: a page no longer shown by then is never drawn.
    #[cfg(not(target_arch = "wasm32"))]
    drawing: bool,
}

impl PageTextures {
    /// Takes the pictures that are done, before the new pass, so that what the last one showed is known.
    pub(crate) fn begin(&mut self, ctx: &egui::Context) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let done: Vec<Done> = self.worker.iter().flat_map(|worker| worker.done.try_iter()).collect();
            for done in done {
                self.drawing = false;
                self.store(ctx, done);
            }
        }
        #[cfg(target_arch = "wasm32")]
        let _ = ctx;
        self.wanted.clear();
        self.pass += 1;
    }

    /// The picture of page `page` (from 0) of `pages` with `side` pixels along its longer side, in greys with `gray`. Until it is
    /// drawn, one of the page in another size stands in for it.
    pub(crate) fn get(&mut self, pages: Pages<'_>, page: usize, side: u32, gray: bool) -> PagePicture {
        let key = Key { version: pages.version, page, side, gray };
        if let Some(at) = self.kept.iter().position(|kept| kept.key == key) {
            return self.show(at);
        }
        self.wanted.push(Job { key, doc: pages.doc.clone(), cache: pages.cache.clone() });
        let other = self.kept.iter().rposition(|kept| Key { side, ..kept.key } == key && kept.texture.is_some());
        other.map_or(PagePicture::Drawing, |at| self.show(at))
    }

    /// The picture kept at `at`, which this pass shows.
    fn show(&mut self, at: usize) -> PagePicture {
        let kept = Kept { shown: self.pass, ..self.kept.remove(at) };
        let picture = kept.texture.as_ref().map_or(PagePicture::Failed, |texture| PagePicture::Ready(texture.id()));
        self.kept.push(kept);
        picture
    }

    /// Has the first picture drawn that this pass asked for and is not there.
    pub(crate) fn finish(&mut self, ctx: &egui::Context) {
        #[cfg(not(target_arch = "wasm32"))]
        if self.drawing {
            return;
        }
        if self.wanted.is_empty() {
            return;
        }
        let job = self.wanted.remove(0);
        #[cfg(not(target_arch = "wasm32"))]
        {
            if self.worker.is_none() {
                self.worker = Worker::spawn(ctx.clone());
            }
            if let Some(worker) = &self.worker {
                self.drawing = worker.jobs.send(job).is_ok();
                if !self.drawing {
                    self.worker = None;
                }
                return;
            }
        }
        // Without threads: one picture a frame.
        let done = Done { key: job.key, picture: draw(&mut renderer(), &job) };
        self.store(ctx, done);
        ctx.request_repaint();
    }

    /// Keeps the picture. When there are more than [`KEPT`], those go that the last pass didn't show, the oldest first: one that
    /// is shown would be asked for, and drawn, again.
    fn store(&mut self, ctx: &egui::Context, Done { key, picture }: Done) {
        let texture = picture.map(|picture| {
            let name = format!("print_page{}_{}", key.page, key.side);
            crate::widgets::load_texture(ctx, name, picture, egui::TextureOptions::LINEAR)
        });
        self.kept.retain(|kept| kept.key.version == key.version && kept.key != key);
        self.kept.push(Kept { key, texture, shown: self.pass });
        let mut over = self.kept.len().saturating_sub(KEPT);
        self.kept.retain(|kept| {
            let goes = over > 0 && kept.shown < self.pass;
            over -= usize::from(goes);
            !goes
        });
    }
}

fn renderer() -> Renderer {
    let mut renderer = Renderer::new();
    renderer.threads = 0;
    renderer
}

/// The page alone, without its bleed, on white.
fn draw(renderer: &mut Renderer, job: &Job) -> Option<egui::ColorImage> {
    let page = job.doc.page(job.key.page)?;
    let scale = f64::from(job.key.side) / page.width.max(page.height).max(1e-6);
    let opts = RenderOptions { printing_only: true, proxies: true, ..Default::default() };
    let drawn = renderer.render_page(&job.doc, &job.cache, job.key.page, scale, false, &opts)?;
    let mut picture = egui::ColorImage::from_rgba_premultiplied([drawn.width as usize, drawn.height as usize], &drawn.pixels);
    if job.key.gray {
        for pixel in &mut picture.pixels {
            *pixel = egui::Color32::from_gray(luma(*pixel));
        }
    }
    Some(picture)
}

/// The Rec. 709 grey that a page printed in Composite Gray has for `pixel`.
fn luma(pixel: egui::Color32) -> u8 {
    ((u32::from(pixel.r()) * 2126 + u32::from(pixel.g()) * 7152 + u32::from(pixel.b()) * 722 + 5000) / 10_000) as u8
}

#[cfg(not(target_arch = "wasm32"))]
struct Worker {
    jobs: std::sync::mpsc::Sender<Job>,
    done: std::sync::mpsc::Receiver<Done>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Worker {
    /// The thread ends when the previews drop their end of it.
    fn spawn(ctx: egui::Context) -> Option<Self> {
        let (jobs, asked) = std::sync::mpsc::channel::<Job>();
        let (send, done) = std::sync::mpsc::channel();
        let run = move || {
            let mut renderer = renderer();
            while let Ok(job) = asked.recv() {
                // A page that makes the renderer panic counts as one that can't be drawn.
                let picture = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| draw(&mut renderer, &job))).unwrap_or_else(|_| {
                    renderer = self::renderer();
                    None
                });
                if send.send(Done { key: job.key, picture }).is_err() {
                    break;
                }
                ctx.request_repaint();
            }
        };
        std::thread::Builder::new().name("print-preview".into()).spawn(run).ok()?;
        Some(Self { jobs, done })
    }
}

#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
mod tests {
    use super::*;
    use designcraft_engine::Session;
    use serde_json::json;

    fn pages(s: &Session) -> Pages<'_> {
        let st = s.active().unwrap();
        Pages { doc: &st.doc, cache: &s.cache, version: st.revision }
    }

    /// Asks for `page` until it is drawn, and says how it came out.
    fn drawn(textures: &mut PageTextures, ctx: &egui::Context, s: &Session, page: usize, side: u32) -> PagePicture {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            textures.begin(ctx);
            let picture = textures.get(pages(s), page, side, false);
            textures.finish(ctx);
            if textures.wanted.is_empty() && !textures.drawing {
                return picture;
            }
            assert!(std::time::Instant::now() < end, "page {page} is never drawn");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// A picture is drawn once and kept until the document changes, a page asked for in passing is not drawn at all, and one
    /// that can't be drawn says so.
    #[test]
    fn a_page_is_drawn_once_while_it_is_shown() {
        let ctx = egui::Context::default();
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 5})).unwrap();
        let mut textures = PageTextures::default();
        // The pager runs over pages 1 to 3 before the first is taken as drawn, and stops at 4.
        for page in 0..3 {
            textures.wanted.clear();
            textures.get(pages(&s), page, 64, false);
            textures.finish(&ctx);
        }
        let shown = drawn(&mut textures, &ctx, &s, 3, 64);
        assert!(matches!(shown, PagePicture::Ready(_)));
        assert_eq!(textures.kept.len(), 2, "pages 2 and 3 were passed over");
        textures.begin(&ctx);
        assert_eq!(textures.get(pages(&s), 3, 64, false), shown, "kept");
        assert_eq!(textures.get(pages(&s), 3, 128, false), shown, "another size stands in");
        assert_eq!(textures.get(pages(&s), 3, 64, true), PagePicture::Drawing, "colour is no stand-in for grey");
        s.execute("frame.create", &json!({"rect": [0, 0, 50, 50]})).unwrap();
        assert_eq!(textures.get(pages(&s), 3, 64, false), PagePicture::Drawing, "the document changed");
        assert_eq!(drawn(&mut textures, &ctx, &s, 99, 64), PagePicture::Failed);
    }

    /// A sheet of more pages than pictures are kept beside it comes to rest with a picture of each, also after a change of
    /// size, when pictures of the old size stand in; the pictures no longer shown go.
    #[test]
    fn a_sheet_of_many_pages_comes_to_rest() {
        const PAGES: usize = KEPT + 6;
        let ctx = egui::Context::default();
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": PAGES})).unwrap();
        let mut textures = PageTextures::default();
        for side in [64, 128, 192] {
            let mut passes = 0;
            loop {
                textures.begin(&ctx);
                let shown: Vec<PagePicture> = (0..PAGES).map(|page| textures.get(pages(&s), page, side, false)).collect();
                let resting = textures.wanted.is_empty();
                assert!(side == 64 || shown.iter().all(|picture| matches!(picture, PagePicture::Ready(_))), "{side}: {shown:?}");
                textures.finish(&ctx);
                if resting {
                    break;
                }
                passes += 1;
                assert!(passes <= PAGES, "{side}: a picture is drawn twice");
                let done = textures.worker.as_ref().unwrap().done.recv_timeout(std::time::Duration::from_secs(30)).unwrap();
                textures.drawing = false;
                textures.store(&ctx, done);
            }
            assert!(!textures.drawing);
        }
        assert!(textures.kept.len() <= PAGES + 1, "{}", textures.kept.len());
    }
}
