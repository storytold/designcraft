#[cfg(not(target_arch = "wasm32"))]
use super::EngineError;
#[cfg(test)]
use super::bytes::base64_encode;
use super::bytes::{base64_decode, from_bytes};
use super::{
    Affine, Asset, AssetId, Content, Graphic, Item, ItemId, PdfCrop, Rect, Result, Selection, Session, Shape, Value, bad, json, ok, shapes, str_param,
};
use designcraft_color::cms::{self, Policy};
use designcraft_doc::{ImageColor, ImageProfile};
use designcraft_images::colour::ImageKind;

use crate::cmd::imagecolor;
use crate::cmd::links::{FileLink, give_placed};
use crate::cmd::native_links::Pending;

pub(super) fn file_place(s: &mut Session, p: &Value) -> Result<Value> {
    // The file's size and time before it is read (a linked text file remembers them).
    let mut before = None;
    let (bytes, name, link) = if let Some(b) = str_param(p, "base64") {
        (base64_decode(b), str_param(p, "name").unwrap_or("image").to_string(), None)
    } else if let Some(path) = str_param(p, "path") {
        before = crate::cmd::datamerge::fingerprint_from_path(path);
        #[cfg(not(target_arch = "wasm32"))]
        let b = crate::io::read_file(path).map_err(EngineError::Other)?;
        #[cfg(target_arch = "wasm32")]
        let b: Vec<u8> = vec![];
        let name = std::path::Path::new(path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| path.into());
        (b, name, Some(path.to_string()))
    } else {
        s.ui_requests.push(crate::UiRequest::Pick { purpose: "place".into(), params: json!({}) });
        return ok();
    };
    // A frame named outright is not replaced while it is locked (the selected frame is the user's own choice).
    if let Some(fid) = crate::cmd::id_param(p, "frame")
        && s.doc()?.doc.item(fid).is_some_and(|it| it.locked)
    {
        return Err(bad("file.place", "the frame is locked"));
    }
    // Image Color Settings given with the place; refused for anything but a raster image.
    let color = imagecolor::place_color(&bytes, str_param(p, "colorProfile"), str_param(p, "renderingIntent")).map_err(|e| bad("file.place", e))?;
    if color.is_some() && p.get("loadCursor").and_then(Value::as_bool) == Some(true) {
        return Err(bad("file.place", "colorProfile and renderingIntent apply to an image placed at once, not one loaded into the place cursor"));
    }
    // A page of another layout (IDML or DesignCraft): its objects, as one group.
    let format = craft_file_formats::detect(&name, &bytes);
    if matches!(format, Some(craft_file_formats::Format::Idml | craft_file_formats::Format::DesignCraft)) {
        return place_layout_page(s, p, &bytes, format);
    }
    // Keep the EPS source for link comparison; rendering uses its preview at the bounding box size.
    let eps_size = eps_size(&bytes, "file.place")?;
    // A file placed from a path links to it unless `embed`.
    let embed = p.get("embed").and_then(Value::as_bool) == Some(true);
    let document = document_of(s);
    // Video and sound: a media frame (Window › Interactive › Media).
    if let Some(mime) = designcraft_doc::media_mime(&name) {
        let file = link.as_deref().map(|l| FileLink::of(std::path::Path::new(l), before));
        let mut asset = Asset { name, mime: mime.to_string(), ..Default::default() };
        let pending = give_placed(&mut asset, bytes, file, embed, document.as_deref());
        let r = crate::cmd::media::place_media(s, p, asset)?;
        prepare_placed(s, pending);
        return Ok(r);
    }
    // Text files (plain, Word, RTF) flow into frames.
    if designcraft_textimport::is_text_file(&name) {
        return crate::cmd::place_text::place_text(s, p, &name, &bytes, link, before);
    }
    let want_w = p
        .get("width")
        .filter(|value| !value.is_null())
        .map(|value| {
            value
                .as_f64()
                .filter(|width| width.is_finite() && *width > 0.0)
                .ok_or_else(|| bad("file.place", "`width` must be a finite number greater than zero"))
        })
        .transpose()?;
    // Image Import Options: which page of a PDF (1-based). A PDF compatible .ai is a PDF too.
    let is_pdf =
        format == Some(craft_file_formats::Format::Pdf) || (format == Some(craft_file_formats::Format::Illustrator) && bytes.starts_with(b"%PDF"));
    if is_pdf {
        designcraft_render::check_pdf_input_size(bytes.len()).map_err(|e| bad("file.place", e.to_string()))?;
    }
    // A PDF that opens only with a password says so rather than looking corrupt.
    let unreadable = |fallback: &str| match is_pdf && designcraft_render::pdf_needs_password(&bytes) {
        true => bad("file.place", designcraft_render::PASSWORD_PROTECTED),
        false => bad("file.place", fallback),
    };
    let pdf_page = match p.get("pdfPage").and_then(Value::as_u64) {
        Some(n) if is_pdf => {
            // A PDF compatible .ai the reader can't open has no page count to report: say it is
            // unreadable, as before pdfPage applied to .ai files, not "1 page(s)". Real PDFs keep their count of 1.
            let count = match designcraft_render::pdf_page_count(&bytes) {
                Some(count) => count,
                None if format == Some(craft_file_formats::Format::Illustrator) || designcraft_render::pdf_needs_password(&bytes) => {
                    return Err(unreadable("unsupported or corrupt image"));
                }
                None => 1,
            };
            let invalid_page = || bad("file.place", format!("the PDF has {count} page(s)"));
            let one_based = usize::try_from(n).map_err(|_| invalid_page())?;
            if one_based == 0 || one_based > count {
                return Err(invalid_page());
            }
            let zero_based = one_based.checked_sub(1).ok_or_else(invalid_page)?;
            u32::try_from(zero_based).map_err(|_| invalid_page())?
        }
        _ => 0,
    };
    let ((pw, ph), (nw, nh), svg_warning) = if pdf_page == 0 && designcraft_images::is_svg(&bytes) {
        let ((nw, nh), usage) = designcraft_images::svg_natural_size_with_usage(&bytes).ok_or_else(|| unreadable("unsupported or corrupt image"))?;
        let pw = nw.round().max(1.0) as u32;
        let ph = nh.round().max(1.0) as u32;
        ((pw, ph), (nw, nh), omitted_svg_warning(&name, &usage))
    } else {
        let (pw, ph) = match pdf_page {
            0 => designcraft_render::image_size(&bytes).ok_or_else(|| unreadable("unsupported or corrupt image"))?,
            n => designcraft_render::pdf_page_size(&bytes, n as usize)
                .map(|(w, h)| (w.round().max(1.0) as u32, h.round().max(1.0) as u32))
                .ok_or_else(|| unreadable("can't read that PDF page"))?,
        };
        // 72 ppi by default unless the file says otherwise; scale so it fits the page when huge. PDF pages
        // and SVGs keep their exact size: rounding it to whole points would stretch them unevenly.
        let (nw, nh) = natural_size(&bytes, eps_size, pdf_page, (pw, ph));
        ((pw, ph), (nw, nh), None)
    };
    // Image Import Options › Crop to: the graphic spans that box of the PDF page.
    let pdf_crop = match str_param(p, "pdfCrop") {
        Some(k) if is_pdf => PdfCrop::from_name(k)
            .ok_or_else(|| bad("file.place", format!("unknown pdfCrop `{k}` (crop, art, trim, bleed, media, contentVisible, contentAll)")))?,
        _ => PdfCrop::Crop,
    };
    let mime = designcraft_render::image_mime(&bytes).to_string();
    let file = link.as_deref().map(|l| FileLink::of(std::path::Path::new(l), before));
    let mut asset = Asset { page: pdf_page, name, mime, pixels: Some((pw, ph)), pdf_crop, ..Default::default() };
    // The graphic's natural size: the box in points (the whole page when the box can't be found,
    // and then the document says so).
    let cropped = crop_pdf_from(&mut asset, &bytes);
    let color = color.or_else(|| policy_color(&bytes));
    let pending = give_placed(&mut asset, bytes, file, embed, document.as_deref());
    let (bw, bh) = match cropped {
        Some(size) => size,
        None => {
            asset.pdf_crop = PdfCrop::Crop;
            (nw, nh)
        }
    };
    // A file joining the place cursor's queue goes after the ones already there, whatever is selected.
    let load_cursor_param = p.get("loadCursor").and_then(Value::as_bool) == Some(true);
    let append = p.get("append").and_then(Value::as_bool) == Some(true);
    let target_frame = crate::cmd::id_param(p, "frame").or_else(|| {
        if (load_cursor_param && append) || ["x", "y", "spread", "width"].iter().any(|key| p.get(*key).is_some_and(|value| !value.is_null())) {
            return None;
        }
        let st = s.active()?;
        st.selection.items.iter().copied().find(|i| st.doc.item(*i).is_some_and(|it| it.path.encloses_area() && it.takes_graphic()))
    });
    // `"spread": null` counts as omitted, like the other placement parameters.
    let spread = match p.get("spread") {
        Some(Value::Null) => designcraft_doc::SpreadRef::Doc(0),
        _ => crate::cmd::spread_param(p, "file.place")?,
    };
    let lid = s.doc()?.active_layer;
    let px = p.get("x").and_then(Value::as_f64);
    let py = p.get("y").and_then(Value::as_f64);
    if target_frame.is_none() && px.is_none() && py.is_none() && load_cursor_param {
        let mut r = load_cursor(s, asset, (bw, bh), append)?;
        if let Some(warning) = svg_warning {
            r["warnings"] = json!([warning]);
        }
        prepare_placed(s, pending);
        return Ok(r);
    }
    let mut r = s.edit(|d, sel| {
        let fresh = AssetId(d.alloc());
        let aid = d.add_asset(Asset { id: fresh, ..asset });
        // The width the whole page (or image) gets; the height follows the proportions.
        let w = match want_w {
            Some(w) => w,
            None => {
                let page_w = d.settings.page_width * 0.6;
                nw.min(page_w)
            }
        };
        let id = if let Some(fid) = target_frame {
            let it = d.item_mut(fid).ok_or(designcraft_doc::DocError::NoItem(fid))?;
            let r = it.inner_bounds();
            // Over the graphic it replaces, so the frame's crop and zoom carry over; else fill the
            // frame proportionally once. Auto-Fit stays off, so resizing the frame crops.
            let k = (r.width() / bw).max(r.height() / bh);
            let (gw, gh) = (bw * k, bh * k);
            let fill = Affine::translate((r.x0 + (r.width() - gw) / 2.0, r.y0 + (r.height() - gh) / 2.0)) * Affine::scale(k);
            let xf = in_place_of(it, (bw, bh)).unwrap_or(fill);
            validate_placement((bw, bh), r, xf, "file.place")?;
            it.content = Content::Graphic(Graphic { color: color.clone(), ..replacing_graphic(it, aid, (bw, bh), xf) });
            fid
        } else {
            let sp = d.spread(spread).ok_or_else(|| bad("file.place", "no such spread"))?;
            let pr = sp.pages.first().map(|pg| pg.margin_rect()).unwrap_or(Rect::new(36.0, 36.0, 300.0, 300.0));
            let (x, y) = (px.unwrap_or(pr.x0), py.unwrap_or(pr.y0));
            let id = ItemId(d.alloc());
            let k = w / nw;
            let r = crate::cmd::finite_rect("file.place", Rect::new(x, y, x + bw * k, y + bh * k))?;
            let xf = Affine::translate((x, y)) * Affine::scale(k);
            validate_placement((bw, bh), r, xf, "file.place")?;
            let mut it = Item::new(id, lid, Shape::Rectangle, shapes::rectangle(r));
            it.object_style = d.styles.default_graphic_frame.clone();
            if let Some(os) = d.styles.object_style(&it.object_style) {
                os.apply_to(&mut it);
            }
            it.content = Content::Graphic(Graphic {
                transparency: Default::default(),
                layer_options: None,
                asset: aid,
                size: (bw, bh),
                xf,
                clip: None,
                auto_fit: Default::default(),
                fit_align: 4,
                crop: [0.0; 4],
                wrap: Default::default(),
                fill: Default::default(),
                color: color.clone(),
            });
            d.insert_item(spread, it, None)?;
            id
        };
        *sel = Selection::items(vec![id]);
        Ok(json!({"id": id.0, "asset": aid.0}))
    })?;
    if let Some(warning) = svg_warning {
        r["warnings"] = json!([warning]);
    }
    prepare_placed(s, pending);
    Ok(r)
}

/// The Image Color Settings the colour policy gives a raster image placed from `bytes`: Use
/// Document Default where the policy of its colour model drops or converts profiles (RGB, grey,
/// indexed and bitmap images follow the RGB policy), none of its own (its embedded profile when
/// it has one) under Preserve Embedded Profiles. `None` for files that are no raster image and
/// with colour management off.
pub(crate) fn policy_color(bytes: &[u8]) -> Option<ImageColor> {
    let working = cms::working();
    let rgb = matches!(working.rgb_policy, Policy::Off | Policy::Convert);
    let cmyk = matches!(working.cmyk_policy, Policy::Off | Policy::Convert | Policy::PreserveNumbers);
    // Reading the file's colour model costs a decode of its header: skip it when nothing would change.
    if !working.enabled || !(rgb || cmyk) {
        return None;
    }
    let info = imagecolor::probe(bytes)?;
    let default = if info.kind == ImageKind::Cmyk { cmyk } else { rgb };
    default.then_some(ImageColor { profile: ImageProfile::DocumentDefault, intent: None })
}

/// [`policy_color`] for the image of asset `aid` in `d` (one loaded into the place cursor).
fn asset_policy_color(d: &designcraft_doc::Document, aid: AssetId) -> Option<ImageColor> {
    policy_color(&d.assets.get(&aid)?.data.load().ok()?)
}

/// The placed PDF `id` shows: its asset, and its bytes when they can be read as a PDF. `None`
/// when the item shows no graphic or the graphic isn't a PDF.
fn shown_pdf(d: &designcraft_doc::Document, id: ItemId) -> Option<(std::sync::Arc<Asset>, Option<std::sync::Arc<Vec<u8>>>)> {
    let (g, _) = shown_graphic(d.item(id)?)?;
    let a = d.assets.get(&g.asset)?;
    if a.mime != "application/pdf" {
        return None;
    }
    let bytes = a.data.load().ok().filter(|b| designcraft_render::is_pdf(b));
    Some((a.clone(), bytes))
}

/// `object.pdfPageInfo`: the page, page count and crop of a placed PDF.
pub(crate) fn pdf_page_info(s: &Session, p: &Value) -> Result<Value> {
    const C: &str = "object.pdfPageInfo";
    let st = s.doc()?;
    let d = &st.doc;
    let id = crate::cmd::id_param(p, "id")
        .or_else(|| st.selection.items.iter().copied().find(|id| shown_pdf(d, *id).is_some()))
        .ok_or_else(|| bad(C, "no selection"))?;
    let (a, bytes) = shown_pdf(d, id).ok_or_else(|| bad(C, "not a placed PDF"))?;
    let pages = bytes.as_deref().and_then(|b| designcraft_render::pdf_page_count(b)).ok_or_else(|| bad(C, "the placed PDF's file can't be read"))?;
    let artboards = a.name.rsplit_once('.').is_some_and(|(_, e)| e.eq_ignore_ascii_case("ai"));
    Ok(json!({"id": id.0, "page": a.page + 1, "pages": pages, "crop": a.pdf_crop.name(), "artboards": artboards}))
}

