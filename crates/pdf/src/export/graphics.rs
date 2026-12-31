use super::common::{device, tf, to_path};
use super::images::{
    CMYK_FALLBACK_CONVERTED_WARNING, CMYK_FALLBACK_WARNING, Class, Compression, ConvertedImage, DOWNSAMPLE_SKIPPED_WARNING, ImageColour,
    OrientedImage, RasterMode, UNCONVERTED_VECTORS_WARNING, UNCONVERTED_WARNING, cmyk_psd, cmyk_tiff, lossless, own_intent_count, own_intent_warning,
    raster, upright_placement, with_own_profile,
};
use super::pipeline::{relabel_catalog_version, relabel_pdf_header};
use super::*;

impl Exporter<'_> {
    /// A placed PDF as krilla embeds it. krilla refuses a PDF newer than the file it writes (the
    /// export fails at the end with `VersionMismatch(Pdf17)`), and PDF/X-4 is PDF 1.6 while
    /// VectorCraft and most tools write 1.7. PDF 1.7 changed nothing in how a page draws, so a 1.7
    /// file goes in as 1.6 (its header and catalog `/Version` relabelled, as
    /// `qpdf --force-version=1.6` does). A newer
    /// file is left out and the export fails naming it ([`Exporter::check_placed_versions`]).
    /// Returns the document with its page count.
    fn placed_pdf(&mut self, asset: &designcraft_doc::Asset, data: Arc<Vec<u8>>) -> Option<(krilla::pdf::PdfDocument, usize)> {
        use craft_pdf::syntax::PdfVersion as V;
        let Ok(pdf) = krilla::pdf::Pdf::new(data.clone()) else {
            self.warn(format!("{}: can't read the placed PDF", asset.name));
            return None;
        };
        let max = match self.version {
            PdfVersion::Pdf14 => V::Pdf14,
            PdfVersion::Pdf15 => V::Pdf15,
            PdfVersion::Pdf16 => V::Pdf16,
            PdfVersion::Pdf17 => V::Pdf17,
            PdfVersion::Pdf20 => V::Pdf20,
        };
        let have = pdf.version();
        if have <= max {
            let pages = pdf.pages().len();
            return Some((krilla::pdf::PdfDocument::new(Arc::new(pdf)), pages));
        }
        if have == V::Pdf17
            && max == V::Pdf16
            && let bytes = relabel_pdf_header(&data, b"%PDF-1.7", b"%PDF-1.6").unwrap_or_else(|| data.to_vec())
            && let Ok(pdf) = krilla::pdf::Pdf::new(Arc::new(relabel_catalog_version(bytes)))
            && pdf.version() <= max
        {
            self.warn(format!("{}: a PDF 1.7 placed in a PDF 1.6 file, embedded as PDF 1.6", asset.name));
            let pages = pdf.pages().len();
            return Some((krilla::pdf::PdfDocument::new(Arc::new(pdf)), pages));
        }
        let v = match have {
            V::Pdf17 => "PDF 1.7",
            V::Pdf20 => "PDF 2.0",
            _ => "a newer PDF",
        };
        self.too_new.push(format!("{} is {v}", asset.name));
        None
    }

    /// Fail with the names of placed PDFs too new for this export (see [`Exporter::placed_pdf`]).
    pub(super) fn check_placed_versions(&self) -> Result<()> {
        if self.too_new.is_empty() {
            return Ok(());
        }
        let v = self.version.as_str();
        Err(PdfError::Write(format!(
            "a placed PDF is newer than the {v} this export writes ({}): save it as {v} or older and place it again",
            self.too_new.join(", ")
        )))
    }

    /// The output of asset `id` ([`designcraft_doc::Asset::output_bytes`]), read once per
    /// export with its warning recorded. `None` when there is nothing to export (warned once, by
    /// name).
    pub(super) fn asset_output(&mut self, id: AssetId) -> Option<Output> {
        if let Some(o) = self.outputs.get(&id) {
            return o.clone();
        }
        let asset = self.doc.assets.get(&id)?;
        // Embedded bytes cost nothing to hand out again and aren't kept here: a graphic whose
        // converted image is shared by content then holds no second copy of them.
        let keep = asset.data.is_linked();
        let name = asset.name.clone();
        let out = match asset.output_bytes() {
            Ok(out) => {
                if let Some(w) = out.warning {
                    self.warn(w);
                }
                Some((out.bytes, name, out.proxied))
            }
            Err(e) => {
                self.warn(format!("image `{name}` was skipped: {e}"));
                None
            }
        };
        if keep {
            self.outputs.insert(id, out.clone());
        }
        out
    }

    /// Take the decoded size of the CMYK raster `data` (4 bytes a pixel) from the export's budget.
    /// The bytes taken, or `None` when it doesn't fit. An image whose size can't be read costs
    /// nothing: it can't be decoded either.
    pub(super) fn charge_cmyk_decode(&mut self, data: &[u8]) -> Option<u64> {
        let cost = designcraft_images::pixel_size(data).and_then(|(w, h)| u64::from(w).checked_mul(u64::from(h))?.checked_mul(4)).unwrap_or(0);
        self.cmyk_decode.take(cost).then_some(cost)
    }

    /// The bytes of asset `id` for this export, and its name.
    pub(super) fn asset_bytes(&mut self, id: AssetId) -> Option<(Arc<Vec<u8>>, String)> {
        self.asset_output(id).map(|(b, n, _)| (b, n))
    }

    #[cfg(test)]
    pub(super) fn load_image(&mut self, id: AssetId) -> Option<OrientedImage> {
        self.load_image_as(id, &ImageColour::STORED)
    }

    /// How graphic `g`'s image goes in under its Image Color Settings and the document's colour
    /// context: as stored when neither changes anything (no settings of its own, sRGB document
    /// RGB, colour management on).
    fn image_colour(&mut self, g: &designcraft_doc::Graphic) -> ImageColour {
        let cms = designcraft_color::cms::for_document(&self.doc.color_profiles);
        if g.color.is_none() && cms.rgb_is_srgb() && cms.settings().enabled {
            return ImageColour::STORED;
        }
        match self.asset_bytes(g.asset) {
            Some((bytes, _)) => ImageColour::of(&bytes, g.color.as_ref(), &cms),
            None => ImageColour::STORED,
        }
    }

    /// Count one more image written unconverted with an intent of its own, in the export's one
    /// warning about them.
    fn count_own_intent(&mut self) {
        match self.warnings.iter().position(|w| own_intent_count(w).is_some()) {
            Some(i) => {
                let n = own_intent_count(&self.warnings[i]).unwrap_or(0) + 1;
                self.warnings[i] = own_intent_warning(n);
            }
            None => self.warnings.push(own_intent_warning(1)),
        }
    }

    /// Asset `id`'s image read with `colour` (Image Color Settings): images that go in as
    /// stored share one conversion per asset; others are converted per asset and colour.
    pub(super) fn load_image_as(&mut self, id: AssetId, colour: &ImageColour) -> Option<OrientedImage> {
        let stored = colour.key() == 0;
        if stored && let Some(i) = self.images.get(&id) {
            return i.clone();
        }
        let asset = self.doc.assets.get(&id)?.clone();
        let Some((source, _)) = self.asset_bytes(id) else {
            if stored {
                self.images.insert(id, None);
            }
            return None;
        };
        // Use the same EPS preview as the renderer, preserving CMYK TIFF inks below. The
        // content cache is keyed on the bytes actually converted (and the placed width they are
        // sized for), so equal previews share one.
        let data = if designcraft_images::is_eps(&source) {
            let Some((proxy, _)) = designcraft_images::eps_proxy(&source) else {
                self.warn(format!("image `{}` could not be decoded and was skipped", asset.name));
                if stored {
                    self.images.insert(id, None);
                }
                return None;
            };
            Arc::new(proxy)
        } else {
            source
        };
        let placed = self.placed_widths.get(&id).copied();
        let key = (data, placed.map(f64::to_bits), colour.key(), self.opts.compresses_as_placed(asset.role));
        if let Some(converted) = self.images_by_content.get(&key).cloned() {
            for warning in converted.warnings {
                self.warn(format!("{}: {warning}", asset.name));
            }
            if stored {
                self.images.insert(id, Some(converted.image.clone()));
            }
            return Some(converted.image);
        }
        let data = &key.0;
        let fmt = craft_image_codecs::detect(data);
        #[cfg(test)]
        {
            self.image_conversions += 1;
        }
        // Many small files that decode to large CMYK rasters: charge the decoded size first.
        // A TIFF the CMYK decoder rejects (other inks, past its size limit) takes the RGB fallback,
        // which keeps no CMYK samples unless it converts into an Output destination. An image past
        // the per-image decode limit keeps nothing on any path, so it costs nothing and gets the
        // "could not be decoded" warning.
        let cmyk_source = !self.rgb_only
            && !designcraft_images::too_large_to_decode(data)
            && (designcraft_images::is_cmyk_psd(data)
                || (matches!(fmt, Some(craft_image_codecs::Format::Tiff))
                    && designcraft_images::is_cmyk_tiff(data)
                    && (self.to_cmyk.is_some() || designcraft_images::cmyk_tiff_is_decodable(data))));
        let charged = if cmyk_source { self.charge_cmyk_decode(data) } else { Some(0) };
        let Some(charged) = charged else {
            self.warn(format!("image `{}` could not be decoded and was skipped: the export's CMYK image memory budget is used up", asset.name));
            self.images.insert(id, None);
            return None;
        };
        let mut warnings = Vec::new();
        let mode = RasterMode::for_standard(self.opts.standard);
        let compression = Compression {
            settings: self.opts.compression_of(asset.role),
            legacy_jpeg: self.opts.compress_images,
            placed,
            to_cmyk: if self.rgb_only { None } else { self.to_cmyk.clone() },
            rgb_only: self.rgb_only,
            unconverted: Default::default(),
            downsample_skipped: Default::default(),
            kept_cmyk: Default::default(),
        };
        let img = match fmt {
            // An image past the decoding budget can't take its Image Color Settings. The stored
            // path below can't read it either, so it is skipped with a warning.
            _ if !stored && !designcraft_images::too_large_to_decode(data) => {
                let (img, converted) = with_own_profile(data, mode, &compression, colour, &self.cms);
                if img.is_some() && colour.intent.is_some() && !converted {
                    self.count_own_intent();
                }
                img
            }
            // A CMYK TIFF keeps its ink values (`image` decodes it to RGB, and 100% K would print
            // as four-colour black). PDF/A exports are RGB only.
            Some(craft_image_codecs::Format::Tiff) if !self.rgb_only && designcraft_images::is_cmyk_tiff(data) => {
                cmyk_tiff(data, mode, &compression).or_else(|| {
                    // Output conversion takes the RGB on to the destination.
                    let (w, img) = if compression.to_cmyk.is_some() {
                        (CMYK_FALLBACK_CONVERTED_WARNING, raster(data, fmt, mode, &compression))
                    } else {
                        (CMYK_FALLBACK_WARNING, lossless(data, fmt, mode))
                    };
                    warnings.push(w);
                    self.warn(format!("{}: {w}", asset.name));
                    img
                })
            }
            // A CMYK Photoshop file keeps its inks as a CMYK TIFF does; converted into an Output
            // destination, the fallback keeps CMYK samples too.
            _ if !self.rgb_only && designcraft_images::is_cmyk_psd(data) => {
                cmyk_psd(data, mode, &compression).or_else(|| raster(data, fmt, mode, &compression))
            }
            _ => raster(data, fmt, mode, &compression),
        };
        // The charge was the header's size, the admission check. The writer keeps what `cmyk_image`
        // left after downsampling, JPEG coding, a conversion or a fallback to RGB or to nothing, so
        // the difference goes back for later images. What the charge left out (an alpha plane, or
        // the inks an RGB image converted into the destination) is taken now, and an image it
        // doesn't fit for is skipped as one refused up front is: the budget bounds what is kept.
        let kept = if img.is_some() { compression.kept_cmyk.get() } else { 0 };
        self.cmyk_decode.give_back(charged.saturating_sub(kept));
        if !self.cmyk_decode.take(kept.saturating_sub(charged)) {
            self.cmyk_decode.give_back(charged);
            self.warn(format!("image `{}` could not be decoded and was skipped: the export's CMYK image memory budget is used up", asset.name));
            self.images.insert(id, None);
            return None;
        }
        if img.is_some() && compression.unconverted.get() {
            warnings.push(UNCONVERTED_WARNING);
            self.warn(format!("{}: {UNCONVERTED_WARNING}", asset.name));
        }
        if img.is_some() && compression.downsample_skipped.get() {
            warnings.push(DOWNSAMPLE_SKIPPED_WARNING);
            self.warn(format!("{}: {DOWNSAMPLE_SKIPPED_WARNING}", asset.name));
        }
        if img.is_none() {
            if data.is_empty() {
                // A linked file that wasn't found when the document was opened: nothing to decode.
                let at = asset.link.as_deref().map(|l| format!(" ({l})")).unwrap_or_default();
                self.warn(format!("image `{}` is missing{at} and was skipped", asset.name));
            } else {
                self.warn(format!("image `{}` could not be decoded and was skipped", asset.name));
            }
        }
        if let Some(image) = &img {
            // Share the original encoded payload. HashMap checks exact bytes after hashing,
            // so collisions cannot merge distinct images or their diagnostics.
            self.images_by_content.insert(key, ConvertedImage { image: image.clone(), warnings });
        }
        if stored {
            self.images.insert(id, img.clone());
        }
        img
    }

    /// Draw a placed graphic, inside its clipping path when it has one. `hidden` is the
    /// placed PDF's layer choice: `None` keeps the file's defaults, `Some(&[])` shows every layer.
    /// Without a choice of its own, a placed PDF takes the layer visibility the placement kept
    /// from import when the file has those layers; it warns when that choice is refused, when a
    /// choice of its own overrides the kept options, and for view, export and print states,
    /// which drawing never applies.
    pub(crate) fn graphic(&mut self, s: &mut Surface, g: &designcraft_doc::Graphic, hidden: Option<&[String]>) {
        // No layer choice of our own: apply the one the placement kept from InDesign, when the
        // placed PDF has those layers; otherwise keep the file's defaults and say so.
        // A choice of our own takes precedence, so the kept options aren't honoured: warn too.
        let imported = g.layer_options.as_deref();
        // PDF/A-2b keeps its raster path for layer choices: archival validation was not extended
        // to optional-content changes, so a choice kept from import isn't rewritten into the file.
        let opts = imported.filter(|_| hidden.is_none() && self.opts.standard != Standard::PdfA2b);
        let kept = opts.and_then(designcraft_doc::GraphicLayerOptions::kept_layer_choice);
        let kept = kept.and_then(|(hide, named)| self.takes_kept_layers(g.asset, &hide, &named).then_some(hide));
        if imported.is_some_and(|o| o.has_visibility_overrides() && (hidden.is_some() || kept.is_none() || o.has_state_overrides())) {
            self.warn(designcraft_doc::GRAPHIC_LAYER_RENDERING_WARNING);
        }
        let hidden = hidden.or(kept.as_deref());
        match g.clip_region().map(|(region, even_odd)| (to_path(&region), even_odd)) {
            Some((Some(clip), even_odd)) => {
                s.push_clip_path(&clip, if even_odd { &FillRule::EvenOdd } else { &FillRule::NonZero });
                self.graphic_unclipped(s, g, hidden);
                s.pop();
            }
            // A degenerate outline shows nothing, or everything when inverted.
            Some((None, even_odd)) => {
                if even_odd {
                    self.graphic_unclipped(s, g, hidden);
                }
            }
            None => self.graphic_unclipped(s, g, hidden),
        }
    }

    /// Whether the placed PDF takes the layer choice a placement kept from InDesign: every layer
    /// it names is in the PDF, and every layer the PDF hides by default is named (a choice shows
    /// every layer it doesn't hide). The prepared choice is cached under the key
    /// `graphic_placed_pdf` looks up, so drawing it doesn't parse the PDF again. The cache is
    /// keyed by the hidden layers only, so each placement's named layers are checked even when
    /// another placement already prepared the same choice. The answer, a refusal too, is kept per
    /// asset, hidden layers and named layers, so a placement drawn again doesn't parse the PDF again.
    pub(super) fn takes_kept_layers(&mut self, asset: AssetId, hide: &[String], named: &[String]) -> bool {
        let key = (asset, hide.to_vec(), named.to_vec());
        if let Some(&taken) = self.kept_layers.get(&key) {
            return taken;
        }
        let taken = self.prepare_kept_layers(asset, hide, named);
        self.kept_layers.insert(key, taken);
        taken
    }

    /// [`Self::takes_kept_layers`] without the memo: parses the PDF.
    fn prepare_kept_layers(&mut self, asset: AssetId, hide: &[String], named: &[String]) -> bool {
        let Some((bytes, _, proxied)) = self.asset_output(asset) else { return false };
        if proxied || !bytes.starts_with(b"%PDF") {
            return false;
        }
        #[cfg(test)]
        {
            self.pdf_preparations += 2;
        }
        let prepare = |choice| crate::optional_content::prepare(&bytes, choice);
        let (Ok(all), Ok(defaults)) = (prepare(Some(named)), prepare(None)) else { return false };
        if !defaults.hidden.iter().all(|id| all.hidden.contains(id)) {
            return false;
        }
        let request = (asset, Some(hide.to_vec()));
        if self.variants.contains_key(&request) {
            return true;
        }
        #[cfg(test)]
        {
            self.pdf_preparations += 1;
        }
        match prepare(Some(hide)) {
            Ok(variant) => {
                self.variants.insert(request, variant);
                true
            }
            Err(_) => false,
        }
    }

    pub(super) fn graphic_unclipped(&mut self, s: &mut Surface, g: &designcraft_doc::Graphic, hidden: Option<&[String]>) {
        if self.graphic_media_placeholder(s, g) || self.graphic_placed_pdf(s, g, hidden) || self.graphic_placed_svg(s, g) {
            return;
        }
        if self.colorized(s, g) {
            return;
        }
        let colour = self.image_colour(g);
        let Some(img) = self.load_image_as(g.asset, &colour) else { return };
        // The frame holds the upright image, as the canvas shows it (#3212).
        let ((w, h), upright) = upright_placement(img.orientation, (g.size.0.max(1e-3), g.size.1.max(1e-3)));
        let Some(size) = Size::from_wh(w as f32, h as f32) else { return };
        s.push_transform(&tf(g.xf * upright));
        s.draw_image(img.image, size);
        s.pop();
    }

    /// Video or sound without a poster: a dark frame with a play mark. `false` when `g` is not one.
    fn graphic_media_placeholder(&self, s: &mut Surface, g: &designcraft_doc::Graphic) -> bool {
        let Some(asset) = self.doc.assets.get(&g.asset) else { return false };
        if designcraft_doc::media_kind(&asset.mime).is_none() {
            return false;
        }
        let (w, h) = g.size;
        let (cx, cy, r) = (w / 2.0, h / 2.0, w.min(h) * 0.18);
        let mut tri = BezPath::new();
        tri.move_to((cx - r * 0.6, cy - r));
        tri.line_to((cx + r, cy));
        tri.line_to((cx - r * 0.6, cy + r));
        tri.close_path();
        s.push_transform(&tf(g.xf));
        s.set_stroke(None);
        // In the export's colours, so an Output conversion leaves no RGB behind.
        let fills = [(Rect::new(0.0, 0.0, w, h).to_path(0.1), Color::rgb8(48, 48, 52)), (tri, Color::rgb8(235, 235, 235))];
        for (bp, c) in fills.map(|(bp, c)| (bp, device(&c, self.color_out()))) {
            if let Some(p) = to_path(&bp) {
                s.set_fill(Some(Fill { paint: c.into(), ..Default::default() }));
                s.draw_path(&p);
            }
        }
        s.set_fill(None);
        s.pop();
        true
    }

    /// A placed PDF goes in as vectors (the page as a form XObject). `false` when `g` is not one.
    fn graphic_placed_pdf(&mut self, s: &mut Surface, g: &designcraft_doc::Graphic, hidden: Option<&[String]>) -> bool {
        let doc = self.doc;
        let Some(asset) = doc.assets.get(&g.asset) else { return false };
        let Some((bytes, _, proxied)) = self.asset_output(g.asset) else { return false };
        // A PDF by its bytes; a proxy (a raster) by the asset's type.
        if !(if proxied { asset.mime == "application/pdf" } else { bytes.starts_with(b"%PDF") }) {
            return false;
        }
        if proxied {
            // The preview shows every layer: with layers hidden or overridden it would show what
            // the document hides, so nothing is drawn (the canvas fails closed too).
            if hidden.is_some() {
                self.warn(format!("{}: the linked PDF is unavailable, so its layer choice can't be applied; the graphic was left out", asset.name));
                return true;
            }
            return false;
        }
        // Cropped to a box: the whole page, placed so that the box spans graphic space.
        let shown = asset.shown_box();
        let [l, t, r, b] = shown.unwrap_or([0.0, 0.0, 1.0, 1.0]);
        let (page_w, page_h) = (g.size.0 / (r - l), g.size.1 / (b - t));
        let Some(size) = Size::from_wh(page_w.max(1e-3) as f32, page_h.max(1e-3) as f32) else { return true };
        let request = (g.asset, hidden.map(<[String]>::to_vec));
        let variant = match self.variants.get(&request) {
            Some(variant) => variant.clone(),
            None => {
                #[cfg(test)]
                {
                    self.pdf_preparations += 1;
                }
                match crate::optional_content::prepare(&bytes, hidden) {
                    Ok(variant) => {
                        self.variants.insert(request, variant.clone());
                        variant
                    }
                    Err(error) => {
                        let message = match error {
                            PdfError::Write(message) => message,
                            other => other.to_string(),
                        };
                        self.layer_error.get_or_insert(PdfError::Write(format!("{}: {message}", asset.name)));
                        return true;
                    }
                }
            }
        };
        if let Some(warning) = variant.warning {
            self.warn(format!("{}: {warning}", asset.name));
        }
        self.warn_unconverted_vectors(&asset.name);
        let key = (g.asset, variant.hidden);
        let placed = match self.pdfs.get(&key) {
            Some(p) => p.clone(),
            None => {
                let p = self.placed_pdf(asset, variant.data);
                self.pdfs.insert(key, p.clone());
                p
            }
        };
        match placed {
            // krilla would fail the whole export at the end on a page the PDF doesn't have.
            Some((_, pages)) if asset.page as usize >= pages => {
                self.warn(format!("{}: the placed PDF has no page {}", asset.name, u64::from(asset.page) + 1));
            }
            Some((placed, _)) => {
                self.has_optional_content |= variant.has_optional_content;
                s.push_transform(&tf(g.xf));
                let clip = shown.and_then(|_| to_path(&Rect::new(0.0, 0.0, g.size.0, g.size.1).to_path(0.1)));
                if let Some(clip) = &clip {
                    s.push_clip_path(clip, &FillRule::NonZero);
                }
                s.push_transform(&tf(Affine::translate((-l * page_w, -t * page_h))));
                s.draw_pdf_page(&placed, size, asset.page as usize);
                s.pop();
                if clip.is_some() {
                    s.pop();
                }
                s.pop();
            }
            None => {}
        }
        true
    }

    /// With an Output conversion, says that a placed PDF or SVG keeps its own colours: its content
    /// goes in as it is, not converted into the destination (into sRGB, a CMYK image in an SVG or
    /// CMYK in a PDF stays CMYK).
    fn warn_unconverted_vectors(&mut self, name: &str) {
        if (self.to_cmyk.is_some() && !self.rgb_only) || self.srgb {
            self.warn(format!("{name}: {UNCONVERTED_VECTORS_WARNING}"));
        }
    }

    /// A placed SVG goes in as vectors too. `false` when `g` is not one.
    fn graphic_placed_svg(&mut self, s: &mut Surface, g: &designcraft_doc::Graphic) -> bool {
        let doc = self.doc;
        let Some(asset) = doc.assets.get(&g.asset) else { return false };
        if asset.mime != "image/svg+xml" {
            return false;
        }
        let Some((bytes, _, false)) = self.asset_output(g.asset) else { return false };
        self.warn_unconverted_vectors(&asset.name);
        let Some(size) = Size::from_wh(g.size.0.max(1e-3) as f32, g.size.1.max(1e-3) as f32) else { return true };
        let tree = self
            .svgs
            .entry(g.asset)
            .or_insert_with(|| {
                craft_pdf::write::svg::Document::parse(&bytes, craft_pdf::write::svg::Limits::default(), crate::svg_options::svg_options_for_pdf())
                    .ok()
                    .map(Arc::new)
            })
            .clone();
        match tree {
            Some(tree) => {
                s.push_transform(&tf(g.xf));
                if let Err(error) = tree.draw(s, size, craft_pdf::write::svg::SvgSettings::default()) {
                    self.warn(format!("{}: the placed SVG could not be drawn: {error}", asset.name));
                }
                if tree.omitted_svgs() > 0 {
                    self.warn(format!("{}: left out SVG images inside the placed SVG that are damaged or, together, too large", asset.name));
                }
                s.pop();
            }
            None => self.warn(format!("{}: can't read the placed SVG", asset.name)),
        }
        true
    }

    /// A greyscale or bitmap image coloured by the swatch applied to it (#1094), or a 1-bit
    /// (bitmap mode) image with no swatch applied (default `[Black]`): the swatch is painted
    /// through the image's ink coverage (its darkness), over 0% ink for a greyscale image, whose
    /// white is opaque, and with transparent white for a bitmap image. `false`, drawing nothing,
    /// when the image keeps its own colours: a colour image, an uncoloured greyscale image, or
    /// one with a missing swatch. The coverage follows Compression as the image itself would:
    /// downsampled for its widest placement per the grey class (the monochrome class for a
    /// bitmap image), and for a greyscale image a grey JPEG when the grey class's codec makes a
    /// decoded image JPEG (`jpeg`, or `auto` with `compress_images`); a bitmap's stays lossless.
    fn colorized(&mut self, s: &mut Surface, g: &designcraft_doc::Graphic) -> bool {
        let Some((bytes, _)) = self.asset_bytes(g.asset) else { return false };
        let default_black =
            || self.swatch_color(designcraft_color::swatch::BLACK, 1.0).unwrap_or_else(|| device(&Color::cmyk(0.0, 0.0, 0.0, 1.0), self.color_out()));
        let (tone, paint) = if g.fill.is_none() {
            if !designcraft_images::is_bitmap(&bytes) {
                return false;
            }
            (designcraft_images::Tone::Bitmap, default_black())
        } else {
            let Some(tone) = designcraft_images::tone(&bytes) else { return false };
            let paint = match self.swatch_color(&g.fill.swatch, g.fill.tint) {
                Some(paint) => paint,
                None if tone == designcraft_images::Tone::Bitmap && designcraft_images::is_bitmap(&bytes) => default_black(),
                None => return false,
            };
            (tone, paint)
        };
        let Some(rgba) = designcraft_images::decode_rgba(&bytes) else { return false };
        let compression = Compression {
            settings: self.opts.compression_of(self.doc.assets.get(&g.asset).map(|a| a.role).unwrap_or_default()),
            legacy_jpeg: self.opts.compress_images,
            placed: self.placed_widths.get(&g.asset).copied(),
            to_cmyk: None,
            rgb_only: false,
            unconverted: Default::default(),
            downsample_skipped: Default::default(),
            kept_cmyk: Default::default(),
        };
        let class = if tone == designcraft_images::Tone::Bitmap { Class::Mono } else { Class::Gray };
        let plan = compression.plan(class, rgba.dimensions(), false);
        if compression.downsample_skipped.get()
            && let Some(asset) = self.doc.assets.get(&g.asset)
        {
            let w = format!("{}: {DOWNSAMPLE_SKIPPED_WARNING}", asset.name);
            self.warn(w);
        }
        let Some(coverage) = CoverageImage::new(&rgba).and_then(|c| c.resampled(&plan)) else { return false };
        drop(rgba);
        let interpolate = RasterMode::for_standard(self.opts.standard).interpolate;
        let mask = match plan.quality {
            Some(q) if tone == designcraft_images::Tone::Gray => coverage.jpeg(q, interpolate),
            _ => None,
        };
        let Some(mask) = mask.or_else(|| Image::from_custom(coverage, interpolate).ok()) else { return false };
        let size = Size::from_wh(g.size.0.max(1e-3) as f32, g.size.1.max(1e-3) as f32);
        let (Some(size), Some(rect)) = (size, to_path(&Rect::new(0.0, 0.0, g.size.0, g.size.1).to_path(0.1))) else { return false };
        s.push_transform(&tf(g.xf));
        if tone == designcraft_images::Tone::Gray {
            let blank = self
                .swatch_color(designcraft_color::swatch::PAPER, 1.0)
                .unwrap_or_else(|| device(&Color::cmyk(0.0, 0.0, 0.0, 0.0), ColorOut { to_cmyk: None, ..self.color_out() }));
            s.set_fill(Some(Fill { paint: blank.into(), ..Default::default() }));
            s.draw_path(&rect);
        }
        let mut sb = s.stream_builder();
        let mut ms = sb.surface();
        ms.draw_image(mask, size);
        ms.finish();
        let stream = sb.finish();
        s.push_mask(krilla::mask::Mask::new(stream, krilla::mask::MaskType::Luminosity));
        s.set_fill(Some(Fill { paint: paint.into(), ..Default::default() }));
        s.draw_path(&rect);
        s.pop();
        s.set_fill(None);
        s.pop();
        true
    }
}

