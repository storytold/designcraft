//! What a print shows of form fields. Paper takes no input, and a print system may draw no field whose
//! appearance a PDF reader has to make, so a print job holds none.

use std::collections::HashMap;
use std::sync::Arc;

use designcraft_color::swatch::BLACK;
use designcraft_compose::{ComposeOptions, ComposedStory, compose_story};
use designcraft_doc::{
    Cap, Content, Document, FieldKind, FormField, Item, ItemId, Join, Leading, ParaFormat, Shape, Story, StoryId, Stroke, TextFrame,
    TextFrameOptions, VerticalJustification, without_markers,
};
use designcraft_geom::{PathData, Point, SubPath};

/// The smallest size, in points, a value is set in to fit its field.
const SMALLEST: f64 = 3.0;
/// The space between the edge of a field that is no text frame and its value.
const INSET: f64 = 2.0;

/// A copy of `doc` in which every form field, on spreads, on parents and in text, is ordinary artwork that
/// looks as the field does on the page: the same object in the same place, with the check mark of a check box that is
/// on drawn over it ([`Item::mark`]). A frame with nothing in it shows the field's value, in the frame's text formatting
/// and the field's size, or smaller where that doesn't fit. `None` when the document has no field.
pub fn with_printed_fields(doc: &Document) -> Option<Document> {
    let mut fields: Vec<&Item> = doc.placed_items().into_iter().filter(|it| it.form_field.is_some()).collect();
    if fields.is_empty() {
        return None;
    }
    // A parent page laid among the pages to print holds the same items as the parent.
    fields.sort_by_key(|it| it.id);
    fields.dedup_by_key(|it| it.id);
    let mut out = doc.clone();
    let mut marks: HashMap<ItemId, ItemId> = HashMap::new();
    let mut values: HashMap<ItemId, StoryId> = HashMap::new();
    let mut sizes: Vec<(StoryId, f64)> = Vec::new();
    for it in fields {
        let Some(field) = &it.form_field else { continue };
        if field.is_checked() {
            marks.insert(it.id, ItemId(out.alloc()));
        } else if let Some(value) = shown_value(doc, it, field) {
            let story = value_story(&mut out, it, &value);
            values.insert(it.id, story);
            sizes.push((story, field.font_size));
        }
    }
    out.update_placed_items(
        |it| it.form_field.is_some(),
        |it| {
            let field = it.form_field.take();
            // The actions of a field go with it, as with Convert to Object.
            it.button = None;
            if let Some(&id) = marks.get(&it.id) {
                it.mark = Some(Arc::new(check_mark(it, id)));
            } else if let (Some(&story), Some(field)) = (values.get(&it.id), field) {
                match &mut it.content {
                    Content::Text(frame) => frame.story = story,
                    content => *content = Content::Text(TextFrame { story, options: value_options(&field) }),
                }
            }
        },
    );
    // Only now does every value have the frame it prints in.
    if !sizes.is_empty() {
        let options = ComposeOptions { starts: Some(Arc::new(out.number_starts())), ..Default::default() };
        for (story, size) in sizes {
            fit(&mut out, story, size, &options);
        }
    }
    Some(out)
}

/// The value the frame of `field` shows: none when the frame has something in it, which is what the page shows.
fn shown_value(doc: &Document, it: &Item, field: &FormField) -> Option<String> {
    let empty = match &it.content {
        Content::Unassigned => true,
        Content::Text(frame) => doc.story(frame.story).is_none_or(|story| story.text.trim().is_empty()),
        Content::Graphic(_) | Content::Group { .. } => false,
    };
    let lines = match field.kind {
        FieldKind::TextField => field.multiline,
        FieldKind::ComboBox | FieldKind::ListBox => false,
        FieldKind::CheckBox | FieldKind::Signature => return None,
    };
    let text: String = without_markers(&field.value.replace("\r\n", "\n"))
        .map(|c| if matches!(c, '\n' | '\r') { if lines { '\n' } else { ' ' } } else { c })
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .take(room(it, field))
        .collect();
    (empty && !text.trim().is_empty()).then_some(text)
}

/// More characters than `it` shows of the value of `field` at any size it is set in: what follows them never prints, and
/// composing it would take long for a long value. Narrow letters set tight take a tenth by half of their size.
fn room(it: &Item, field: &FormField) -> usize {
    if it.text_frame().is_some_and(|frame| frame.options.path.is_some()) {
        return usize::MAX;
    }
    // The size of the frame's own formatting isn't known here.
    let size = if field.font_size > 0.0 { field.font_size.min(SMALLEST) } else { 1.0 };
    let box_ = it.inner_bounds();
    (box_.width() * box_.height() / (0.1 * size * 0.5 * size)) as usize + 1
}