/// `object.pdfPage`: show another page (or artboard) of the selected placed PDFs, each in place of
/// the page it showed. A target that fails any check refuses the whole call.
pub(crate) fn pdf_page(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "object.pdfPage";
    let ids: Vec<ItemId> = {
        let d = &s.doc()?.doc;
        crate::cmd::targets(s, p)?.into_iter().filter(|id| shown_pdf(d, *id).is_some()).collect()
    };
    if ids.is_empty() {
        return Err(bad(C, "select a placed PDF"));
    }
    let page = p
        .get("page")
        .and_then(Value::as_u64)
        .and_then(|n| usize::try_from(n).ok())
        .filter(|n| *n >= 1)
        .ok_or_else(|| bad(C, "`page` must be a whole number from 1"))?;
    let crop = match str_param(p, "crop") {
        Some(k) => Some(
            PdfCrop::from_name(k)
                .ok_or_else(|| bad(C, format!("unknown pdfCrop `{k}` (crop, art, trim, bleed, media, contentVisible, contentAll)")))?,
        ),
        None => None,
    };
    // Each target's new asset and natural size, built before the edit.
    let mut next = Vec::new();
    {
        let d = &s.doc()?.doc;
        for id in ids {
            let Some((old, bytes)) = shown_pdf(d, id) else { continue };
            let bytes = bytes.ok_or_else(|| bad(C, "the placed PDF's file can't be read"))?;
            let count = designcraft_render::pdf_page_count(&bytes).ok_or_else(|| bad(C, "the placed PDF's file can't be read"))?;
            if page > count {
                return Err(bad(C, format!("the PDF has {count} page(s)")));
            }
            let (pw, ph) = designcraft_render::pdf_page_size(&bytes, page - 1).ok_or_else(|| bad(C, "can't read that PDF page"))?;
            let mut asset = Asset {
                page: (page - 1) as u32,
                pixels: Some((pw.round().max(1.0) as u32, ph.round().max(1.0) as u32)),
                pdf_crop: crop.unwrap_or(old.pdf_crop),
                pdf_recorded_box: None,
                proxy: None,
                ..(*old).clone()
            };
            let size = match crop_pdf_from(&mut asset, &bytes) {
                Some(size) => size,
                None => {
                    asset.pdf_crop = PdfCrop::Crop;
                    designcraft_render::natural_size(&bytes, page - 1).unwrap_or((pw, ph))
                }
            };
            next.push((id, asset, size));
        }
    }
    let ids: Vec<u64> = next.iter().map(|(id, ..)| id.0).collect();
    let shown_crop = next.first().map(|(_, a, _)| a.pdf_crop.name());
    // `edit` keeps the document unchanged when the closure fails, so a placement that can't be
    // validated leaves earlier targets unedited too.
    s.edit(|d, _| {
        for (id, asset, size) in next {
            let fresh = AssetId(d.alloc());
            let aid = d.add_asset(Asset { id: fresh, ..asset });
            let it = d.item_mut(id).ok_or(designcraft_doc::DocError::NoItem(id))?;
            let (bw, bh) = size;
            let r = it.inner_bounds();
            let k = (r.width() / bw).max(r.height() / bh);
            let (gw, gh) = (bw * k, bh * k);
            let fill = Affine::translate((r.x0 + (r.width() - gw) / 2.0, r.y0 + (r.height() - gh) / 2.0)) * Affine::scale(k);
            let xf = in_place_of(it, size).unwrap_or(fill);
            validate_placement(size, r, xf, C)?;
            // The same file, so its layer options still apply.
            let layer_options = shown_graphic(it).and_then(|(g, _)| g.layer_options.clone());
            it.content = Content::Graphic(Graphic { layer_options, ..replacing_graphic(it, aid, size, xf) });
        }
        Ok(())
    })?;
    Ok(json!({"ids": ids, "page": page, "crop": shown_crop}))
}

/// Have the hash and proxy of graphics just placed into the active document made in the
/// background ([`crate::cmd::native_links::prepare`]).
pub(crate) fn prepare_placed(s: &mut Session, pending: impl IntoIterator<Item = Pending>) {
    if let Ok(st) = s.doc_mut() {
        crate::cmd::native_links::prepare(st, pending.into_iter().collect());
    }
}

/// Sets `a.pdf_box` to where its `pdf_crop` box sits on its page and returns the box's size in
/// points. The crop box is the whole page and has none; nor has a page that can't be read, which
/// keeps its crop choice (a missing link relinked later gets its box then). Only a PDF with
/// another box chosen is read.
pub(crate) fn crop_pdf(a: &mut Asset) -> Option<(f64, f64)> {
    a.pdf_box = None;
    if !crops_pdf(a) {
        return None;
    }
    let bytes = a.data.load().ok()?;
    crop_pdf_from(a, &bytes)
}

/// [`crop_pdf`] with `a`'s bytes, `bytes`, in hand.
pub(crate) fn crop_pdf_from(a: &mut Asset, bytes: &[u8]) -> Option<(f64, f64)> {
    a.pdf_box = None;
    if !crops_pdf(a) || !designcraft_render::is_pdf(bytes) {
        return None;
    }
    let (frac, size) = designcraft_render::pdf_crop_box_recorded(bytes, a.page as usize, a.pdf_crop, a.pdf_recorded_box)?;
    a.pdf_box = Some(frac);
    // A Bounding Box crop records the box it is drawn with, in the page's user space, as a package
    // records it ([`Asset::pdf_recorded_box`]): a recorded box that was taken stays as it was, and
    // otherwise the box measured replaces it. IDML export writes that box without reading the file
    // again, so a link that is missing by then still gets the box it is drawn with.
    if matches!(a.pdf_crop, PdfCrop::ContentVisible | PdfCrop::ContentAll)
        && let Some(drawn) = designcraft_render::pdf_user_box(bytes, a.page as usize, frac)
        && !a.pdf_recorded_box.is_some_and(|r| r.iter().zip(drawn).all(|(x, y)| (x - y).abs() < 1e-6))
    {
        a.pdf_recorded_box = Some(drawn);
    }
    Some(size)
}

/// Whether `a` is a PDF placed with a box other than its crop box, which only its bytes locate.
fn crops_pdf(a: &Asset) -> bool {
    a.pdf_crop != PdfCrop::Crop && a.mime == "application/pdf"
}

/// A file to place: its bytes and name, and its link record when it was read from a path.
pub(crate) struct Source {
    pub bytes: Vec<u8>,
    pub name: String,
    file: Option<FileLink>,
    /// `embed: true`: the bytes are kept in the document instead of linking the file.
    embed: bool,
}

impl Source {
    /// Give `a` these bytes: linked to the file they were read from once the returned work is
    /// done, else embedded ([`give_placed`]). `a`'s `mime` and `page` are set.
    pub(crate) fn give(self, a: &mut Asset, document: Option<&std::path::Path>) -> Option<Pending> {
        give_placed(a, self.bytes, self.file, self.embed, document)
    }
}

/// The file of the document open in `s`, which relative links are recorded against.
pub(crate) fn document_of(s: &Session) -> Option<std::path::PathBuf> {
    s.doc().ok()?.path.as_deref().map(std::path::PathBuf::from)
}

/// The file `p` names: `{path, embed?}` or `{base64, name?}`. Its size and time are taken before
/// it is read, so a later version that replaces it while a network or syncing source is being
/// loaded isn't vouched for ([`crate::cmd::links::loaded_fingerprint`]).
pub(crate) fn read_source(p: &Value) -> Result<Source> {
    let embed = p.get("embed").and_then(Value::as_bool) == Some(true);
    if let Some(b) = str_param(p, "base64") {
        return Ok(Source { bytes: base64_decode(b), name: str_param(p, "name").unwrap_or("image").to_string(), file: None, embed });
    }
    let path = str_param(p, "path").ok_or_else(|| bad("place", "missing `path` or `base64`"))?;
    let before = crate::cmd::datamerge::fingerprint_from_path(path);
    #[cfg(not(target_arch = "wasm32"))]
    let b = crate::io::read_file(path).map_err(EngineError::Other)?;
    #[cfg(target_arch = "wasm32")]
    let b: Vec<u8> = vec![];
    let name = std::path::Path::new(path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| path.into());
    let file = Some(FileLink::of(std::path::Path::new(path), before));
    Ok(Source { bytes: b, name, file, embed })
}

fn eps_size(bytes: &[u8], command: &str) -> Result<Option<(f64, f64)>> {
    if !designcraft_images::is_eps(bytes) {
        return Ok(None);
    }
    designcraft_images::eps_size(bytes)
        .map(Some)
        .ok_or_else(|| bad(command, "the EPS has a missing or invalid bounding box (dimensions must be 0.001–20,000 points)"))
}

/// A file's natural size in points, as File › Place sizes its graphic before a PDF crop: an EPS's
/// bounding box (`eps`), else the size the file states (a PDF page, an SVG, a raster at its
/// resolution), else its pixel size `px` at 72 ppi.
pub(crate) fn natural_size(bytes: &[u8], eps: Option<(f64, f64)>, page: u32, px: (u32, u32)) -> (f64, f64) {
    eps.or_else(|| designcraft_render::natural_size(bytes, page as usize)).unwrap_or((px.0 as f64, px.1 as f64))
}

/// The graphic `frame` shows (in it, or as the one graphic pasted into it) and the transform from
/// that graphic's frame space into `frame`'s.
fn shown_graphic(frame: &Item) -> Option<(&Graphic, Affine)> {
    match &frame.content {
        Content::Graphic(g) => Some((g, Affine::IDENTITY)),
        Content::Group { items } if frame.has_nested_items() => match items.as_slice() {
            [c] => match &c.content {
                Content::Graphic(g) => Some((g, c.xf)),
                _ => None,
            },
            _ => None,
        },
        _ => None,
    }
}

/// A new graphic for `asset` placed with `xf` into a frame. Replacing the one `frame` shows, it
/// keeps that one's Frame Fitting Options (Auto-Fit, Align From, Crop Amount), its swatch and its
/// graphic-level transparency. Its clipping path and its own text wrap are not kept: both can be
/// traced from the old image.
fn replacing_graphic(frame: &Item, asset: AssetId, size: (f64, f64), xf: Affine) -> Graphic {
    let base = Graphic {
        transparency: Default::default(),
        layer_options: None,
        asset,
        size,
        xf,
        clip: None,
        auto_fit: Default::default(),
        fit_align: 4,
        crop: [0.0; 4],
        wrap: Default::default(),
        fill: Default::default(),
        color: None,
    };
    match shown_graphic(frame) {
        Some((old, _)) => Graphic {
            transparency: old.transparency.clone(),
            auto_fit: old.auto_fit,
            fit_align: old.fit_align,
            crop: old.crop,
            fill: old.fill.clone(),
            ..base
        },
        None => base,
    }
}

/// Where a graphic of natural `size` goes when it replaces the one `frame` shows (in the frame, or
/// as the one graphic pasted into it): over the same area, scaled to cover it and centred on it,
/// so the frame's crop and zoom carry over. An edited copy of the same picture lands exactly where
/// the old one was. With Auto-Fit on, the frame's fitting and Align From place it instead, as they
/// would on the next resize. `None` when the frame shows no graphic, or the result isn't finite.
fn in_place_of(frame: &Item, size: (f64, f64)) -> Option<Affine> {
    let (old, outer) = shown_graphic(frame)?;
    let ((ow, oh), (nw, nh)) = (old.size, size);
    // Written so a NaN size fails too.
    if !(ow > 0.0 && oh > 0.0 && nw > 0.0 && nh > 0.0) {
        return None;
    }
    let k = (ow / nw).max(oh / nh);
    let xf = outer * old.xf * Affine::translate(((ow - nw * k) / 2.0, (oh - nh * k) / 2.0)) * Affine::scale(k);
    let xf = if old.auto_fit == designcraft_doc::Fitting::None {
        xf
    } else {
        Graphic { size, xf, ..old.clone() }.fitted(frame.inner_bounds(), old.auto_fit)?
    };
    xf.as_coeffs().iter().all(|n| n.is_finite()).then_some(xf)
}

/// Fitting can overflow even with finite inputs. Never persist NaN/Inf as JSON nulls.
pub(crate) fn validate_placement(size: (f64, f64), frame: Rect, xf: Affine, command: &str) -> Result<()> {
    let valid_rect = |r: Rect| [r.x0, r.y0, r.x1, r.y1, r.width(), r.height()].iter().all(|n| n.is_finite()) && r.width() >= 0.0 && r.height() >= 0.0;
    if !size.0.is_finite()
        || !size.1.is_finite()
        || size.0 <= 0.0
        || size.1 <= 0.0
        || !valid_rect(frame)
        || !xf.as_coeffs().iter().all(|n| n.is_finite())
        || !valid_rect(xf.transform_rect_bbox(Rect::new(0.0, 0.0, size.0, size.1)))
    {
        return Err(bad(command, "image placement exceeds finite geometry limits"));
    }
    Ok(())
}

/// Warning line when an SVG omitted damaged or over-limit embedded SVG images.
pub(crate) fn omitted_svg_warning(name: &str, usage: &designcraft_images::ImageUsage) -> Option<String> {
    (designcraft_images::omitted_svg_images(usage) > 0).then(|| format!("{name}: {}", designcraft_images::OMITTED_SVG_IMAGES_WARNING))
}

