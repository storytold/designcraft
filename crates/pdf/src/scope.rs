//! What of the document an export draws besides its pages: which layers, whether the non-printing objects, and whether the
//! guides.

use std::borrow::Cow;

use designcraft_doc::{Document, Layer};

/// Whose objects are drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LayerSet {
    /// The layers that are shown and set to print.
    #[default]
    VisiblePrintable,
    /// The layers that are shown, also those set not to print.
    Visible,
    /// Every layer, also hidden ones.
    All,
}

impl LayerSet {
    fn takes(self, layer: &Layer) -> bool {
        match self {
            Self::VisiblePrintable => crate::layer_exported(layer),
            Self::Visible => layer.visible,
            Self::All => true,
        }
    }
}

/// Which layers and objects an export draws. An object hidden by itself is never drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ExportScope {
    pub layers: LayerSet,
    /// Draw the objects whose Nonprinting attribute is on.
    pub non_printing: bool,
}

impl ExportScope {
    /// `doc` as this scope prints it: the layers it takes are shown and print, and with `non_printing` no object is
    /// non-printing. The PDF writer, the renderer that makes images of effects and flattened regions, and
    /// [`BlankCheck`](crate::BlankCheck) all go by those flags, so they agree on a document made here. A hidden layer
    /// that prints wraps text as a shown one does; its guides stay hidden.
    pub fn document<'a>(&self, doc: &'a Document) -> Cow<'a, Document> {
        let turned_on = |layer: &Layer| self.layers.takes(layer) && !crate::layer_exported(layer);
        let layers = doc.layers.iter().any(turned_on);
        if !layers && !self.non_printing {
            return Cow::Borrowed(doc);
        }
        let mut out = doc.clone();
        for layer in out.layers.iter_mut().filter(|layer| turned_on(layer)) {
            layer.show_guides &= layer.visible;
            layer.visible = true;
            layer.printable = true;
        }
        let objects = if self.non_printing { out.update_placed_items(|it| it.nonprinting, |it| it.nonprinting = false) } else { 0 };
        if layers || objects > 0 { Cow::Owned(out) } else { Cow::Borrowed(doc) }
    }
}

/// The guides an export draws over the pages.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PrintedGuides {
    /// Ruler guides, margins and columns.
    pub rulers: bool,
    pub baseline_grid: bool,
}