/// `paint` through `mask`'s coverage, a luminosity mask: the color's own inks (spot, process),
/// never an RGB raster. The shadow multiplies with what is beneath it, as InDesign's drop shadow
/// does by default (the shadow model has no blend mode of its own), so a spot under a black
/// shadow keeps its full ink.
pub(super) fn draw_coverage(s: &mut Surface, mask: &crate::ShadowMask, paint: krilla::color::Color) {
    let r = mask.rect;
    let (Some(size), Some(rect), Some(image)) = (
        Size::from_wh(r.width().max(1e-3) as f32, r.height().max(1e-3) as f32),
        to_path(&r.to_path(0.1)),
        CoverageImage::from_grey(mask.coverage.clone(), (mask.width, mask.height)),
    ) else {
        return;
    };
    let Ok(image) = Image::from_custom(image, false) else { return };
    let mut sb = s.stream_builder();
    let mut ms = sb.surface();
    ms.push_transform(&tf(Affine::translate((r.x0, r.y0))));
    ms.draw_image(image, size);
    ms.pop();
    ms.finish();
    let stream = sb.finish();
    s.push_blend_mode(krilla::blend::BlendMode::Multiply);
    s.push_mask(krilla::mask::Mask::new(stream, krilla::mask::MaskType::Luminosity));
    s.set_stroke(None);
    s.set_fill(Some(Fill { paint: paint.into(), ..Default::default() }));
    s.draw_path(&rect);
    s.set_fill(None);
    s.pop();
    s.pop();
}

/// The ink coverage of a greyscale or bitmap image (255 = black, 0 = white or transparent) as a
/// DeviceGray image, painted into a luminosity mask.
#[derive(Clone, Hash)]
pub(super) struct CoverageImage {
    pub(super) grey: Arc<Vec<u8>>,
    pub(super) size: (u32, u32),
}