/// Decode and validate the complete batch before replacing the placement cursor.
pub(super) fn place_load(s: &mut Session, p: &Value) -> Result<Value> {
    let append = p.get("append").and_then(Value::as_bool) == Some(true);
    let embed = p.get("embed").and_then(Value::as_bool) == Some(true);
    let document = document_of(s);
    if p.get("files").is_none() {
        let source = read_source(p)?;
        let bytes = &source.bytes;
        let ((pw, ph), natural, svg_warning) = if designcraft_images::is_svg(bytes) {
            let ((nw, nh), usage) = designcraft_images::svg_natural_size_with_usage(bytes)
                .ok_or_else(|| bad("place.load", designcraft_render::unreadable_reason(bytes)))?;
            ((nw.round().max(1.0) as u32, nh.round().max(1.0) as u32), (nw, nh), omitted_svg_warning(&source.name, &usage))
        } else {
            let (pw, ph) = designcraft_render::image_size(bytes).ok_or_else(|| bad("place.load", designcraft_render::unreadable_reason(bytes)))?;
            let natural = eps_size(bytes, "place.load")?.or_else(|| designcraft_render::natural_size(bytes, 0)).unwrap_or((pw as f64, ph as f64));
            ((pw, ph), natural, None)
        };
        let mut asset = Asset {
            name: source.name.clone(),
            mime: designcraft_render::image_mime(bytes).to_string(),
            pixels: Some((pw, ph)),
            ..Default::default()
        };
        let pending = source.give(&mut asset, document.as_deref());
        let mut r = load_cursor(s, asset, natural, append)?;
        if let Some(warning) = svg_warning {
            r["warnings"] = json!([warning]);
        }
        prepare_placed(s, pending);
        return Ok(r);
    }
    let sources = p.get("files").and_then(Value::as_array).ok_or_else(|| bad("place.load", "files must be an array"))?;
    if sources.is_empty() || sources.len() > MAX_LOADED_IMAGES {
        return Err(bad("place.load", format!("select between 1 and {MAX_LOADED_IMAGES} images")));
    }
    check_cursor_room(s, sources.len(), append, "place.load")?;
    let mut images = Vec::with_capacity(sources.len());
    let mut pending = Vec::new();
    let mut warnings = Vec::new();
    for source in sources {
        let mut source = read_source(source)?;
        source.embed |= embed;
        let bytes = &source.bytes;
        let ((pw, ph), size) = if designcraft_images::is_svg(bytes) {
            let ((nw, nh), usage) = designcraft_images::svg_natural_size_with_usage(bytes)
                .ok_or_else(|| bad("place.load", format!("{}: {}", designcraft_render::unreadable_reason(bytes), source.name)))?;
            if let Some(w) = omitted_svg_warning(&source.name, &usage) {
                warnings.push(w);
            }
            ((nw.round().max(1.0) as u32, nh.round().max(1.0) as u32), (nw, nh))
        } else {
            let (pw, ph) = designcraft_render::image_size(bytes)
                .ok_or_else(|| bad("place.load", format!("{}: {}", designcraft_render::unreadable_reason(bytes), source.name)))?;
            let size = eps_size(bytes, "place.load")?.or_else(|| designcraft_render::natural_size(bytes, 0)).unwrap_or((pw as f64, ph as f64));
            ((pw, ph), size)
        };
        validate_placement(size, Rect::new(0.0, 0.0, size.0, size.1), Affine::IDENTITY, "place.load")?;
        let mut asset = Asset {
            name: source.name.clone(),
            mime: designcraft_render::image_mime(bytes).to_string(),
            pixels: Some((pw, ph)),
            ..Default::default()
        };
        pending.extend(source.give(&mut asset, document.as_deref()));
        images.push((asset, size));
    }
    let queue = s.edit(|d, _| {
        let mut queue = std::collections::VecDeque::with_capacity(images.len());
        for (mut asset, size) in images {
            asset.id = AssetId(d.alloc());
            queue.push_back(crate::LoadedGraphic { asset: d.add_asset(asset), size });
        }
        Ok(queue)
    })?;
    prepare_placed(s, pending);
    if append && s.loaded.is_some() {
        s.loaded_queue.extend(queue);
    } else {
        s.loaded_queue = queue;
        s.loaded = s.loaded_queue.pop_front();
    }
    s.set_tool("placeGun");
    let mut r = json!({"remaining": loaded_count(s), "loaded": true});
    if !warnings.is_empty() {
        r["warnings"] = json!(warnings);
    }
    Ok(r)
}

/// Most images the place cursor holds, and so most one `place.load` takes.
const MAX_LOADED_IMAGES: usize = 1000;

/// Whether `incoming` images fit in the place cursor: appended, they go after the ones it holds.
fn check_cursor_room(s: &Session, incoming: usize, append: bool, command: &str) -> Result<()> {
    let held = if append { loaded_count(s) } else { 0 };
    if held.saturating_add(incoming) > MAX_LOADED_IMAGES {
        return Err(bad(command, format!("the place cursor holds at most {MAX_LOADED_IMAGES} images, and it has {held}")));
    }
    Ok(())
}

/// How many images the place cursor holds: the current one and those queued after it.
fn loaded_count(s: &Session) -> usize {
    s.loaded_queue.len().saturating_add(usize::from(s.loaded.is_some()))
}

/// Add a decoded asset with a fresh id, replacing the previous placement queue (or, with
/// `append` and an image already loaded, queued after it).
fn load_cursor(s: &mut Session, mut asset: Asset, size: (f64, f64), append: bool) -> Result<Value> {
    check_cursor_room(s, 1, append, "place.load")?;
    let name = asset.name.clone();
    let (pw, ph) = asset.pixels.unwrap_or_default();
    let aid = s.edit(|d, _| {
        asset.id = AssetId(d.alloc());
        Ok(d.add_asset(asset))
    })?;
    let image = crate::LoadedGraphic { asset: aid, size };
    if append && s.loaded.is_some() {
        s.loaded_queue.push_back(image);
    } else {
        s.loaded_queue.clear();
        s.loaded = Some(image);
    }
    s.set_tool("placeGun");
    Ok(json!({"asset": aid.0, "name": name, "width": pw, "height": ph, "loaded": true}))
}

/// Cancel every pending image if Undo removed an asset used by the cursor.
fn validate_place_cursor(s: &mut Session, command: &str) -> Result<()> {
    // An empty cursor is its own error, and leaves the tool as it is.
    if s.loaded.is_none() {
        return Err(bad(command, "nothing loaded in the place cursor"));
    }
    let valid = s.loaded.iter().chain(s.loaded_queue.iter()).all(|image| s.doc().is_ok_and(|d| d.doc.assets.contains_key(&image.asset)));
    if !valid {
        s.unload_place_cursor();
        return Err(bad(command, "the loaded graphic is no longer in the document"));
    }
    Ok(())
}

/// Place the current image and advance the cursor only after success.
pub(super) fn place_drop(s: &mut Session, p: &Value) -> Result<Value> {
    validate_place_cursor(s, "place.drop")?;
    let crate::LoadedGraphic { asset: aid, size: (nw, nh) } = s.loaded.ok_or_else(|| bad("place.drop", "nothing loaded in the place cursor"))?;
    if let Some(cell) = cell_target(p)? {
        let r = drop_into_cell(s, p, cell, aid, (nw, nh))?;
        advance_place_cursor(s);
        return Ok(r);
    }
    let sr = crate::cmd::spread_param(p, "place.drop")?;
    let lid = s.doc()?.active_layer;
    let frame = crate::cmd::id_param(p, "frame");
    let rect = crate::cmd::rect_param(p, "rect");
    let (x, y) = (crate::cmd::f64_or(p, "x", 0.0), crate::cmd::f64_or(p, "y", 0.0));
    let d = &s.doc()?.doc;
    let (frame_rect, xf, auto_fit) = if let Some(fid) = frame {
        let it = d.item(fid).ok_or(designcraft_doc::DocError::NoItem(fid))?;
        let r = it.inner_bounds();
        let k = (r.width() / nw).max(r.height() / nh);
        let fill = Affine::translate((r.x0 + (r.width() - nw * k) / 2.0, r.y0 + (r.height() - nh * k) / 2.0)) * Affine::scale(k);
        // Over the graphic it replaces (the frame's crop and zoom carry over), else fill the frame
        // proportionally once. Auto-Fit stays off, so resizing the frame crops.
        (r, in_place_of(it, (nw, nh)).unwrap_or(fill), Default::default())
    } else {
        if d.spread(sr).is_none() {
            return Err(bad("place.drop", "no such spread"));
        }
        // Drag: fit proportionally; click: actual size at the point.
        let (r, k) = match rect {
            Some(r) if r.width() > designcraft_tools::PLACE_DRAG_MIN && r.height() > designcraft_tools::PLACE_DRAG_MIN => {
                let k = (r.width() / nw).min(r.height() / nh);
                (Rect::new(r.x0, r.y0, r.x0 + nw * k, r.y0 + nh * k), k)
            }
            _ => (Rect::new(x, y, x + nw, y + nh), 1.0),
        };
        (r, Affine::translate((r.x0, r.y0)) * Affine::scale(k), Default::default())
    };
    validate_placement((nw, nh), frame_rect, xf, "place.drop")?;
    let color = asset_policy_color(d, aid);
    let r = s.edit(|d, sel| {
        let graphic = Content::Graphic(Graphic {
            transparency: Default::default(),
            layer_options: None,
            asset: aid,
            size: (nw, nh),
            xf,
            clip: None,
            auto_fit,
            fit_align: 4,
            crop: [0.0; 4],
            wrap: Default::default(),
            fill: Default::default(),
            color: color.clone(),
        });
        let id = if let Some(fid) = frame {
            let it = d.item_mut(fid).ok_or(designcraft_doc::DocError::NoItem(fid))?;
            it.content = Content::Graphic(Graphic { color, ..replacing_graphic(it, aid, (nw, nh), xf) });
            fid
        } else {
            let id = ItemId(d.alloc());
            let mut it = Item::new(id, lid, Shape::Rectangle, shapes::rectangle(frame_rect));
            it.object_style = d.styles.default_graphic_frame.clone();
            if let Some(os) = d.styles.object_style(&it.object_style) {
                os.apply_to(&mut it);
            }
            it.content = graphic;
            d.insert_item(sr, it, None)?;
            id
        };
        *sel = Selection::items(vec![id]);
        Ok(json!({"id": id.0}))
    })?;
    advance_place_cursor(s);
    Ok(r)
}

/// `{story, table, row, col}` of `place.drop`: all four name a cell, none a page point.
fn cell_target(p: &Value) -> Result<Option<(designcraft_doc::StoryId, designcraft_doc::CellAddr)>> {
    let given = |k: &str| p.get(k).filter(|v| !v.is_null());
    let keys = ["story", "table", "row", "col"];
    if keys.iter().all(|&k| given(k).is_none()) {
        return Ok(None);
    }
    let [story, table, row, col] = keys.map(|k| given(k).and_then(Value::as_u64));
    let (Some(story), Some(table), Some(row), Some(col)) = (story, table, row, col) else {
        return Err(bad("place.drop", "give story, table, row and col together"));
    };
    let index = |v: u64| usize::try_from(v).unwrap_or(usize::MAX);
    Ok(Some((designcraft_doc::StoryId(story), designcraft_doc::CellAddr { table, row: index(row), col: index(col) })))
}

/// Place the loaded image into a table cell: an empty cell or a graphic cell gets it as its
/// graphic, fitted proportionally as `table.placeGraphic` fits; a cell with text gets it as an
/// inline anchored graphic frame at its actual size, at `pos` (default: the end of the text).
fn drop_into_cell(
    s: &mut Session,
    p: &Value,
    (sid, at): (designcraft_doc::StoryId, designcraft_doc::CellAddr),
    aid: AssetId,
    (nw, nh): (f64, f64),
) -> Result<Value> {
    const ID: &str = "place.drop";
    // Refused before any change, as on the page, so the cursor keeps the image.
    validate_placement((nw, nh), Rect::new(0.0, 0.0, nw, nh), Affine::IDENTITY, ID)?;
    let st = s.doc()?;
    let lid = st.active_layer;
    let t = st.doc.story(sid).and_then(|x| x.find_table(at.table)).ok_or_else(|| bad(ID, format!("no table {}", at.table)))?;
    let (nr, nc) = (t.nrows(), t.ncols());
    if at.row >= nr || at.col >= nc {
        return Err(bad(ID, format!("cell range out of bounds ({nr}×{nc} table)")));
    }
    let (r, c) = t.owner(at.row, at.col);
    let cell = t.cell(r, c).ok_or_else(|| bad(ID, format!("no cell {r},{c}")))?;
    let addr = designcraft_doc::CellAddr { row: r, col: c, ..at };
    // A graphic cell takes the new image in place of its own; text keeps its place and gets an
    // inline object, so nothing typed is hidden.
    let graphic_cell = cell.graphic.is_some() || cell.text.is_empty();
    let fit =
        if graphic_cell { Some(crate::cmd::table::fit_in_cell(t, (r, c), (nw, nh), designcraft_doc::Fitting::FitProportionally, ID)?) } else { None };
    if let Some(xf) = fit {
        validate_placement((nw, nh), Rect::new(0.0, 0.0, nw, nh), xf, ID)?;
    }
    let pos = p.get("pos").and_then(Value::as_u64).map_or(usize::MAX, |v| usize::try_from(v).unwrap_or(usize::MAX));
    let mut pos = pos.min(cell.text.len());
    while !cell.text.text.is_char_boundary(pos) {
        pos -= 1;
    }
    if cell_frame_locked(s, sid, addr)? {
        return Err(bad(ID, "the frame is locked"));
    }
    let size = (nw, nh);
    s.edit(|d, sel| {
        if let Some(xf) = fit {
            let color = asset_policy_color(d, aid);
            let t = d.story_mut(sid).and_then(|x| x.find_table_mut(addr.table)).ok_or_else(|| bad(ID, "no table"))?;
            let cell = t.cell_mut(r, c).ok_or_else(|| bad(ID, format!("no cell {r},{c}")))?;
            cell.graphic = Some(Graphic { color, ..crate::cmd::table::cell_graphic(aid, size, xf, designcraft_doc::Fitting::FitProportionally) });
            *sel = Selection {
                cells: Some(designcraft_doc::TableSel { story: sid, table: addr.table, range: designcraft_doc::CellRange::cell(r, c) }),
                ..Default::default()
            };
            return Ok(json!({"asset": aid.0, "story": sid.0, "table": addr.table, "row": r, "col": c}));
        }
        let id = ItemId(d.alloc());
        let mut it = Item::new(id, lid, Shape::Rectangle, shapes::rectangle(Rect::new(0.0, 0.0, nw, nh)));
        it.object_style = d.styles.default_graphic_frame.clone();
        if let Some(os) = d.styles.object_style(&it.object_style) {
            os.apply_to(&mut it);
        }
        it.content = Content::Graphic(Graphic {
            layer_options: None,
            asset: aid,
            size,
            xf: Affine::IDENTITY,
            clip: None,
            auto_fit: Default::default(),
            fit_align: 4,
            crop: [0.0; 4],
            wrap: Default::default(),
            fill: Default::default(),
            transparency: Default::default(),
            color: asset_policy_color(d, aid),
        });
        let end = crate::cmd::anchored::anchor_items(d, sid, Some(addr), pos, vec![it], &Default::default())?;
        *sel = Selection::text(designcraft_doc::TextSel { story: sid, anchor: end, focus: end, frame: None, cell: Some(addr) });
        Ok(json!({"id": id.0, "story": sid.0, "table": addr.table, "row": r, "col": c, "pos": end}))
    })
}

/// Whether cell `at` of story `sid` shows in a frame that is hidden or locked, or on a hidden or
/// locked layer, itself or a group around it, or inside an anchored object that is. A cell
/// composition hasn't placed counts with every frame of the story.
fn cell_frame_locked(s: &Session, sid: designcraft_doc::StoryId, at: designcraft_doc::CellAddr) -> Result<bool> {
    let d = &s.doc()?.doc;
    let cs = s.cache.get(d, sid, None);
    let frames: Vec<ItemId> = match designcraft_compose::find_cell_placed(&cs, at.table, at.row, at.col) {
        Some(f) => cs.frames.get(f.frame).map(|ft| ft.frame).into_iter().collect(),
        None => d.story(sid).map(|st| st.frames.clone()).unwrap_or_default(),
    };
    Ok(crate::cmd::anchored::frames_locked(d, &s.cache, &frames))
}