/// Puts `value` in the story of the empty text frame `it`, which keeps its formatting, or in a new one: for a frame of
/// another kind, or one whose story runs on through other frames.
fn value_story(out: &mut Document, it: &Item, value: &str) -> StoryId {
    if let Some(frame) = it.text_frame() {
        if out.story(frame.story).is_some_and(|story| story.frames == [it.id]) && out.set_story_text(frame.story, value).is_ok() {
            return frame.story;
        }
        if let Some(story) = out.story_mut(frame.story) {
            story.frames.retain(|id| *id != it.id);
        }
    }
    let id = StoryId(out.alloc());
    let mut story = Story::with_text(id, value, ParaFormat::default());
    story.frames = vec![it.id];
    out.stories.insert(id, Arc::new(story));
    id
}

fn value_options(field: &FormField) -> TextFrameOptions {
    let vertical_justification = if field.multiline { VerticalJustification::Top } else { VerticalJustification::Center };
    TextFrameOptions { inset: [INSET; 4], vertical_justification, ..Default::default() }
}

/// Sets `story`, the value of a field whose text has `size` (0: the frame's own), at about the largest size up to that one
/// at which its frame has room for it.
fn fit(out: &mut Document, story: StoryId, size: f64, options: &ComposeOptions) {
    let set = |out: &mut Document, size: f64, leading: bool| {
        if let Some(story) = out.story_mut(story) {
            story.format_chars(0..story.text.len(), |run| {
                run.over.size = Some(size);
                if leading {
                    run.over.leading = Some(Leading::Auto);
                }
            });
        }
    };
    if size > 0.0 {
        set(out, size, false);
    }
    let mut composed = compose_story(out, story, options);
    let mut size = composed.styles.iter().map(|style| style.size).fold(size, f64::max);
    // The estimate can be too large, so each one that is stays behind the next by more.
    let (mut most, mut step) = (size, 0.9);
    while composed.is_overset() && size > SMALLEST {
        let Some(estimate) = out.story(story).and_then(|story| fitting_size(&composed, &story.text, size, most)) else { return };
        size = estimate.max(SMALLEST);
        set(out, size, true);
        if size <= SMALLEST {
            return;
        }
        composed = compose_story(out, story, options);
        most = size * step;
        step *= 0.8;
    }
}

/// The largest size up to `most` at which `text` should fit the frame that shows its start at `size` in `composed`: from the
/// width of the text there, and the lines each paragraph takes at another size. Where the frame shows nothing yet, a size at
/// which it has room for a line, to measure that. `None` without a frame.
fn fitting_size(composed: &ComposedStory, text: &str, size: f64, most: f64) -> Option<f64> {
    /// The height of a line for its size.
    const LINE: f64 = 1.2;
    /// The letters a line has no room for where the next word goes to the line below.
    const LOST: f64 = 3.0;
    let frame = composed.frames.first()?;
    let measure = frame.columns.first()?.width();
    let depth: f64 = frame.columns.iter().map(|column| column.height()).sum();
    let glyphs = || frame.lines.iter().flat_map(|line| &line.glyphs);
    let (width, bytes) = (glyphs().map(|glyph| glyph.adv).sum::<f64>(), glyphs().map(|glyph| glyph.len).sum::<usize>());
    if !(width > 0.0 && bytes > 0) {
        return Some(most.min(depth / (1.1 * LINE)));
    }
    let letter = width / bytes as f64 / size;
    let paragraphs: Vec<f64> = text.split('\n').map(|paragraph| paragraph.len() as f64).collect();
    let fits = |size: f64| {
        let in_line = measure / (letter * size);
        let lines = |letters: f64| if letters <= in_line { 1.0 } else { (letters / (in_line - LOST).max(1.0)).ceil() };
        let lines: f64 = paragraphs.iter().map(|letters| lines(*letters)).sum();
        lines * LINE * size <= depth || lines <= 1.0 && size <= depth
    };
    let (mut low, mut high) = (0.0, most);
    if fits(high) {
        return Some(high);
    }
    for _ in 0..12 {
        let middle = (low + high) / 2.0;
        if fits(middle) { low = middle } else { high = middle }
    }
    Some(low)
}

/// The check mark drawn over `it`, as the object `id`.
fn check_mark(it: &Item, id: ItemId) -> Item {
    let r = it.local_bounds();
    let at = |x: f64, y: f64| Point::new(r.x0 + r.width() * x, r.y0 + r.height() * y);
    let path = PathData::new(vec![SubPath::polyline(&[at(0.22, 0.48), at(0.42, 0.72), at(0.78, 0.24)], false)]);
    let mut mark = Item::new(id, it.layer, Shape::Path, path);
    let weight = (r.width().min(r.height()) * 0.12).max(0.8);
    mark.stroke = Stroke { swatch: BLACK.into(), weight, cap: Cap::Round, join: Join::Round, ..Default::default() };
    mark
}

