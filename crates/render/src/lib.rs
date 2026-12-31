//! DesignCraft renderer: spreads → premultiplied RGBA pixels with `vello_cpu`.
//!
//! The renderer draws *document content only* (paper, page items, parent items, composed text,
//! placed images). Non-printing chrome — guides, frame edges, ports, selection — is drawn by the
//! UI as vector overlays so it stays crisp at any zoom.
//!
//! Callers pass a list of spreads with their placement on a shared canvas and a canvas → pixel
//! view transform, so the UI can render exactly its viewport with every visible spread.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::sync::Arc;

use designcraft_color::BlendMode as DcBlend;
use designcraft_compose::{Cache, ComposedStory, ShownOn};
use designcraft_doc::{Content, Document, Item, PageSide, SpreadRef, StoryId, StrokeAlign, StrokeType};
use designcraft_geom::{Affine, BezPath, Rect, Shape, Vec2};
use vello_cpu::kurbo;
use vello_cpu::peniko::{self, BlendMode, Compose, Mix};
use vello_cpu::{Pixmap, RenderContext, Resources};

pub use vello_cpu;

mod blendspace;
mod colorize;
pub mod damage;
mod fx;
pub mod glyphs;
mod grid;
mod pdf_bounds;
mod pdf_layers;
pub mod proxy;
pub use pdf_layers::{pdf_hide_layers, pdf_layers};

mod color;
mod decode;
mod draw;
mod driver;
mod export_image;
mod pdf_raster;
mod prepare;
mod stroke;
pub use stroke::{StrokeBand, stroke_bands, stroked_path};
pub use text::{EdgeLine, EdgeMark, edge_marks};
mod types;

use color::{PLATE, rect_overlaps, set_fill_paint};
pub use color::{blend_mode, color_of, proof_view};
pub(crate) use color::{overprints, screen_color};
use decode::halve;
pub use decode::{decode_pixmap, decode_pixmap_page, image_mime, image_size, natural_size};
pub use export_image::ImageColor;
pub use fx::level_proxy;
#[cfg(test)]
use pdf_raster::PDF_RENDERS;
pub use pdf_raster::{
    PASSWORD_PROTECTED, PdfRasterError, PrintPages, check_pdf_input_size, crop_pixmap, is_pdf, pdf_crop_box, pdf_crop_box_recorded,
    pdf_needs_password, pdf_page_box, pdf_page_count, pdf_page_png, pdf_page_png_checked, pdf_page_png_options_checked, pdf_page_size,
    pdf_page_sizes, pdf_user_box, render_pdf_page, render_pdf_page_checked, shown_box, unreadable_reason,
};
pub(crate) use types::Frame;
pub use types::{
    DisplayQuality, FrameStats, MAX_PAGE_PIXELS, MAX_SIDE, Placed, RenderOptions, Rendered, default_threads, effect_outset, effect_outset_through,
};
pub mod images;
mod text;

impl Rendered {
    pub fn to_straight(&self) -> Vec<u8> {
        let mut out = self.pixels.clone();
        for px in out.as_chunks_mut::<4>().0 {
            let a = px[3] as u32;
            if a != 0 && a != 255 {
                for c in &mut px[..3] {
                    *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
                }
            }
        }
        out
    }
    fn straight_rgba_padded(&self, label: &str) -> Option<Vec<u8>> {
        if self.width == 0 || self.height == 0 {
            return None;
        }
        let Some(len) = (self.width as usize).checked_mul(self.height as usize).and_then(|n| n.checked_mul(4)) else {
            log::error!("{label}: {}×{} image is too large", self.width, self.height);
            return None;
        };
        let mut px = self.to_straight();
        // `pixels` is public: a mismatched buffer is padded or cut to the stated size.
        px.resize(len, 0);
        Some(px)
    }
    /// PNG bytes (empty, with the error logged, if the image can't be encoded).
    pub fn to_png(&self) -> Vec<u8> {
        let Some(px) = self.straight_rgba_padded("PNG encode") else {
            return Vec::new();
        };
        let Ok(img) = craft_image_codecs::Image::from_u8(self.width, self.height, craft_image_codecs::ChannelLayout::Rgba, px) else {
            log::error!("PNG encode: {}×{} image is too large", self.width, self.height);
            return Vec::new();
        };
        match craft_image_codecs::encode(&img, craft_image_codecs::Format::Png, &Default::default()) {
            Ok(bytes) => bytes,
            Err(e) => {
                log::error!("PNG encode: {e}");
                Vec::new()
            }
        }
    }
    pub fn to_jpeg(&self, quality: u8) -> Vec<u8> {
        let Some(rgba) = self.straight_rgba_padded("JPEG encode") else {
            return Vec::new();
        };
        let rgb: Vec<u8> = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| {
                let a = p[3] as u32;
                let mix = |c: u8| ((c as u32 * a + 255 * (255 - a)) / 255) as u8;
                [mix(p[0]), mix(p[1]), mix(p[2])]
            })
            .collect();
        let Ok(img) = craft_image_codecs::Image::from_u8(self.width, self.height, craft_image_codecs::ChannelLayout::Rgb, rgb) else {
            log::error!("JPEG encode: {}×{} image is too large", self.width, self.height);
            return Vec::new();
        };
        let options = craft_image_codecs::EncodeOptions { jpeg_quality: quality.clamp(1, 100), ..Default::default() };
        match craft_image_codecs::encode(&img, craft_image_codecs::Format::Jpeg, &options) {
            Ok(bytes) => bytes,
            Err(e) => {
                log::error!("JPEG encode: {e}");
                Vec::new()
            }
        }
    }
    /// Straight-alpha RGBA at (x, y).
    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * self.width + x) * 4) as usize;
        let p = &self.pixels[i..i + 4];
        let a = p[3] as u32;
        if a == 0 {
            return [0, 0, 0, 0];
        }
        let un = |c: u8| ((c as u32 * 255 + a / 2) / a).min(255) as u8;
        [un(p[0]), un(p[1]), un(p[2]), p[3]]
    }
}