/// Advance in file order, returning to selection when the queue is exhausted.
fn advance_place_cursor(s: &mut Session) {
    s.loaded = s.loaded_queue.pop_front();
    if s.loaded.is_none() {
        s.set_tool("selection");
    }
}

/// Drop the current loaded image without placing it and move to the next; the last one ends placing.
pub(super) fn place_skip(s: &mut Session, _p: &Value) -> Result<Value> {
    validate_place_cursor(s, "place.skip")?;
    advance_place_cursor(s);
    Ok(json!({"remaining": loaded_count(s)}))
}

/// Rotate the loaded images: `dir` 1 makes the next one current (the current one goes to the back),
/// -1 the previous one (the last goes to the front).
pub(super) fn place_cycle(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "place.cycle";
    let dir = p.get("dir").and_then(Value::as_i64).filter(|d| matches!(d, 1 | -1)).ok_or_else(|| bad(ID, "dir must be 1 or -1"))?;
    validate_place_cursor(s, ID)?;
    if let Some(current) = s.loaded {
        if dir == 1 {
            s.loaded_queue.push_back(current);
            s.loaded = s.loaded_queue.pop_front();
        } else if let Some(last) = s.loaded_queue.pop_back() {
            s.loaded_queue.push_front(current);
            s.loaded = Some(last);
        }
    }
    Ok(json!({"remaining": loaded_count(s)}))
}

/// Validate bounded grid dimensions and finite nonnegative column and row gutters.
fn grid_dimensions(p: &Value, command: &str, default_columns: usize, default_rows: usize) -> Result<(usize, usize, f64, f64)> {
    let dimension = |key, default| -> Result<usize> {
        match p.get(key) {
            None => Ok(default),
            Some(v) => v
                .as_u64()
                .filter(|n| (1..=100).contains(n))
                .and_then(|n| usize::try_from(n).ok())
                .ok_or_else(|| bad(command, "rows and columns must be integers between 1 and 100")),
        }
    };
    let gutter_param = |key: &str, default: f64| -> Result<f64> {
        let value = match p.get(key) {
            None | Some(Value::Null) => default,
            Some(v) => v.as_f64().ok_or_else(|| bad(command, format!("{key} must be finite and nonnegative")))?,
        };
        if !value.is_finite() || value < 0.0 {
            return Err(bad(command, format!("{key} must be finite and nonnegative")));
        }
        Ok(value)
    };
    let gutter = gutter_param("gutter", 6.0)?;
    let column_gutter = gutter_param("columnGutter", gutter)?;
    let row_gutter = gutter_param("rowGutter", gutter)?;
    Ok((dimension("columns", default_columns)?, dimension("rows", default_rows)?, column_gutter, row_gutter))
}

/// Calculate row-major cells, rejecting gutters that leave no usable space.
fn grid_cells(rect: Rect, columns: usize, rows: usize, column_gutter: f64, row_gutter: f64, command: &str) -> Result<Vec<Rect>> {
    let (columns, rows) = (columns.max(1), rows.max(1));
    let w = (rect.width() - column_gutter * columns.saturating_sub(1) as f64) / columns as f64;
    let h = (rect.height() - row_gutter * rows.saturating_sub(1) as f64) / rows as f64;
    if ![rect.x0, rect.y0, rect.x1, rect.y1, w, h].iter().all(|v| v.is_finite()) || w <= 0.0 || h <= 0.0 {
        return Err(bad(command, "the grid area is too small for its rows, columns and gutter"));
    }
    Ok((0..rows)
        .flat_map(|row| {
            (0..columns).map(move |column| {
                let x = rect.x0 + column as f64 * (w + column_gutter);
                let y = rect.y0 + row as f64 * (h + row_gutter);
                Rect::new(x, y, x + w, y + h)
            })
        })
        .collect())
}

/// Insert a proportionally fitted image into one grid cell.
fn insert_grid_image(
    d: &mut designcraft_doc::Document,
    spread: designcraft_doc::SpreadRef,
    layer: designcraft_doc::LayerId,
    image: crate::LoadedGraphic,
    rect: Rect,
    command: &str,
) -> Result<ItemId> {
    let crate::LoadedGraphic { asset, size: (nw, nh) } = image;
    if !d.assets.contains_key(&asset) {
        return Err(bad(command, "a loaded image is no longer in the document"));
    }
    let k = (rect.width() / nw).min(rect.height() / nh);
    let xf = Affine::translate((rect.x0 + (rect.width() - nw * k) / 2.0, rect.y0 + (rect.height() - nh * k) / 2.0)) * Affine::scale(k);
    validate_placement((nw, nh), rect, xf, command)?;
    let id = ItemId(d.alloc());
    let mut item = Item::new(id, layer, Shape::Rectangle, shapes::rectangle(rect));
    item.object_style = d.styles.default_graphic_frame.clone();
    if let Some(os) = d.styles.object_style(&item.object_style) {
        os.apply_to(&mut item);
    }
    item.content = Content::Graphic(Graphic {
        transparency: Default::default(),
        layer_options: None,
        asset,
        size: (nw, nh),
        xf,
        auto_fit: designcraft_doc::Fitting::FitProportionally,
        fit_align: 4,
        crop: [0.0; 4],
        clip: None,
        wrap: Default::default(),
        fill: Default::default(),
        color: asset_policy_color(d, asset),
    });
    d.insert_item(spread, item, None)?;
    Ok(id)
}

/// Place a row-major grid as one undoable edit.
pub(super) fn place_grid(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "place.grid";
    validate_place_cursor(s, ID)?;
    let (columns, rows, column_gutter, row_gutter) = grid_dimensions(p, ID, 1, 1)?;
    let rect = crate::cmd::rect_param(p, "rect").ok_or_else(|| bad(ID, "missing rect"))?;
    let cells = grid_cells(rect, columns, rows, column_gutter, row_gutter, ID)?;
    let images: Vec<_> = s.loaded.iter().chain(s.loaded_queue.iter()).copied().take(cells.len()).collect();
    if images.is_empty() {
        return Err(bad(ID, "nothing loaded in the place cursor"));
    }
    let layer = s.doc()?.active_layer;
    let spread = crate::cmd::spread_param(p, ID)?;
    let ids = s.edit(|d, sel| {
        let mut ids = Vec::with_capacity(images.len());
        for (image, rect) in images.iter().zip(cells) {
            ids.push(insert_grid_image(d, spread, layer, *image, rect, ID)?);
        }
        *sel = Selection::items(ids.clone());
        Ok(ids)
    })?;
    for _ in &ids {
        advance_place_cursor(s);
    }
    Ok(json!({"ids": ids.iter().map(|id| id.0).collect::<Vec<_>>(), "remaining": loaded_count(s)}))
}

/// Place all queued images on new pages as one undoable edit.
pub(super) fn place_contact_sheet(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "place.contactSheet";
    validate_place_cursor(s, ID)?;
    let (columns, rows, column_gutter, row_gutter) = grid_dimensions(p, ID, 3, 4)?;
    let margin = crate::cmd::f64_or(p, "margin", 36.0);
    if !margin.is_finite() || margin < 0.0 {
        return Err(bad(ID, "invalid margin"));
    }
    let images: Vec<_> = s.loaded.iter().chain(s.loaded_queue.iter()).copied().collect();
    if images.is_empty() {
        return Err(bad(ID, "load images first using File > Place"));
    }
    let layer = s.doc()?.active_layer;
    let per_page = columns.saturating_mul(rows).max(1);
    let count = images.len().div_ceil(per_page);
    let ids = s.edit(|d, sel| {
        let after = d.page_count().saturating_sub(1);
        let new = d.insert_pages(Some(after), count, None)?;
        let pages = d.page_positions(&new);
        let mut ids = Vec::with_capacity(images.len());
        for (chunk, index) in images.chunks(per_page).zip(pages) {
            let (si, pi) = d.page_loc(index).ok_or_else(|| bad(ID, "missing page"))?;
            let b = d.spreads.get(si).and_then(|sp| sp.pages.get(pi)).ok_or_else(|| bad(ID, "missing page"))?.bounds();
            let cells =
                grid_cells(Rect::new(b.x0 + margin, b.y0 + margin, b.x1 - margin, b.y1 - margin), columns, rows, column_gutter, row_gutter, ID)?;
            for (image, rect) in chunk.iter().zip(cells) {
                ids.push(insert_grid_image(d, designcraft_doc::SpreadRef::Doc(si), layer, *image, rect, ID)?);
            }
        }
        *sel = Selection::items(ids.clone());
        Ok(ids)
    })?;
    for _ in &ids {
        advance_place_cursor(s);
    }
    Ok(json!({"pages": count, "images": ids.len()}))
}

/// File › Place of an IDML or DesignCraft document: the objects of one page (`layoutPage`,
/// 1-based) grouped, top-left at x/y (default: the source position on the first page).
fn place_layout_page(s: &mut Session, p: &Value, bytes: &[u8], format: Option<craft_file_formats::Format>) -> Result<Value> {
    const ID: &str = "file.place";
    // The page's graphics link to the files the package names unless `embed`.
    let embed = p.get("embed").and_then(Value::as_bool) == Some(true);
    let (src, story_warnings) = if format == Some(craft_file_formats::Format::Idml) && embed {
        crate::cmd::interchange::import_idml_confined_report(bytes, str_param(p, "path").map(std::path::Path::new), 0)
            .map_err(|e| bad(ID, e.to_string()))?
    } else if format == Some(craft_file_formats::Format::Idml) {
        let (mut src, story_warnings) = crate::cmd::interchange::import_idml_linking(bytes, str_param(p, "path").map(std::path::Path::new))
            .map_err(|e| bad(ID, e.to_string()))?;
        let dst_doc = document_of(s);
        for asset in src.assets.values_mut() {
            if asset.storage == designcraft_doc::Storage::Linked {
                let a = std::sync::Arc::make_mut(asset);
                a.link_relative = a
                    .link
                    .as_deref()
                    .and_then(|link| dst_doc.as_deref().and_then(|d| crate::cmd::native_links::relative_to(d, std::path::Path::new(link))));
                if let Some(source) = designcraft_doc::LinkedSource::of(a, dst_doc.as_deref()) {
                    a.data = designcraft_doc::AssetData::linked_under(a.data.key(), source);
                }
            }
        }
        (src, story_warnings)
    } else {
        (from_bytes(bytes)?, Default::default())
    };
    let n = src.page_count();
    let page = p.get("layoutPage").and_then(Value::as_u64).unwrap_or(1) as usize;
    if page == 0 || page > n {
        return Err(bad(ID, format!("the document has {n} page(s)")));
    }
    let (si, pi) = src.page_loc(page - 1).ok_or_else(|| bad(ID, "no such page"))?;
    let sp = &src.spreads[si];
    let pr = sp.pages[pi].bounds();
    let ids: Vec<ItemId> = sp.items.iter().filter(|it| !it.hidden && sp.page_at_x(it.bounds().center().x) == Some(pi)).map(|it| it.id).collect();
    if ids.is_empty() {
        return Err(bad(ID, format!("page {page} has no objects")));
    }
    let to = crate::cmd::spread_param(p, ID)?;
    let off = match (p.get("x").and_then(Value::as_f64), p.get("y").and_then(Value::as_f64)) {
        (Some(x), Some(y)) => designcraft_geom::Vec2::new(x - pr.x0, y - pr.y0),
        _ => designcraft_geom::Vec2::new(-pr.x0, -pr.y0),
    };
    // Button actions of the placed objects keep only targets placed with them.
    let source = crate::cmd::object::CopySource::other(&src, str_param(p, "path"), s.doc()?.path.as_deref());
    let mut op = crate::cmd::object::CopiedFieldNames::from_source(source);
    let (placed, warnings) = s.edit(|d, sel| {
        let entries: Vec<_> = ids.iter().map(|&id| (id, to, off)).collect();
        let had = super::snippets::Held::of(d);
        let copied = crate::cmd::object::duplicate_from_other_across(d, &src, &entries, &mut op, crate::cmd::object::CopyFrom::OtherDocument)?;
        let (new, story_map) = (copied.items, copied.stories);
        super::snippets::add_missing_styles_and_swatches(d, &src, had, copied.swatches);
        if format == Some(craft_file_formats::Format::DesignCraft) {
            // Reconnect stories imported together without changing their copied revisions.
            for new_story in story_map.values() {
                if let Some(story) = d.story_mut(*new_story)
                    && let Some((parent, copied_rev)) = story.link
                    && let Some(new_parent) = story_map.get(&parent)
                {
                    story.link = Some((*new_parent, copied_rev));
                }
            }
        }
        *sel = Selection::items(new.clone());
        // What the import said about the stories placed (tables set as text on a path), not the rest.
        let mut placed_stories: Vec<_> = story_map.keys().copied().collect();
        placed_stories.sort_by_key(|sid| sid.0);
        let warnings: Vec<String> = placed_stories.iter().filter_map(|sid| story_warnings.get(sid)).flatten().cloned().collect();
        Ok((new, warnings))
    })?;
    let mut out = if placed.len() > 1 {
        let g = s.execute("object.group", &json!({"ids": placed.iter().map(|i| i.0).collect::<Vec<_>>()}))?;
        crate::cmd::object::with_dropped_actions(json!({"id": g["id"], "items": placed.len()}), &op)
    } else {
        crate::cmd::object::with_dropped_actions(json!({"id": placed[0].0, "items": 1}), &op)
    };
    if !warnings.is_empty() {
        out["warnings"] = json!(warnings);
    }
    Ok(out)
}

#[cfg(all(test, not(target_arch = "wasm32")))]
pub(super) mod image_place_tests {
    use designcraft_doc::{AssetId, Content, ItemId};
    use designcraft_geom::Rect;
    use serde_json::{Value, json};

    use crate::Session;

    pub(in crate::cmd::file) fn image_file() -> std::io::Result<tempfile::NamedTempFile> {
        image_file_with_color(30)
    }

    fn image_file_with_color(red: u8) -> std::io::Result<tempfile::NamedTempFile> {
        let file = tempfile::Builder::new().suffix(".png").tempfile()?;
        let png = designcraft_render::Rendered { width: 40, height: 20, pixels: [red, 90, 180, 255].repeat(800) }.to_png();
        std::fs::write(file.path(), png)?;
        Ok(file)
    }

