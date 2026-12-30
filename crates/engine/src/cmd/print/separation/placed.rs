//! The spot inks of placed PDFs: the document has no swatch or setting for them, but each prints a plate.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, PoisonError, Weak};

use designcraft_doc::{Asset, Document};

/// The resolution, in dpi, a page is separated at to name its inks: craft-prepress finds inks at no more.
const DPI: f32 = 7.2;

/// The layers a placement hides; `None` where it leaves them as the file has them.
type Hidden = Option<Vec<String>>;

/// The inks of each asset seen while it is in use, by the layers hidden. A linked file that changes on disk is read again
/// once its link is updated.
static SEEN: Mutex<Vec<(Weak<Asset>, Hidden, Vec<String>)>> = Mutex::new(Vec::new());

/// The spot inks the placed PDFs of `doc` paint with the layers each placement shows, each once, in the order the graphics
/// were placed.
pub(super) fn spots(doc: &Document) -> Vec<String> {
    let mut placed = BTreeSet::new();
    for item in doc.placed_items() {
        if let Some(graphic) = item.graphic() {
            placed.insert((graphic.asset, item.has_pdf_layer_override().then(|| item.pdf_hidden_layers.clone())));
        }
    }
    // Graphics that are no items, such as those of table cells, have no layer choice.
    placed.extend(doc.cell_graphics().into_iter().map(|graphic| (graphic.asset, None)));
    let known: BTreeSet<_> = placed.iter().map(|(asset, _)| *asset).collect();
    placed.extend(doc.used_assets().into_iter().filter(|asset| !known.contains(asset)).map(|asset| (asset, None)));
    let mut out: Vec<String> = Vec::new();
    for (asset, hidden) in placed {
        let Some(asset) = doc.assets.get(&asset).filter(|asset| asset.mime == "application/pdf") else { continue };
        for name in of(asset, hidden) {
            if !out.contains(&name) {
                out.push(name);
            }
        }
    }
    out
}

fn of(asset: &Arc<Asset>, hidden: Hidden) -> Vec<String> {
    {
        let mut seen = SEEN.lock().unwrap_or_else(PoisonError::into_inner);
        seen.retain(|(asset, ..)| asset.strong_count() > 0);
        if let Some((.., names)) = seen.iter().find(|(known, with, _)| std::ptr::eq(known.as_ptr(), Arc::as_ptr(asset)) && *with == hidden) {
            return names.clone();
        }
    }
    let names = read(asset, hidden.as_deref());
    SEEN.lock().unwrap_or_else(PoisonError::into_inner).push((Arc::downgrade(asset), hidden, names.clone()));
    names
}

/// None for a file that can't be read, and for its preview, which is a picture. A file whose layers can't be set fails the
/// job; until then its own layers count.
fn read(asset: &Asset, hidden: Option<&[String]>) -> Vec<String> {
    let Some(bytes) = asset.output_bytes().ok().filter(|out| !out.proxied).map(|out| out.bytes) else { return Vec::new() };
    let bytes = designcraft_pdf::placed_pdf_as_exported(&bytes, hidden).unwrap_or(bytes);
    let Ok(plates) = craft_prepress::plates(&bytes, asset.page as usize, DPI, &craft_prepress::Options::default()) else { return Vec::new() };
    let spots = plates.inks.spots().map(|(_, spot)| spot.name.clone());
    spots.chain(plates.unseparated.iter().cloned()).collect()
}
