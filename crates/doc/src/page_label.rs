//! Pages panel colour labels: a page's own label, or the one its parent page gives it. Labels show
//! in the Pages panel only; they never reach the canvas or output.

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::{Document, LAYER_COLORS, Page};

/// The colour label set on a page or a parent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PageLabel {
    /// No label, whatever the page's parent has. Written `"none"`.
    None,
    /// A name of [`LAYER_COLORS`].
    Color(String),
}

impl PageLabel {
    /// The label written `name`: `none` or a colour of [`LAYER_COLORS`], in any case.
    pub fn named(name: &str) -> Option<PageLabel> {
        if name.eq_ignore_ascii_case("none") {
            return Some(PageLabel::None);
        }
        LAYER_COLORS.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(n, _)| PageLabel::Color((*n).to_string()))
    }

    /// `none`, or the colour's name.
    pub fn name(&self) -> &str {
        match self {
            PageLabel::None => "none",
            PageLabel::Color(n) => n,
        }
    }

    pub fn rgb(&self) -> Option<[u8; 3]> {
        match self {
            PageLabel::None => None,
            PageLabel::Color(n) => LAYER_COLORS.iter().find(|(c, _)| c == n).map(|(_, rgb)| *rgb),
        }
    }
}

impl Serialize for PageLabel {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.name())
    }
}

/// For a `color_label` field: anything but a name this build knows reads as no label, so the
/// document still opens.
pub(crate) fn read<'de, D: Deserializer<'de>>(d: D) -> Result<Option<PageLabel>, D::Error> {
    Ok(serde_json::Value::deserialize(d)?.as_str().and_then(PageLabel::named))
}

/// Where a page's shown label comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LabelSource {
    Own,
    Parent,
    /// Neither the page nor its parent has one.
    None,
}

impl LabelSource {
    pub fn name(self) -> &'static str {
        match self {
            LabelSource::Own => "own",
            LabelSource::Parent => "parent",
            LabelSource::None => "none",
        }
    }
}

impl Document {
    /// The label document page `page` shows and where it comes from: its own (also an own
    /// [`PageLabel::None`]), else its parent's. A parent's `None` is the same as no label.
    pub fn page_color_label<'a>(&'a self, page: &'a Page) -> (Option<&'a PageLabel>, LabelSource) {
        if let Some(own) = &page.color_label {
            return (Some(own), LabelSource::Own);
        }
        let parent = page.parent.and_then(|id| self.parent_index(id)).and_then(|i| self.parents.get(i));
        match parent.and_then(|p| p.parent.as_ref()).and_then(|i| i.color_label.as_ref()).filter(|l| **l != PageLabel::None) {
            Some(l) => (Some(l), LabelSource::Parent),
            None => (None, LabelSource::None),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use serde_json::json;

    use super::*;
    use crate::SpreadId;
    use crate::build::NewDocument;

    fn set_parent_label(d: &mut Document, id: SpreadId, label: Option<PageLabel>) {
        let i = d.parent_index(id).unwrap();
        Arc::make_mut(&mut d.parents[i]).parent.as_mut().unwrap().color_label = label;
    }

    #[test]
    fn an_own_label_or_an_own_none_wins_over_the_parents() {
        let mut d = Document::new(&NewDocument::default());
        let parent = d.parents[0].id;
        set_parent_label(&mut d, parent, PageLabel::named("green"));
        let mut page = d.spreads[0].pages[0].clone();
        page.parent = Some(parent);
        let shown = |d: &Document, p: &Page| {
            let (l, from) = d.page_color_label(p);
            (l.map(|l| l.name().to_string()), from)
        };
        assert_eq!(shown(&d, &page), (Some("Green".into()), LabelSource::Parent));
        page.color_label = PageLabel::named("Red");
        assert_eq!(shown(&d, &page), (Some("Red".into()), LabelSource::Own));
        page.color_label = Some(PageLabel::None);
        assert_eq!(shown(&d, &page), (Some("none".into()), LabelSource::Own));
        page.color_label = None;
        page.parent = None;
        assert_eq!(shown(&d, &page), (None, LabelSource::None));
        // A parent that is gone.
        page.parent = Some(SpreadId(u64::MAX));
        assert_eq!(shown(&d, &page), (None, LabelSource::None));
    }

    #[test]
    fn labels_survive_saving_and_a_damaged_one_reads_as_none_set() {
        let d = Document::new(&NewDocument::default());
        let mut page = d.spreads[0].pages[0].clone();
        let unlabelled = serde_json::to_value(&page).unwrap();
        assert!(unlabelled.get("colorLabel").is_none(), "a page without a label is written as before");
        for label in [None, Some(PageLabel::None), PageLabel::named("Dark Green")] {
            page.color_label = label.clone();
            let back: Page = serde_json::from_value(serde_json::to_value(&page).unwrap()).unwrap();
            assert_eq!(back.color_label, label);
        }
        for damaged in [json!("Mauve"), json!(""), json!(null), json!(5), json!(true), json!(["Red"]), json!({"a": 1})] {
            let mut odd = unlabelled.clone();
            odd["colorLabel"] = damaged.clone();
            assert_eq!(serde_json::from_value::<Page>(odd).unwrap().color_label, None, "{damaged}");
        }
    }
}