    /// With nothing in the place cursor, placing says so and leaves the tool as it is (the
    /// cursor's graphic gone from the document is another error).
    #[test]
    fn an_empty_place_cursor_says_so_and_keeps_the_tool() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.set_tool("rectangleFrame");
        for (cmd, p) in
            [("place.drop", json!({"x": 10, "y": 10})), ("place.grid", json!({"rect": [0, 0, 100, 100]})), ("place.contactSheet", json!({}))]
        {
            let e = s.execute(cmd, &p).unwrap_err().to_string();
            assert!(e.contains("nothing loaded"), "{cmd}: {e}");
            assert_eq!(s.tool_id(), "rectangleFrame", "{cmd}");
        }
    }

    fn test_png(shade: u8) -> String {
        let png = designcraft_render::Rendered { width: 4, height: 4, pixels: vec![shade; 4 * 4 * 4] }.to_png();
        crate::cmd::base64_encode(&png)
    }

    fn loaded_names(s: &Session) -> Vec<String> {
        let Ok(st) = s.doc() else { return Vec::new() };
        let d = &st.doc;
        s.loaded.iter().chain(s.loaded_queue.iter()).map(|g| d.assets[&g.asset].name.clone()).collect()
    }

    #[test]
    fn skip_drops_the_current_image_and_the_last_one_ends_placing() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let files: Vec<_> = (0..3).map(|i| json!({"base64": test_png(i as u8), "name": format!("{i}.png")})).collect();
        s.execute("place.load", &json!({"files": files})).unwrap();
        assert_eq!(s.execute("place.skip", &json!({})).unwrap()["remaining"], 2);
        assert_eq!(loaded_names(&s), ["1.png", "2.png"]);
        s.execute("place.skip", &json!({})).unwrap();
        assert_eq!(s.tool_id(), "placeGun");
        s.execute("place.skip", &json!({})).unwrap();
        assert!(s.loaded.is_none());
        assert_eq!(s.tool_id(), "selection");
        assert!(s.execute("place.skip", &json!({})).is_err());
    }

    #[test]
    fn cycle_rotates_the_loaded_images_both_ways() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let files: Vec<_> = (0..3).map(|i| json!({"base64": test_png(i as u8), "name": format!("{i}.png")})).collect();
        s.execute("place.load", &json!({"files": files})).unwrap();
        s.execute("place.cycle", &json!({"dir": 1})).unwrap();
        assert_eq!(loaded_names(&s), ["1.png", "2.png", "0.png"]);
        s.execute("place.cycle", &json!({"dir": -1})).unwrap();
        s.execute("place.cycle", &json!({"dir": -1})).unwrap();
        assert_eq!(loaded_names(&s), ["2.png", "0.png", "1.png"]);
        assert!(s.execute("place.cycle", &json!({"dir": 2})).is_err());
        assert!(s.execute("place.cycle", &json!({})).is_err());
    }

    #[test]
    fn consecutive_path_placements_create_distinct_graphics() {
        let images = [image_file_with_color(30).unwrap(), image_file_with_color(31).unwrap(), image_file_with_color(32).unwrap()];
        let mut session = Session::new();
        session.execute("file.new", &json!({"pages": 3, "facingPages": false})).unwrap();
        let mut placements = Vec::new();
        let mut originals = Vec::new();

        for ((spread, x, y), image) in [(0, 0.0, 0.0), (1, 70.0, 90.0), (2, 150.0, 210.0)].into_iter().zip(&images) {
            let placed = session.execute("file.place", &json!({"path": image.path(), "spread": spread, "x": x, "y": y})).unwrap();
            let id = ItemId(placed["id"].as_u64().unwrap());
            assert!(
                placements.iter().all(|previous: &Value| previous["id"] != placed["id"]),
                "each explicit placement needs a distinct frame: {placed}"
            );
            let document = &session.doc().unwrap().doc;
            let item = document.item(id).unwrap();
            assert_eq!(item.bounds(), Rect::new(x, y, x + 40.0, y + 20.0));
            assert!(document.spreads[spread].items.iter().any(|item| item.id == id));
            originals.push(serde_json::to_value(item).unwrap());
            placements.push(placed);
        }

        let document = &session.doc().unwrap().doc;
        assert_eq!(document.spreads.iter().flat_map(|spread| &spread.items).filter(|item| matches!(item.content, Content::Graphic(_))).count(), 3);
        assert_eq!(document.assets.len(), 3);
        for (placed, original) in placements.iter().zip(originals) {
            assert_eq!(serde_json::to_value(document.item(ItemId(placed["id"].as_u64().unwrap())).unwrap()).unwrap(), original);
        }
        let links = session.execute("links.list", &json!({})).unwrap();
        assert_eq!(links.as_array().unwrap().len(), 3);
        for (placed, image) in placements.into_iter().zip(&images) {
            let row = links.as_array().unwrap().iter().find(|row| row["asset"] == placed["asset"]).unwrap();
            assert_eq!(row["path"], json!(image.path()));
            assert_eq!(row["uses"].as_array().unwrap().len(), 1);
            assert_eq!(row["uses"][0]["id"], placed["id"]);
        }
    }

    #[test]
    fn a_locked_frame_named_outright_is_not_replaced() {
        let image = image_file_with_color(30).unwrap();
        let mut session = Session::new();
        session.execute("file.new", &json!({})).unwrap();
        let frame = session.execute("frame.create", &json!({"rect": [36, 36, 136, 136]})).unwrap()["id"].as_u64().unwrap();
        session.execute("object.lock", &json!({"ids": [frame]})).unwrap();
        assert!(session.execute("file.place", &json!({"path": image.path(), "frame": frame})).is_err());
        let document = &session.doc().unwrap().doc;
        assert!(matches!(document.item(ItemId(frame)).unwrap().content, Content::Unassigned), "the locked frame stays empty");
        session.execute("object.unlockAll", &json!({})).unwrap();
        session.execute("file.place", &json!({"path": image.path(), "frame": frame})).unwrap();
        assert!(matches!(session.doc().unwrap().doc.item(ItemId(frame)).unwrap().content, Content::Graphic(_)));
    }

    #[test]
    fn place_load_remembers_the_fingerprint_captured_for_its_link() {
        let image = image_file().unwrap();
        let mut session = Session::new();
        session.execute("file.new", &json!({})).unwrap();
        let load = |session: &mut Session| {
            let loaded = session.execute("place.load", &json!({"path": image.path()})).unwrap();
            session.doc().unwrap().doc.assets[&AssetId(loaded["asset"].as_u64().unwrap())].clone()
        };

        // Written just now: another write in the same second would keep its time, so the time
        // can't vouch for the bytes later: only the size is kept, with a time no file has.
        let asset = load(&mut session);
        assert_eq!(asset.link_fingerprint.map(|f| f.mtime), Some(crate::cmd::links::UNVERIFIED_MTIME));
        assert_eq!(asset.link.as_deref(), image.path().to_str());

        // A file that has been as it is for a while is remembered by its size and time.
        image.as_file().set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(60)).unwrap();
        let expected = crate::cmd::datamerge::fingerprint_from(&std::fs::metadata(image.path()).unwrap());
        session.execute("file.new", &json!({})).unwrap();
        assert_eq!(load(&mut session).link_fingerprint, Some(expected));
    }

    #[test]
    fn individual_placement_parameters_bypass_selected_frames() {
        let image = image_file().unwrap();
        for graphic in [false, true] {
            for (key, value, expected) in [
                ("x", 0, Rect::new(0.0, 36.0, 40.0, 56.0)),
                ("y", 0, Rect::new(36.0, 0.0, 76.0, 20.0)),
                ("spread", 0, Rect::new(36.0, 36.0, 76.0, 56.0)),
                ("width", 0, Rect::ZERO),
                ("width", 80, Rect::new(36.0, 36.0, 116.0, 76.0)),
            ] {
                let mut session = Session::new();
                session.execute("file.new", &json!({})).unwrap();
                let selected = session.execute("frame.create", &json!({"rect": [100, 120, 200, 220]})).unwrap();
                if graphic {
                    session.execute("file.place", &json!({"path": image.path()})).unwrap();
                }
                let id = ItemId(selected["id"].as_u64().unwrap());
                let original = serde_json::to_value(session.doc().unwrap().doc.item(id).unwrap()).unwrap();
                let mut params = json!({"path": image.path()});
                params[key] = json!(value);

                let result = session.execute("file.place", &params);
                if key == "width" && value == 0 {
                    assert!(result.is_err(), "zero width must be rejected, graphic={graphic}");
                    continue;
                }
                let placed = result.unwrap();

                assert_ne!(placed["id"], selected["id"], "{key}={value}, graphic={graphic}");
                let document = &session.doc().unwrap().doc;
                assert_eq!(serde_json::to_value(document.item(id).unwrap()).unwrap(), original);
                let item = document.item(ItemId(placed["id"].as_u64().unwrap())).unwrap();
                assert_eq!(item.bounds(), expected);
                let Content::Graphic(content) = &item.content else { panic!("placed frame must be graphic") };
                let [scale_x, _, _, scale_y, _, _] = content.xf.as_coeffs();
                assert!(scale_x > 0.0 && scale_y > 0.0);
            }
        }
    }

    fn assert_implicit_placement_preserves_geometry(command: &str, params: Value) -> std::result::Result<(), Box<dyn std::error::Error>> {
        let image = image_file()?;
        let mut session = Session::new();
        session.execute("file.new", &json!({}))?;
        let selected = session.execute(command, &params)?;
        session.execute("object.stroke", &json!({"weight": 6}))?;
        let id = ItemId(selected["id"].as_u64().ok_or("missing selected item id")?);
        let original = serde_json::to_value(session.doc()?.doc.item(id).ok_or(designcraft_doc::DocError::NoItem(id))?)?;

        let placed = session.execute("file.place", &json!({"path": image.path()}))?;

        assert_ne!(placed["id"], selected["id"], "{command}");
        let document = &session.doc()?.doc;
        assert_eq!(serde_json::to_value(document.item(id).ok_or(designcraft_doc::DocError::NoItem(id))?)?, original, "{command}");
        let placed_id = ItemId(placed["id"].as_u64().ok_or("missing placed item id")?);
        let item = document.item(placed_id).ok_or(designcraft_doc::DocError::NoItem(placed_id))?;
        assert_eq!(item.bounds(), Rect::new(36.0, 36.0, 76.0, 56.0));
        assert!(matches!(item.content, Content::Graphic(_)));
        assert_eq!(document.spreads[0].items.len(), 2);
        Ok(())
    }

    #[test]
    fn implicit_placement_preserves_selected_line() {
        assert_implicit_placement_preserves_geometry("line.create", json!({"a": [18, 600], "b": [594, 600]})).unwrap();
    }

    #[test]
    fn implicit_placement_preserves_selected_straight_open_path() {
        assert_implicit_placement_preserves_geometry(
            "path.create",
            json!({"anchors": [{"p": [20, 30]}, {"p": [80, 90]}, {"p": [140, 150]}], "closed": false}),
        )
        .unwrap();
    }

    /// Paths with an area take the image: a closed empty frame, and an open V as before.
    #[test]
    fn implicit_placement_fills_selected_frames_and_open_paths_with_an_area() {
        let image = image_file().unwrap();
        for (command, params) in [
            ("frame.create", json!({"rect": [100, 120, 200, 220]})),
            ("path.create", json!({"anchors": [{"p": [20, 30]}, {"p": [80, 90]}, {"p": [140, 30]}], "closed": false})),
        ] {
            let mut session = Session::new();
            session.execute("file.new", &json!({})).unwrap();
            let selected = session.execute(command, &params).unwrap();

            let placed = session.execute("file.place", &json!({"path": image.path()})).unwrap();

            assert_eq!(placed["id"], selected["id"], "{command}");
            let document = &session.doc().unwrap().doc;
            assert!(matches!(document.item(ItemId(selected["id"].as_u64().unwrap())).unwrap().content, Content::Graphic(_)), "{command}");
            assert_eq!(document.spreads[0].items.len(), 1, "{command}");
        }
    }

    /// A `width` x `height` PNG with a pHYs chunk of `ppm` pixels per meter on both axes, or none.
    fn png_with_density(width: u32, height: u32, ppm: Option<u32>) -> std::io::Result<tempfile::NamedTempFile> {
        fn crc32(data: &[u8]) -> u32 {
            let mut crc = 0xFFFF_FFFFu32;
            for &b in data {
                crc ^= b as u32;
                for _ in 0..8 {
                    crc = if crc & 1 == 1 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
                }
            }
            !crc
        }
        let pixels = [30, 90, 180, 255].repeat((width * height) as usize);
        let png = designcraft_render::Rendered { width, height, pixels }.to_png();
        assert_eq!(&png[12..16], b"IHDR");
        let mut bytes = png[..33].to_vec();
        if let Some(ppm) = ppm {
            let mut phys = Vec::new();
            phys.extend_from_slice(&ppm.to_be_bytes());
            phys.extend_from_slice(&ppm.to_be_bytes());
            phys.push(1);
            bytes.extend_from_slice(&(phys.len() as u32).to_be_bytes());
            bytes.extend_from_slice(b"pHYs");
            bytes.extend_from_slice(&phys);
            let mut c = b"pHYs".to_vec();
            c.extend_from_slice(&phys);
            bytes.extend_from_slice(&crc32(&c).to_be_bytes());
        }
        bytes.extend_from_slice(&png[33..]);
        let file = tempfile::Builder::new().suffix(".png").tempfile()?;
        std::fs::write(file.path(), bytes)?;
        Ok(file)
    }

    #[test]
    fn placed_photo_honors_its_embedded_resolution() {
        // #1991: a placed graphic's embedded density sets its size (600 dpi: 40 px place
        // 4.8 pt wide), instead of a pixel always becoming a point.
        let file = png_with_density(40, 20, Some(23622)).unwrap();
        let mut session = Session::new();
        session.execute("file.new", &json!({})).unwrap();
        let placed = session.execute("file.place", &json!({"path": file.path(), "x": 10.0, "y": 20.0})).unwrap();
        let document = &session.doc().unwrap().doc;
        let item = document.item(ItemId(placed["id"].as_u64().unwrap())).unwrap();
        let b = item.bounds();
        assert!((b.x0 - 10.0).abs() < 1e-9 && (b.y0 - 20.0).abs() < 1e-9, "{b:?}");
        assert!((b.width() - 4.8).abs() < 0.01 && (b.height() - 2.4).abs() < 0.01, "{b:?}");
    }

    /// File › Place, then a click: an 11 x 17 in image (330 x 510 px at 30 ppi) comes in at
    /// 792 x 1224 pt, keeps that size through a save and reopen, and an image with no stored
    /// resolution comes in at 72 ppi (330 x 510 pt).
    #[test]
    fn a_clicked_image_keeps_its_print_size_through_save_and_reopen() {
        // 1181 pixels per meter is 29.9974 ppi.
        let (w, h) = (330.0 * 72.0 / (1181.0 * 0.0254), 510.0 * 72.0 / (1181.0 * 0.0254));
        for (ppm, (ew, eh)) in [(Some(1181), (w, h)), (None, (330.0, 510.0))] {
            let image = png_with_density(330, 510, ppm).unwrap();
            let mut session = Session::new();
            session.execute("file.new", &json!({})).unwrap();
            session.execute("file.place", &json!({"path": image.path(), "loadCursor": true})).unwrap();
            session.execute("place.drop", &json!({"x": 0, "y": 0})).unwrap();
            // The bounds and natural size of the document's one placed graphic.
            let shown = |session: &Session| {
                let doc = &session.doc().unwrap().doc;
                let graphics: Vec<_> = doc
                    .all_items()
                    .into_iter()
                    .filter_map(|id| doc.item(id))
                    .filter_map(|item| match &item.content {
                        Content::Graphic(g) => Some((item.bounds(), g.size)),
                        _ => None,
                    })
                    .collect();
                assert_eq!(graphics.len(), 1, "{graphics:?}");
                graphics[0]
            };
            let (b, size) = shown(&session);
            assert!((b.width() - ew).abs() < 1e-6 && (b.height() - eh).abs() < 1e-6, "{ppm:?}: {b:?}");
            assert!((size.0 - ew).abs() < 1e-6 && (size.1 - eh).abs() < 1e-6, "{ppm:?}: {size:?}");

            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("placed.designcraft");
            session.execute("file.save", &json!({"path": path.to_string_lossy()})).unwrap();
            let mut reopened = Session::new();
            reopened.execute("file.open", &json!({"path": path.to_string_lossy()})).unwrap();
            assert_eq!(shown(&reopened), (b, size), "{ppm:?}");
        }
    }

    #[test]
    fn explicit_frame_wins_over_placement_and_selection() {
        let image = image_file().unwrap();
        let mut session = Session::new();
        session.execute("file.new", &json!({})).unwrap();
        let target = session.execute("frame.create", &json!({"rect": [100, 120, 200, 220]})).unwrap();
        let selected = session.execute("frame.create", &json!({"rect": [300, 320, 400, 420]})).unwrap();

        let placed =
            session.execute("file.place", &json!({"path": image.path(), "frame": target["id"], "x": 0, "y": 0, "spread": 99, "width": 80})).unwrap();

        assert_eq!(placed["id"], target["id"]);
        let document = &session.doc().unwrap().doc;
        let item = document.item(ItemId(target["id"].as_u64().unwrap())).unwrap();
        assert_eq!(item.bounds(), Rect::new(100.0, 120.0, 200.0, 220.0));
        assert!(matches!(item.content, Content::Graphic(_)));
        assert!(matches!(document.item(ItemId(selected["id"].as_u64().unwrap())).unwrap().content, Content::Unassigned));
        assert_eq!(document.spreads[0].items.len(), 2);
    }

    fn assert_width_rejected(width: Value) -> std::result::Result<(), Box<dyn std::error::Error>> {
        let image = image_file()?;
        for graphic in [false, true] {
            for explicit_frame in [false, true] {
                let mut session = Session::new();
                session.execute("file.new", &json!({}))?;
                let target = session.execute("frame.create", &json!({"rect": [100, 120, 200, 220]}))?;
                if graphic {
                    session.execute("file.place", &json!({"path": image.path()}))?;
                }
                let mut params = json!({"path": image.path(), "width": width});
                if explicit_frame {
                    params["frame"] = target["id"].clone();
                    session.execute("frame.create", &json!({"rect": [300, 320, 400, 420]}))?;
                }
                let before = session.doc()?;
                let document = before.doc.clone();
                let selection = before.selection.clone();
                let revision = before.revision;
                let assets = document.assets.len();

                let result = session.execute("file.place", &params);

                assert!(
                    matches!(&result, Err(crate::EngineError::BadParams { .. })),
                    "width={width}, graphic={graphic}, explicit_frame={explicit_frame}: expected BadParams, got {result:?}"
                );
                let error = result.err().ok_or_else(|| crate::EngineError::Other("expected placement error".into()))?;
                let crate::EngineError::BadParams { cmd, msg } = error else { return Err(error.into()) };
                assert_eq!(cmd, "file.place");
                assert!(msg.contains("width") && msg.contains("finite") && msg.contains("greater than zero"), "{msg}");
                let after = session.doc()?;
                assert!(std::sync::Arc::ptr_eq(&document, &after.doc));
                assert_eq!(after.selection, selection);
                assert_eq!(after.revision, revision);
                assert_eq!(after.doc.assets.len(), assets);
            }
        }
        Ok(())
    }

    #[test]
    fn width_rejected_when_zero() {
        assert_width_rejected(json!(0)).unwrap();
    }

    #[test]
    fn width_rejected_when_negative() {
        assert_width_rejected(json!(-80)).unwrap();
    }

    #[test]
    fn width_rejected_when_non_numeric() {
        for width in [json!("80"), json!(true), json!([80]), json!({"value": 80})] {
            assert_width_rejected(width).unwrap();
        }
    }

    fn assert_null_placement_uses_selection(keys: &[&str]) -> std::result::Result<(), Box<dyn std::error::Error>> {
        let image = image_file()?;
        let previous_image = image_file_with_color(31)?;
        for graphic in [false, true] {
            let mut session = Session::new();
            session.execute("file.new", &json!({}))?;
            let selected = session.execute("frame.create", &json!({"rect": [100, 120, 200, 220]}))?;
            let previous = graphic.then(|| session.execute("file.place", &json!({"path": previous_image.path()}))).transpose()?;
            let mut params = json!({"path": image.path()});
            for key in keys {
                params[*key] = Value::Null;
            }

            let placed = session.execute("file.place", &params)?;

            assert_eq!(placed["id"], selected["id"], "keys={keys:?}, graphic={graphic}");
            if let Some(previous) = previous {
                assert_ne!(placed["asset"], previous["asset"]);
            }
            let document = &session.doc()?.doc;
            let id = ItemId(selected["id"].as_u64().ok_or_else(|| crate::EngineError::Other("frame.create returned no numeric id".into()))?);
            let item = document.item(id).ok_or(designcraft_doc::DocError::NoItem(id))?;
            assert_eq!(item.bounds(), Rect::new(100.0, 120.0, 200.0, 220.0));
            assert!(matches!(&item.content, Content::Graphic(_)), "placed frame must be graphic");
            let Content::Graphic(content) = &item.content else {
                return Err(crate::EngineError::Other("placed frame must be graphic".into()).into());
            };
            assert_eq!(json!(content.asset.0), placed["asset"]);
            assert_eq!(document.spreads[0].items.len(), 1);
        }
        Ok(())
    }

    #[test]
    fn selection_used_when_x_null() {
        assert_null_placement_uses_selection(&["x"]).unwrap();
    }

    #[test]
    fn selection_used_when_y_null() {
        assert_null_placement_uses_selection(&["y"]).unwrap();
    }

    #[test]
    fn selection_used_when_spread_null() {
        assert_null_placement_uses_selection(&["spread"]).unwrap();
    }

    #[test]
    fn selection_used_when_width_null() {
        assert_null_placement_uses_selection(&["width"]).unwrap();
    }

    #[test]
    fn selection_used_when_all_placement_parameters_null() {
        assert_null_placement_uses_selection(&["x", "y", "spread", "width"]).unwrap();
    }

    #[test]
    fn implicit_placement_fills_empty_and_replaces_graphic_selection() {
        let image = image_file().unwrap();
        let previous_image = image_file_with_color(31).unwrap();
        for graphic in [false, true] {
            let mut session = Session::new();
            session.execute("file.new", &json!({})).unwrap();
            let selected = session.execute("frame.create", &json!({"rect": [100, 120, 200, 220]})).unwrap();
            let previous = graphic.then(|| session.execute("file.place", &json!({"path": previous_image.path()})).unwrap());

            let placed = session.execute("file.place", &json!({"path": image.path()})).unwrap();

            assert_eq!(placed["id"], selected["id"]);
            if let Some(previous) = previous {
                assert_ne!(placed["asset"], previous["asset"]);
            }
            let document = &session.doc().unwrap().doc;
            let item = document.item(ItemId(placed["id"].as_u64().unwrap())).unwrap();
            assert_eq!(item.bounds(), Rect::new(100.0, 120.0, 200.0, 220.0));
            let Content::Graphic(content) = &item.content else { panic!("placed frame must be graphic") };
            assert_eq!(json!(content.asset.0), placed["asset"]);
            assert_eq!(document.spreads[0].items.len(), 1);
        }
    }
}