#[cfg(test)]
mod tests {
    use designcraft_doc::build::NewDocument;
    use designcraft_doc::{SpreadRef, TextWrap, WrapMode};
    use designcraft_geom::{Affine, Rect, shapes};

    use super::*;

    /// Puts a field of `kind` with `value` on `spread`, in a frame that is `rect` and holds `content`.
    fn add(d: &mut Document, spread: SpreadRef, rect: Rect, content: Content, kind: FieldKind, value: &str, font_size: f64) -> ItemId {
        let (id, layer) = (ItemId(d.alloc()), d.default_layer());
        let mut it = Item::new(id, layer, Shape::Rectangle, shapes::rectangle(rect));
        it.content = content;
        let name = format!("Field {}", id.0);
        it.form_field = Some(FormField { kind, name, value: value.into(), options: Vec::new(), multiline: true, required: false, font_size });
        d.insert_item(spread, it, None).unwrap();
        id
    }

    /// What surrounds a check box reads from it is the same in the printed copy: its id, which pages and links name, its
    /// wrap, its transform and its effects. Only the field gives way to the mark.
    #[test]
    fn a_printed_check_box_is_the_object_it_is_on_the_page() {
        let mut d = Document::new(&NewDocument::default());
        let parts = |d: &mut Document| {
            let layer = d.default_layer();
            [20.0, 40.0].map(|x| Arc::new(Item::new(ItemId(d.alloc()), layer, Shape::Rectangle, shapes::rectangle(Rect::new(x, 20.0, 50.0, 50.0)))))
        };
        for spread in [SpreadRef::Doc(0), SpreadRef::Parent(0)] {
            for shape in [Shape::Rectangle, Shape::Group] {
                let pasted = Content::Group { items: parts(&mut d).to_vec() };
                for content in [Content::Unassigned, pasted] {
                    let id = add(&mut d, spread, Rect::new(20.0, 20.0, 60.0, 60.0), content, FieldKind::CheckBox, "On", 0.0);
                    let it = d.item_mut(id).unwrap();
                    (it.shape, it.opacity, it.xf) = (shape, 0.5, Affine::rotate(0.3));
                    it.wrap = TextWrap { mode: WrapMode::BoundingBox, ..Default::default() };
                    it.effects.drop_shadow.on = true;
                }
            }
        }
        let printed = with_printed_fields(&d).unwrap();
        assert_eq!(printed.placed_items().len(), d.placed_items().len(), "the mark is no object of the document");
        for (was, is) in d.placed_items().into_iter().zip(printed.placed_items()) {
            let mut is = is.clone();
            assert_eq!(is.mark.take().is_some(), was.form_field.is_some());
            is.form_field.clone_from(&was.form_field);
            assert!(is == *was, "{:?}", was.id);
        }
    }

    /// A value too long for its field is set smaller, not much smaller than it has to be and not below the smallest size.
    #[test]
    fn a_value_takes_about_the_largest_size_it_fits_at() {
        let words = "Ada Lovelace wrote the first program for the Analytical Engine. ";
        for (width, height) in [(200.0, 40.0), (60.0, 14.0), (150.0, 30.0), (40.0, 300.0)] {
            for value in ["Ada".into(), words.into(), words.repeat(8), words.replace(' ', "\n"), "長い値".repeat(20), words.repeat(4_000)] {
                for asked in [12.0, 40.0] {
                    let mut d = Document::new(&NewDocument::default());
                    let rect = Rect::new(20.0, 20.0, 20.0 + width, 20.0 + height);
                    let id = add(&mut d, SpreadRef::Doc(0), rect, Content::Unassigned, FieldKind::TextField, &value, asked);
                    let mut printed = with_printed_fields(&d).unwrap();
                    let story = printed.item(id).unwrap().text_frame().unwrap().story;
                    let composed = compose_story(&printed, story, &ComposeOptions::default());
                    let size = composed.styles[0].size;
                    let what = format!("{} bytes, {width} × {height}, {asked} pt: {size} pt", value.len());
                    assert!((SMALLEST..=asked).contains(&size), "{what}");
                    assert!(!composed.is_overset() || size == SMALLEST, "{what}: cut off");
                    if size < asked {
                        let larger = (size * 1.5).min(asked);
                        let story_mut = printed.story_mut(story).unwrap();
                        story_mut.format_chars(0..story_mut.text.len(), |run| run.over.size = Some(larger));
                        assert!(compose_story(&printed, story, &ComposeOptions::default()).is_overset(), "{what}: room for {larger} pt");
                    }
                }
            }
        }
    }
}
