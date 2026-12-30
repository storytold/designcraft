//! The spot inks of placed PDFs: the document has no swatch or setting for them, but each prints a plate.

use std::sync::{Arc, Mutex, PoisonError, Weak};

use designcraft_doc::build::NewDocument;
use designcraft_doc::{Asset, Content, Document, Graphic, GraphicLayerOptions, Item, ItemId, Shape, SpreadRef};
use designcraft_geom::{Affine, Rect, shapes};
use designcraft_pdf::PdfOptions;

/// The resolution, in dpi, a page is separated at to name its inks: craft-prepress finds inks at no more.
const DPI: f32 = 7.2;

/// The sides, in points, of the page a graphic is read on: those a PDF page can have.
const SIDES: (f64, f64) = (3.0, 14_400.0);

/// What says which of its layers a placed PDF shows.
#[derive(Clone, Default, PartialEq)]
struct Layers {
    /// The layers hidden by the placement's own choice, when it has one.
    hidden: Option<Vec<String>>,
    /// The choice the placement kept from an InDesign document.
    kept: Option<Box<GraphicLayerOptions>>,
}

/// The inks of each asset seen while it is in use, by the choice of its layers. A linked file that changes on disk is read
/// again once its link is updated.
static SEEN: Mutex<Vec<(Weak<Asset>, Layers, Vec<String>)>> = Mutex::new(Vec::new());

/// The spot inks the placed PDFs of `doc` paint with the layers each placement shows, each once, by asset.
pub(super) fn spots(doc: &Document) -> Vec<String> {
    let mut placed: Vec<(Graphic, Layers)> = Vec::new();
    let mut add = |graphic: Graphic, hidden: Option<&[String]>| {
        let layers = Layers { hidden: hidden.map(<[String]>::to_vec), kept: graphic.layer_options.clone() };
        if is_pdf(doc, &graphic) && !placed.iter().any(|(known, with)| known.asset == graphic.asset && *with == layers) {
            placed.push((graphic, layers));
        }
    };
    for item in doc.placed_items() {
        if let Some(graphic) = item.drawn_graphic(&doc.assets) {
            add(graphic, item.has_pdf_layer_override().then_some(&item.pdf_hidden_layers));
        }
    }
    for graphic in doc.cell_graphics() {
        add(graphic.clone(), None);
    }
    placed.sort_by_key(|(graphic, _)| graphic.asset);
    let mut out: Vec<String> = Vec::new();
    for (graphic, layers) in placed {
        for name in of(doc, graphic, layers) {
            if !out.contains(&name) {
                out.push(name);
            }
        }
    }
    out
}

/// The export goes by the bytes; a linked file that isn't in memory is known by its type.
fn is_pdf(doc: &Document, graphic: &Graphic) -> bool {
    let pdf = |asset: &Arc<Asset>| asset.mime == "application/pdf" || asset.data.resident().is_some_and(|bytes| bytes.starts_with(b"%PDF"));
    doc.assets.get(&graphic.asset).is_some_and(pdf)
}

fn of(doc: &Document, graphic: Graphic, layers: Layers) -> Vec<String> {
    let Some(asset) = doc.assets.get(&graphic.asset) else { return Vec::new() };
    {
        let mut seen = SEEN.lock().unwrap_or_else(PoisonError::into_inner);
        seen.retain(|(asset, ..)| asset.strong_count() > 0);
        if let Some((.., names)) = seen.iter().find(|(known, with, _)| std::ptr::eq(known.as_ptr(), Arc::as_ptr(asset)) && *with == layers) {
            return names.clone();
        }
    }
    let names = read(asset, graphic, layers.hidden.clone());
    SEEN.lock().unwrap_or_else(PoisonError::into_inner).push((Arc::downgrade(asset), layers, names.clone()));
    names
}

/// The spot inks of a page that holds `graphic` alone, as Export PDF writes it: the export decides which layers show, and how
/// a damaged or protected file is read. None for a graphic that fails the export, which fails the job too, and for the
/// preview of a missing file, which is a picture.
fn read(asset: &Arc<Asset>, graphic: Graphic, hidden: Option<Vec<String>>) -> Vec<String> {
    let side = |points: f64| if points.is_finite() { points.clamp(SIDES.0, SIDES.1) } else { SIDES.0 };
    let (width, height) = (side(graphic.size.0), side(graphic.size.1));
    let mut page = Document::new(&NewDocument { width, height, facing_pages: false, ..NewDocument::default() });
    page.assets.insert(graphic.asset, asset.clone());
    let id = ItemId(page.alloc());
    let mut item = Item::new(id, page.default_layer(), Shape::Rectangle, shapes::rectangle(Rect::new(0.0, 0.0, width, height)));
    item.pdf_layer_override = hidden.is_some();
    item.pdf_hidden_layers = hidden.unwrap_or_default();
    item.content = Content::Graphic(Graphic { size: (width, height), xf: Affine::IDENTITY, clip: None, transparency: Box::default(), ..graphic });
    if page.insert_item(SpreadRef::Doc(0), item, None).is_err() {
        return Vec::new();
    }
    let Ok(pdf) = designcraft_pdf::export_pdf(&page, &designcraft_compose::Cache::new(), &PdfOptions::default()) else { return Vec::new() };
    let Ok(plates) = craft_prepress::plates(&pdf, 0, DPI, &craft_prepress::Options::default()) else { return Vec::new() };
    let spots = plates.inks.spots().map(|(_, spot)| spot.name.clone());
    spots.chain(plates.unseparated.iter().cloned()).collect()
}