#[cfg(test)]
mod pdf_crop_tests {
    use serde_json::json;

    use crate::Session;

    /// A PDF that opens only with a password is refused as password-protected, not as a corrupt
    /// image; one with only an owner password (printing or copying restricted) places.
    #[test]
    fn a_password_protected_pdf_says_so() {
        use craft_pdf::cos::{Document, SaveOptions, write_full};
        use craft_pdf::crypt::{Algorithm, NewEncryption};
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        let plain = crate::cmd::file::base64_decode(s.execute("file.exportPdf", &json!({})).unwrap()["base64"].as_str().unwrap());
        let protect = |user: &str| {
            let mut doc = Document::open(std::sync::Arc::new(plain.clone())).unwrap();
            let params = NewEncryption {
                algorithm: Algorithm::Aes256,
                user_password: user,
                owner_password: "owner",
                permissions: -4,
                encrypt_metadata: true,
                seed: [7; 32],
            };
            doc.set_encryption(&params).unwrap();
            crate::cmd::file::base64_encode(&write_full(&doc, &SaveOptions::default()).unwrap())
        };
        for page in [json!(null), json!(1)] {
            let e = s.execute("file.place", &json!({"base64": protect("secret"), "name": "a.pdf", "pdfPage": page})).unwrap_err().to_string();
            assert!(e.contains("password"), "{e}");
        }
        // Several files chosen in File › Place load the place cursor through `place.load`.
        let e = s.execute("place.load", &json!({"files": [{"base64": protect("secret"), "name": "c.pdf"}]})).unwrap_err().to_string();
        assert!(e.contains("password"), "{e}");
        assert!(s.execute("file.place", &json!({"base64": protect(""), "name": "b.pdf"})).is_ok(), "an owner password alone doesn't stop placing");
    }

    #[test]
    fn place_pdf_cropped_to_its_trim_box() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("layout.documentSetup", &json!({"bleed": 9})).unwrap();
        let b64 = s.execute("file.exportPdf", &json!({"bleed": true})).unwrap()["base64"].as_str().unwrap().to_string();
        let mut t = Session::new();
        t.execute("file.new", &json!({})).unwrap();
        let size = |t: &mut Session, crop: &str| {
            t.execute("edit.deselectAll", &json!({})).unwrap();
            let r = t.execute("file.place", &json!({"base64": b64, "name": "a.pdf", "pdfCrop": crop, "width": 630, "x": 0, "y": 0})).unwrap();
            let id = designcraft_doc::ItemId(r["id"].as_u64().unwrap());
            t.doc().unwrap().doc.item(id).unwrap().bounds()
        };
        let full = size(&mut t, "crop");
        let trim = size(&mut t, "trim");
        assert!((full.width() - 630.0).abs() < 1e-6, "{full:?}");
        assert!((trim.width() - 612.0).abs() < 1e-3 && (trim.height() - 792.0).abs() < 1e-3, "{trim:?}");
        assert!(t.execute("file.place", &json!({"base64": b64, "name": "a.pdf", "pdfCrop": "nope"})).is_err());
    }

    /// Placing with `trim` stores the choice; the graphic spans the trim box and draws only it,
    /// even in a frame larger than the graphic.
    #[test]
    fn a_pdf_placed_with_its_trim_box_stores_and_draws_that_box() {
        // Letter with a 9 pt bleed: black in the bleed's top-left corner and a black square inside.
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("layout.documentSetup", &json!({"bleed": 9})).unwrap();
        for rect in [[-9, -9, 0, 0], [10, 10, 30, 30]] {
            let id = s.execute("frame.create", &json!({"rect": rect})).unwrap()["id"].clone();
            s.execute("object.fill", &json!({"ids": [id], "swatch": "[Black]"})).unwrap();
        }
        let b64 = s.execute("file.exportPdf", &json!({"bleed": true})).unwrap()["base64"].as_str().unwrap().to_string();

        let mut t = Session::new();
        t.execute("file.new", &json!({})).unwrap();
        // `width` is the whole page's (630 pt with its bleed): half size.
        let r = t.execute("file.place", &json!({"base64": b64, "name": "a.pdf", "pdfCrop": "trim", "width": 315, "x": 100, "y": 100})).unwrap();
        let id = designcraft_doc::ItemId(r["id"].as_u64().unwrap());
        let d = t.doc().unwrap().doc.clone();
        let it = d.item(id).unwrap();
        let g = it.graphic().unwrap().clone();
        let a = &d.assets[&g.asset];
        assert_eq!(a.pdf_crop, designcraft_doc::PdfCrop::Trim);
        let b = a.shown_box().unwrap();
        let want = [9.0 / 630.0, 9.0 / 810.0, 621.0 / 630.0, 801.0 / 810.0];
        assert!(b.iter().zip(want).all(|(x, y)| (x - y).abs() < 1e-4), "{b:?}");
        assert!((g.size.0 - 612.0).abs() < 1e-3 && (g.size.1 - 792.0).abs() < 1e-3, "{:?}", g.size);
        let shown = (it.xf * g.xf).transform_rect_bbox(designcraft_geom::Rect::new(0.0, 0.0, g.size.0, g.size.1));
        let fb = it.bounds();
        for (x, y) in [(shown.x0, 100.0), (shown.y0, 100.0), (shown.x1, 406.0), (shown.y1, 496.0), (fb.x1, 406.0), (fb.y1, 496.0)] {
            assert!((x - y).abs() < 1e-3, "{shown:?} {fb:?}");
        }

        // A frame larger than the graphic still shows only the trim box.
        t.edit(|d, _| {
            d.item_mut(id).unwrap().path = designcraft_geom::shapes::rectangle(designcraft_geom::Rect::new(90.0, 90.0, 416.0, 506.0));
            Ok(())
        })
        .unwrap();
        let d = t.doc().unwrap().doc.clone();
        let mut rr = designcraft_render::Renderer::new();
        rr.threads = 0;
        let img = rr.render_page(&d, &t.cache, 0, 1.0, false, &Default::default()).unwrap();
        let dark = |x: u32, y: u32| img.pixel(x, y)[0] < 60;
        // The page sits at 95.5: its bleed corner (95.5–100) is cut off, the square (105–115) shows
        // where it is on the page.
        assert!(!dark(97, 97), "the bleed is outside the trim box");
        assert!(!dark(103, 103), "the page is offset by its bleed");
        assert!(dark(110, 110), "the square inside the trim box");
    }

    #[test]
    fn placed_pdf_keeps_its_exact_page_size() {
        // A 100.4 x 50.4 pt page placed 100.4 pt wide is 50.4 pt tall, not stretched to whole points.
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 100.4, "height": 50.4, "pages": 1})).unwrap();
        let b64 = s.execute("file.exportPdf", &json!({})).unwrap()["base64"].as_str().unwrap().to_string();
        let mut t = Session::new();
        t.execute("file.new", &json!({})).unwrap();
        let r = t.execute("file.place", &json!({"base64": b64, "name": "a.pdf", "width": 100.4, "x": 0, "y": 0})).unwrap();
        let id = designcraft_doc::ItemId(r["id"].as_u64().unwrap());
        let d = &t.doc().unwrap().doc;
        let it = d.item(id).unwrap();
        let b = it.bounds();
        assert!((b.width() - 100.4).abs() < 1e-3 && (b.height() - 50.4).abs() < 1e-3, "{b:?}");
        let designcraft_doc::Content::Graphic(g) = &it.content else { panic!("not a graphic") };
        assert!((g.size.0 - 100.4).abs() < 1e-3 && (g.size.1 - 50.4).abs() < 1e-3, "{:?}", g.size);
    }
}