impl Default for RenderOptions {
    fn default() -> Self {
        Self {
            background: None,
            paper: true,
            printing_only: false,
            hidden: vec![],
            greek_below_px: 0.0,
            page_shadow: false,
            highlight_missing_fonts: false,
            highlight_hj: false,
            highlight_keeps: false,
            highlight_custom_tracking: false,
            condition_indicators: false,
            note_indicators: false,
            change_markup: false,
            tag_markers: false,
            plate: None,
            quality: DisplayQuality::High,
            rich_black: false,
            overprint_preview: false,
            blend_space_view: false,
            document_grid: vec![],
            spread_clips: vec![],
            defer_images: false,
            proxies: false,
            proof: None,
        }
    }
}

/// Reusable renderer: keeps the render context, the frame-space glyph paths of composed text
/// and (process-wide) decoded images between renders.
pub struct Renderer {
    ctx: Option<RenderContext>,
    resources: Resources,
    glyphs: text::GlyphCache,
    /// Composed stories looked up during the current render.
    stories: HashMap<(StoryId, ShownOn), Arc<ComposedStory>>,
    drawing_items: Vec<designcraft_doc::ItemId>,
    cmyk_view: Option<blendspace::CachedView>,
    /// Whether the last render ran the CMYK ink passes (only then is its view worth keeping).
    cmyk_ran: bool,
    /// Whether the last render drew an image still decoding in the background (a stand-in).
    images_pending: bool,
    /// Placed SVG assets drawn in the last render that left out damaged or over-limit embedded SVG
    /// images, in draw order without duplicates.
    omitted_svgs: Vec<designcraft_doc::AssetId>,
    /// Drop shadow and outer glow images kept between renders.
    kept: fx::KeptEffects,
    /// Drawing a group's silhouette for its drop shadow or outer glow: objects without effects.
    bare: bool,
    /// Frames with pasted-in items or anchored objects and a drop shadow or outer glow that casts,
    /// around the item being drawn; a text frame counts once for its object level and once for its
    /// Text level (see [`fx::MAX_NESTED_SILHOUETTE_DEPTH`]).
    casting_depth: u32,
    /// Silhouette passes of frames with pasted-in items or text that kept those objects' effects in the
    /// current render (tests).
    #[cfg(test)]
    nested_silhouette_passes: u32,
    /// Redraws of a text frame's body for its Text level's inner effects that kept the anchored
    /// objects' effects in the current render (tests).
    #[cfg(test)]
    coverage_redraws: u32,
    /// Drawing the proxy of this level's effects ([`level_proxy`]): its inner effects follow what
    /// it paints, not the frame's path.
    proxy: Option<designcraft_doc::Level>,
    #[cfg(test)]
    cmyk_passes: usize,
    /// Pixels the last ink pass covered (tests).
    #[cfg(test)]
    cmyk_pass_pixels: usize,
    /// Items the last ink pass drew (tests).
    #[cfg(test)]
    cmyk_pass_items: usize,
    /// Bands of rows the last ink passes' colours were converted in (tests).
    #[cfg(test)]
    cmyk_convert_bands: usize,
    pub threads: u16,
    pub stats: FrameStats,
}

impl Default for Renderer {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests;