#[cfg(test)]
mod layout_place_tests {
    use serde_json::json;

    use crate::Session;

    #[test]
    fn place_a_page_of_an_idml_file_as_a_group() {
        let mut a = Session::new();
        a.execute("file.new", &json!({"pages": 2})).unwrap();
        a.execute("frame.create", &json!({"rect": [100, 100, 200, 150], "content": "text", "text": "From page one", "caret": false})).unwrap();
        a.execute("frame.create", &json!({"rect": [300, 400, 350, 450]})).unwrap();
        let idml = designcraft_idml::export_idml(&a.doc().unwrap().doc);
        let b64 = super::base64_encode(&idml);
        let mut b = Session::new();
        b.execute("file.new", &json!({})).unwrap();
        let r = b.execute("file.place", &json!({"base64": b64, "name": "src.idml", "layoutPage": 1, "x": 0, "y": 0})).unwrap();
        assert_eq!(r["items"], 2);
        let d = &b.doc().unwrap().doc;
        let g = d.item(designcraft_doc::ItemId(r["id"].as_u64().unwrap())).unwrap();
        assert_eq!(g.children().len(), 2, "one group");
        let bb = g.bounds();
        assert!((bb.x0 - 100.0).abs() < 1e-6 && (bb.y0 - 100.0).abs() < 1e-6, "page top-left at 0,0: {bb:?}");
        assert!(d.stories.values().any(|st| st.text == "From page one"), "stories come along");
        assert!(b.execute("file.place", &json!({"base64": b64, "name": "src.idml", "layoutPage": 2})).is_err(), "page 2 is empty");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn place_an_idml_page_with_a_linked_graphic_adopts_the_link() {
        let dir = tempfile::TempDir::new().unwrap();
        let (pkg_dir, dst_dir) = (dir.path().join("pkg"), dir.path().join("dst"));
        std::fs::create_dir_all(pkg_dir.join("Links")).unwrap();
        std::fs::create_dir_all(dst_dir.join("Links")).unwrap();
        let red_png = designcraft_render::Rendered { width: 20, height: 20, pixels: [210, 20, 20, 255].repeat(400) }.to_png();
        let blue_png = designcraft_render::Rendered { width: 20, height: 20, pixels: [20, 20, 210, 255].repeat(400) }.to_png();
        let photo = pkg_dir.join("Links").join("photo.png");
        std::fs::write(&photo, &red_png).unwrap();
        std::fs::write(dst_dir.join("Links").join("photo.png"), &blue_png).unwrap();

        let mut src = Session::new();
        src.execute("file.new", &json!({})).unwrap();
        src.execute("file.place", &json!({"path": photo, "width": 40, "x": 10, "y": 10})).unwrap();
        let idml = designcraft_idml::export_idml_with(
            &src.doc().unwrap().doc,
            &designcraft_idml::ExportOptions { embed_images: false, ..Default::default() },
        );
        let idml_path = pkg_dir.join("src.idml");
        std::fs::write(&idml_path, idml).unwrap();

        let mut dst = Session::new();
        dst.execute("file.new", &json!({})).unwrap();
        let dst_path = dst_dir.join("out.designcraft");
        dst.execute("file.saveAs", &json!({"path": dst_path})).unwrap();
        let placed = dst.execute("file.place", &json!({"path": idml_path, "layoutPage": 1, "x": 50, "y": 50})).unwrap();
        assert_eq!(placed["items"], 1);

        let d = dst.doc().unwrap().doc.clone();
        assert_eq!(d.assets.len(), 1);
        let asset = d.assets.values().next().unwrap();
        assert_eq!(asset.storage, designcraft_doc::Storage::Linked);
        assert!(asset.data.embedded_bytes().is_none());
        let expected_photo = std::path::absolute(&photo).unwrap();
        assert_eq!(asset.link.as_deref(), expected_photo.to_str());
        assert_eq!(asset.link_relative.as_deref(), Some("../pkg/Links/photo.png"), "relative link must be rebased to dst");
        let list = dst.execute("links.list", &json!({})).unwrap();
        assert_eq!(list[0]["storage"], "linked");
        assert_eq!(list[0]["status"], "ok");

        let mut renderer = designcraft_render::Renderer::new();
        renderer.threads = 0;
        let img = renderer.render_page(&d, &dst.cache, 0, 1.0, false, &Default::default()).unwrap();
        let px = img.pixel(65, 65);
        assert!(px[0] > 150 && px[2] < 80, "expected red linked graphic, got {px:?}");
    }

    #[test]
    fn place_an_idml_page_with_embed_keeps_its_graphics_embedded() {
        let dir = tempfile::TempDir::new().unwrap();
        std::fs::create_dir_all(dir.path().join("Links")).unwrap();
        let png = designcraft_render::Rendered { width: 20, height: 20, pixels: [210, 20, 20, 255].repeat(400) }.to_png();
        let photo = dir.path().join("Links").join("photo.png");
        std::fs::write(&photo, &png).unwrap();

        let mut src = Session::new();
        src.execute("file.new", &json!({})).unwrap();
        src.execute("file.place", &json!({"path": photo, "width": 40, "x": 10, "y": 10})).unwrap();
        let idml = designcraft_idml::export_idml_with(
            &src.doc().unwrap().doc,
            &designcraft_idml::ExportOptions { embed_images: false, ..Default::default() },
        );
        let idml_path = dir.path().join("src.idml");
        std::fs::write(&idml_path, idml).unwrap();

        let mut dst = Session::new();
        dst.execute("file.new", &json!({})).unwrap();
        let placed = dst.execute("file.place", &json!({"path": idml_path, "layoutPage": 1, "x": 50, "y": 50, "embed": true})).unwrap();
        assert_eq!(placed["items"], 1);

        let d = &dst.doc().unwrap().doc;
        assert_eq!(d.assets.len(), 1);
        let asset = d.assets.values().next().unwrap();
        assert_eq!(asset.storage, designcraft_doc::Storage::Embedded, "embed: true keeps the page's graphic in the document");
        assert_eq!(asset.data.embedded_bytes().map(|b| b.as_slice()), Some(png.as_slice()), "the file's bytes are embedded");
    }
}

#[cfg(test)]
mod nested_frame_tests {
    use std::sync::Arc;

    use designcraft_doc::{Content, Item, ItemId, Shape, SpreadRef};
    use designcraft_geom::{Affine, Rect, shapes};
    use serde_json::json;

    use crate::Session;

    fn png(red: u8) -> String {
        let png = designcraft_render::Rendered { width: 40, height: 20, pixels: [red, 90, 30, 255].repeat(800) }.to_png();
        super::super::base64_encode(&png)
    }

    /// A graphic placed into a frame holding an image pasted into it (how a document from InDesign
    /// keeps a photo) replaces the image and fills the frame, which keeps its size.
    #[test]
    fn placing_into_a_frame_with_a_nested_image_replaces_it() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let first = s.execute("file.place", &json!({"base64": png(200), "name": "old.png", "x": 0, "y": 0})).unwrap();
        let old = ItemId(first["id"].as_u64().unwrap());
        let frame = s
            .edit(|d, _| {
                let mut image = (*d.item(old).unwrap()).clone();
                d.remove_item(old)?;
                image.xf = Affine::translate((-20.0, -20.0));
                let id = ItemId(d.alloc());
                let mut frame = Item::new(id, image.layer, Shape::Rectangle, shapes::rectangle(Rect::new(0.0, 0.0, 60.0, 90.0)));
                frame.xf = Affine::translate((100.0, 100.0));
                frame.content = Content::Group { items: vec![Arc::new(image)] };
                d.insert_item(SpreadRef::Doc(0), frame, None)?;
                Ok(id)
            })
            .unwrap();
        s.execute("selection.set", &json!({"ids": [frame.0]})).unwrap();
        s.execute("file.place", &json!({"base64": png(20), "name": "new.png"})).unwrap();
        let d = &s.doc().unwrap().doc;
        let it = d.item(frame).unwrap();
        let Content::Graphic(g) = &it.content else { panic!("the frame holds the new graphic: {:?}", it.content) };
        assert_eq!(d.assets[&g.asset].name, "new.png");
        assert_eq!(it.inner_bounds(), Rect::new(0.0, 0.0, 60.0, 90.0), "the frame keeps its size");
        assert_eq!(d.spreads[0].items.len(), 1, "no new object");
    }

    /// An image placed into a new frame, with `file.place` or the loaded place cursor, takes the
    /// default graphic frame style's fill, stroke, corners and effects.
    #[test]
    fn a_placed_image_takes_the_whole_default_graphic_frame_style() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute(
            "style.object.edit",
            &json!({"name": designcraft_doc::BASIC_GRAPHICS_FRAME, "fill": "[Paper]", "stroke": {"swatch": "[Black]", "weight": 2}, "corners": {"shape": "rounded", "size": 5}, "feather": 3}),
        )
        .unwrap();
        let placed = s.execute("file.place", &json!({"base64": png(200), "name": "a.png", "x": 36, "y": 36})).unwrap();
        s.execute("place.load", &json!({"base64": png(20), "name": "b.png"})).unwrap();
        let dropped = s.execute("place.drop", &json!({"x": 300, "y": 36})).unwrap();
        let d = &s.doc().unwrap().doc;
        for r in [placed, dropped] {
            let it = d.item(ItemId(r["id"].as_u64().unwrap())).unwrap();
            assert!(matches!(it.content, Content::Graphic(_)));
            assert_eq!(
                (it.fill.swatch.as_str(), it.stroke.swatch.as_str(), it.stroke.weight, it.effects.feather),
                ("[Paper]", "[Black]", 2.0, 3.0),
                "{r}"
            );
            assert!(!it.corners.is_none(), "the style's corners: {r}");
        }
    }

    /// A document saved with the earlier built-in [Basic Graphics Frame] (a 1 pt [Black] stroke)
    /// opens with no stroke in that style, so an image placed into it gets no border.
    #[test]
    fn an_image_placed_into_an_older_document_gets_no_border() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let d = Arc::make_mut(&mut s.doc_mut().unwrap().doc);
        let styles = d.styles_mut();
        styles.graphic_frame_stroke_current = false;
        let os = styles.object.iter_mut().find(|o| o.name == designcraft_doc::BASIC_GRAPHICS_FRAME).unwrap();
        os.stroke = Some(designcraft_doc::Stroke::default());
        let file = tempfile::Builder::new().suffix(".designcraft").tempfile().unwrap();
        s.execute("file.saveACopy", &json!({"path": file.path().to_string_lossy()})).unwrap();

        let mut t = Session::new();
        t.execute("file.open", &json!({"path": file.path().to_string_lossy()})).unwrap();
        let r = t.execute("file.place", &json!({"base64": png(200), "name": "a.png", "x": 36, "y": 36})).unwrap();
        let d = &t.doc().unwrap().doc;
        let it = d.item(ItemId(r["id"].as_u64().unwrap())).unwrap();
        assert!(it.stroke.is_none(), "{:?}", it.stroke);
        assert_eq!(d.styles.object_style(designcraft_doc::BASIC_GRAPHICS_FRAME).unwrap().stroke, Some(designcraft_doc::Stroke::none()));
    }

    /// Images placed in a grid or on a contact sheet take the default graphic frame style's fill,
    /// stroke, corners and effects, as a single placed image does.
    #[test]
    fn grid_and_contact_sheet_frames_take_the_whole_default_graphic_frame_style() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute(
            "style.object.edit",
            &json!({"name": designcraft_doc::BASIC_GRAPHICS_FRAME, "fill": "[Paper]", "stroke": {"swatch": "[Black]", "weight": 2}, "corners": {"shape": "rounded", "size": 5}, "feather": 3}),
        )
        .unwrap();
        s.execute("place.load", &json!({"base64": png(20), "name": "a.png"})).unwrap();
        s.execute("place.grid", &json!({"rect": [0, 0, 200, 100], "columns": 2, "rows": 1})).unwrap();
        s.execute("place.load", &json!({"base64": png(20), "name": "b.png"})).unwrap();
        let grid = s.doc().unwrap().selection.items.clone();
        s.execute("place.contactSheet", &json!({})).unwrap();
        let sheet = s.doc().unwrap().selection.items.clone();
        assert_eq!((grid.len(), sheet.len()), (1, 1));
        let d = &s.doc().unwrap().doc;
        for id in grid.into_iter().chain(sheet) {
            let it = d.item(id).unwrap();
            assert!(matches!(it.content, Content::Graphic(_)));
            assert_eq!((it.fill.swatch.as_str(), it.stroke.swatch.as_str(), it.stroke.weight, it.effects.feather), ("[Paper]", "[Black]", 2.0, 3.0));
            assert!(!it.corners.is_none(), "the style's corners");
        }
    }

    /// A graphic placed or dropped in place of the one a frame shows keeps its Frame Fitting
    /// Options.
    #[test]
    fn a_replaced_graphic_keeps_the_fitting_options() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let frame = ItemId(s.execute("frame.create", &json!({"rect": [100, 100, 200, 160]})).unwrap()["id"].as_u64().unwrap());
        s.execute("file.place", &json!({"base64": png(200), "name": "a.png", "frame": frame.0})).unwrap();
        s.edit(|d, _| {
            let Content::Graphic(g) = &mut d.item_mut(frame).unwrap().content else { panic!("a graphic") };
            g.auto_fit = designcraft_doc::Fitting::FitProportionally;
            g.fit_align = 0;
            g.crop = [1.0, 2.0, 3.0, 4.0];
            Ok(())
        })
        .unwrap();
        for cmd in ["file.place", "place.drop"] {
            if cmd == "place.drop" {
                s.execute("place.load", &json!({"base64": png(40), "name": "c.png"})).unwrap();
                s.execute(cmd, &json!({"frame": frame.0})).unwrap();
            } else {
                s.execute(cmd, &json!({"base64": png(20), "name": "b.png", "frame": frame.0})).unwrap();
            }
            let d = &s.doc().unwrap().doc;
            let Content::Graphic(g) = &d.item(frame).unwrap().content else { panic!("a graphic") };
            assert_eq!(g.auto_fit, designcraft_doc::Fitting::FitProportionally, "{cmd}");
            assert_eq!((g.fit_align, g.crop), (0, [1.0, 2.0, 3.0, 4.0]), "{cmd}");
        }
    }

    /// With Auto-Fit on, the frame's fitting and Align From place the new graphic, not the old one's
    /// area: at once, not only on the next resize.
    #[test]
    fn a_replaced_graphic_follows_auto_fit_and_align_from() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let frame = ItemId(s.execute("frame.create", &json!({"rect": [100, 100, 200, 160]})).unwrap()["id"].as_u64().unwrap());
        for cmd in ["file.place", "place.drop"] {
            s.execute("file.place", &json!({"base64": png(200), "name": "a.png", "frame": frame.0})).unwrap();
            s.edit(|d, _| {
                let Content::Graphic(g) = &mut d.item_mut(frame).unwrap().content else { panic!("a graphic") };
                g.auto_fit = designcraft_doc::Fitting::FitProportionally;
                g.fit_align = 8;
                g.xf = Affine::translate((90.0, 95.0)) * Affine::scale(5.0);
                Ok(())
            })
            .unwrap();
            if cmd == "place.drop" {
                s.execute("place.load", &json!({"base64": png(40), "name": "c.png"})).unwrap();
                s.execute(cmd, &json!({"frame": frame.0})).unwrap();
            } else {
                s.execute(cmd, &json!({"base64": png(20), "name": "b.png", "frame": frame.0})).unwrap();
            }
            let d = &s.doc().unwrap().doc;
            let Content::Graphic(g) = &d.item(frame).unwrap().content else { panic!("a graphic") };
            // 40×20 fitted in 100×60, against the bottom right.
            let shown = g.xf.transform_rect_bbox(Rect::new(0.0, 0.0, g.size.0, g.size.1));
            assert_eq!(shown, Rect::new(100.0, 110.0, 200.0, 160.0), "{cmd}");
        }
    }

    /// A frame holding several pasted graphics isn't replaced by one placed with it selected.
    #[test]
    fn placing_with_a_frame_of_several_nested_images_selected_leaves_them() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let first = ItemId(s.execute("file.place", &json!({"base64": png(200), "name": "old.png", "x": 0, "y": 0})).unwrap()["id"].as_u64().unwrap());
        let frame = s
            .edit(|d, _| {
                let image = (*d.item(first).unwrap()).clone();
                d.remove_item(first)?;
                let id = ItemId(d.alloc());
                let mut second = image.clone();
                second.id = ItemId(d.alloc());
                let mut frame = Item::new(id, image.layer, Shape::Rectangle, shapes::rectangle(Rect::new(0.0, 0.0, 60.0, 90.0)));
                frame.content = Content::Group { items: vec![Arc::new(image), Arc::new(second)] };
                d.insert_item(SpreadRef::Doc(0), frame, None)?;
                Ok(id)
            })
            .unwrap();
        s.execute("selection.set", &json!({"ids": [frame.0]})).unwrap();
        s.execute("file.place", &json!({"base64": png(20), "name": "new.png"})).unwrap();
        let d = &s.doc().unwrap().doc;
        let Content::Group { items } = &d.item(frame).unwrap().content else { panic!("the frame keeps its images") };
        assert_eq!(items.len(), 2);
        assert_eq!(d.spreads[0].items.len(), 2, "the new graphic is its own object");
    }

    /// A graphic replacing the one a frame shows keeps the frame's crop and zoom: one of the same
    /// proportions lands exactly over the old one (in the frame or pasted into it), another covers
    /// the same area, centred on it.
    #[test]
    fn a_replaced_graphic_keeps_the_crop_and_zoom() {
        let png_of = |w: u32, h: u32, red: u8| {
            let png = designcraft_render::Rendered { width: w, height: h, pixels: [red, 90, 30, 255].repeat((w * h) as usize) }.to_png();
            super::super::base64_encode(&png)
        };
        let graphic = |s: &Session, id: ItemId| match &s.doc().unwrap().doc.item(id).unwrap().content {
            Content::Graphic(g) => g.clone(),
            other => panic!("a graphic: {other:?}"),
        };
        let close = |a: Affine, b: Affine| a.as_coeffs().iter().zip(b.as_coeffs()).all(|(x, y)| (x - y).abs() < 1e-9);
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let frame = s.execute("frame.create", &json!({"rect": [100, 100, 200, 160]})).unwrap()["id"].as_u64().unwrap();
        let frame = ItemId(frame);
        s.execute("file.place", &json!({"base64": png_of(40, 20, 200), "name": "a.png", "frame": frame.0})).unwrap();
        // Zoomed in and moved within the frame.
        let zoomed = Affine::translate((90.0, 95.0)) * Affine::scale(5.0);
        s.edit(|d, _| {
            if let Content::Graphic(g) = &mut d.item_mut(frame).unwrap().content {
                g.xf = zoomed;
            }
            Ok(())
        })
        .unwrap();
        // Same proportions: exactly where the old one was.
        s.execute("file.place", &json!({"base64": png_of(80, 40, 20), "name": "b.png", "frame": frame.0})).unwrap();
        let g = graphic(&s, frame);
        let shown = |g: &designcraft_doc::Graphic| g.xf.transform_rect_bbox(Rect::new(0.0, 0.0, g.size.0, g.size.1));
        assert!(close(g.xf * Affine::scale(g.size.0 / 40.0), zoomed), "{:?}", g.xf);
        assert_eq!(shown(&g), Rect::new(90.0, 95.0, 290.0, 195.0));
        // Other proportions: covers the same area, centred.
        s.execute("file.place", &json!({"base64": png_of(20, 20, 60), "name": "c.png", "frame": frame.0})).unwrap();
        let c = shown(&graphic(&s, frame));
        assert!((c.width() - 200.0).abs() < 1e-9 && (c.height() - 200.0).abs() < 1e-9, "{c:?}");
        assert!((c.center().x - 190.0).abs() < 1e-9 && (c.center().y - 145.0).abs() < 1e-9, "{c:?}");
        // Pasted into the frame: the nested image's own transform carries over too.
        s.edit(|d, _| {
            let it = d.item_mut(frame).unwrap();
            let mut image = it.clone();
            image.id = ItemId(d.alloc());
            image.xf = Affine::translate((-7.0, 3.0));
            let it = d.item_mut(frame).unwrap();
            it.content = Content::Group { items: vec![Arc::new(image)] };
            Ok(())
        })
        .unwrap();
        let before = match &s.doc().unwrap().doc.item(frame).unwrap().content {
            Content::Group { items } => match &items[0].content {
                Content::Graphic(g) => items[0].xf.transform_rect_bbox(shown(g)),
                other => panic!("a nested graphic: {other:?}"),
            },
            other => panic!("a frame with a nested image: {other:?}"),
        };
        s.execute("file.place", &json!({"base64": png_of(30, 30, 90), "name": "d.png", "frame": frame.0})).unwrap();
        let after = shown(&graphic(&s, frame));
        for (a, b) in [(after.x0, before.x0), (after.y0, before.y0), (after.x1, before.x1), (after.y1, before.y1)] {
            assert!((a - b).abs() < 1e-9, "{after:?} is where the nested image was, {before:?}");
        }
    }
}

#[cfg(test)]
mod cursor_cap_tests {
    use serde_json::{Value, json};

    use super::MAX_LOADED_IMAGES;
    use crate::Session;

    fn png() -> String {
        let png = designcraft_render::Rendered { width: 4, height: 4, pixels: [200, 90, 30, 255].repeat(16) }.to_png();
        super::super::base64_encode(&png)
    }

    /// A session whose place cursor holds `held` images, loaded without decoding each of them.
    fn holding(held: usize) -> Session {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("place.load", &json!({"base64": png(), "name": "first.png"})).unwrap();
        let first = s.loaded.unwrap();
        s.loaded_queue = std::iter::repeat_n(first, held - 1).collect();
        s
    }

    fn count(s: &Session) -> usize {
        super::loaded_count(s)
    }

    /// Every way of adding to the cursor stops at the cap, and a refused add changes nothing.
    #[test]
    fn appending_stops_at_the_cap_on_the_whole_cursor() {
        let image = png();
        let single = json!({"base64": image, "name": "a.png", "append": true});
        let placed = json!({"base64": image, "name": "a.png", "append": true, "loadCursor": true});
        let two = json!({"files": [{"base64": image, "name": "a.png"}, {"base64": image, "name": "b.png"}], "append": true});
        for (command, params) in [("place.load", &single), ("file.place", &placed), ("place.load", &two)] {
            let mut s = holding(MAX_LOADED_IMAGES);
            let assets = s.doc().unwrap().doc.assets.len();
            assert!(s.execute(command, params).is_err(), "{command} {params}");
            assert_eq!(count(&s), MAX_LOADED_IMAGES, "{command} {params}");
            assert_eq!(s.doc().unwrap().doc.assets.len(), assets, "{command} {params}");
        }
        // One over, as a batch.
        let mut s = holding(MAX_LOADED_IMAGES - 1);
        assert!(s.execute("place.load", &two).is_err());
        assert_eq!(count(&s), MAX_LOADED_IMAGES - 1);
    }

    /// The last places up to the cap load, and an unreadable batch reports the cap before decoding.
    #[test]
    fn appending_up_to_the_cap_still_loads() {
        let image = png();
        for params in
            [json!({"base64": image, "name": "a.png", "append": true}), json!({"files": [{"base64": image, "name": "a.png"}], "append": true})]
        {
            let mut s = holding(MAX_LOADED_IMAGES - 1);
            s.execute("place.load", &params).unwrap();
            assert_eq!(count(&s), MAX_LOADED_IMAGES, "{params}");
        }
        let mut s = holding(MAX_LOADED_IMAGES);
        let error =
            s.execute("place.load", &json!({"files": [{"base64": "not an image", "name": "a.png"}], "append": true})).unwrap_err().to_string();
        assert!(error.contains(&MAX_LOADED_IMAGES.to_string()), "{error}");
    }

    /// Without `append` the new images replace the cursor, so what it holds doesn't count.
    #[test]
    fn replacing_a_full_cursor_is_not_capped() {
        let image = png();
        let mut s = holding(MAX_LOADED_IMAGES);
        let result: Value = s.execute("place.load", &json!({"base64": image, "name": "a.png"})).unwrap();
        assert_eq!(result["loaded"], true);
        assert_eq!(count(&s), 1);
        let mut s = holding(MAX_LOADED_IMAGES);
        s.execute("place.load", &json!({"files": [{"base64": image, "name": "a.png"}]})).unwrap();
        assert_eq!(count(&s), 1);
    }
}

#[cfg(test)]
mod cell_drop_tests {
    use designcraft_doc::StoryId;
    use serde_json::json;

    use crate::Session;

    fn png() -> String {
        let png = designcraft_render::Rendered { width: 40, height: 20, pixels: [200, 90, 30, 255].repeat(800) }.to_png();
        super::super::base64_encode(&png)
    }

    /// The loaded place cursor dropped on a table cell: an empty cell becomes a graphic cell, and a
    /// cell with text keeps its text and gets the image as an anchored object.
    #[test]
    fn the_place_cursor_makes_a_graphic_cell_or_an_inline_object() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 500, 400], "content": "text", "text": ""})).unwrap();
        let sid = r["story"].as_u64().unwrap();
        s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
        s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap();
        s.execute("table.setCell", &json!({"rows": [0, 0], "cols": [1, 1], "text": "Caption"})).unwrap();
        let tid = *s.doc().unwrap().doc.story(StoryId(sid)).unwrap().tables.keys().next().unwrap();
        let image = json!({"base64": png(), "name": "a.png"});
        s.execute("place.load", &json!({"files": [image, image]})).unwrap();

        s.execute("place.drop", &json!({"story": sid, "table": tid, "row": 0, "col": 0})).unwrap();
        assert!(s.loaded.is_some(), "the cursor keeps the rest of the queue");
        s.execute("place.drop", &json!({"story": sid, "table": tid, "row": 0, "col": 1})).unwrap();

        let d = &s.doc().unwrap().doc;
        let t = d.story(StoryId(sid)).unwrap().find_table(tid).unwrap();
        let (empty, text) = (t.cell(0, 0).unwrap(), t.cell(0, 1).unwrap());
        assert!(empty.graphic.is_some(), "the empty cell became a graphic cell");
        assert!(text.graphic.is_none(), "the text cell stays a text cell");
        assert_eq!(text.text.objects.len(), 1, "the image is anchored in the text cell");
        assert!(text.text.text.contains("Caption"), "the cell's text is kept: {:?}", text.text.text);
    }

    #[test]
    fn placing_svg_with_omitted_nested_svgs_reports_warning() {
        let b64 = |bytes: &[u8]| super::super::base64_encode(bytes);
        let child_ok = r#"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4"><rect width="4" height="4" fill="blue"/></svg>"#;
        let clean = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20"><image width="10" height="10" href="data:image/svg+xml;base64,{}"/></svg>"#,
            b64(child_ok.as_bytes())
        );
        let broken = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20"><image width="10" height="10" href="data:image/svg+xml;base64,{}"/></svg>"#,
            b64(b"<svg xmlns='http://www.w3.org/2000/svg'><unclosed")
        );
        let chunk = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4">{}</svg>"#, "<g/>".repeat(40_000));
        let chunk_b64 = b64(chunk.as_bytes());
        let over_limit = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="30" height="10"><image x="0" width="10" height="10" href="data:image/svg+xml;base64,{chunk_b64}"/><image x="10" width="10" height="10" href="data:image/svg+xml;base64,{chunk_b64}"/><image x="20" width="10" height="10" href="data:image/svg+xml;base64,{chunk_b64}"/></svg>"#
        );

        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();

        let ok_place = s.execute("file.place", &json!({"base64": b64(clean.as_bytes()), "name": "clean.svg", "x": 10, "y": 10})).unwrap();
        assert!(ok_place.get("warnings").is_none(), "clean SVG has no warning: {ok_place}");

        let over = s.execute("file.place", &json!({"base64": b64(over_limit.as_bytes()), "name": "over-limit.svg", "x": 40, "y": 10})).unwrap();
        assert_eq!(over["warnings"], json!([format!("over-limit.svg: {}", designcraft_images::OMITTED_SVG_IMAGES_WARNING)]), "{over}");

        let cursor = s.execute("file.place", &json!({"base64": b64(broken.as_bytes()), "name": "broken-child.svg", "loadCursor": true})).unwrap();
        assert_eq!(cursor["warnings"], json!([format!("broken-child.svg: {}", designcraft_images::OMITTED_SVG_IMAGES_WARNING)]), "{cursor}");

        let single = s.execute("place.load", &json!({"base64": b64(broken.as_bytes()), "name": "single.svg"})).unwrap();
        assert_eq!(single["warnings"], json!([format!("single.svg: {}", designcraft_images::OMITTED_SVG_IMAGES_WARNING)]), "{single}");

        let batch = s
            .execute(
                "place.load",
                &json!({"files": [{"base64": b64(clean.as_bytes()), "name": "clean.svg"}, {"base64": b64(broken.as_bytes()), "name": "batch-bad.svg"}]}),
            )
            .unwrap();
        assert_eq!(batch["warnings"], json!([format!("batch-bad.svg: {}", designcraft_images::OMITTED_SVG_IMAGES_WARNING)]), "{batch}");
    }
}
