//! What a print shows of form fields. Paper takes no input, and a print system may draw no field whose
//! appearance a PDF reader has to make, so a print job holds none.

use std::collections::HashMap;
use std::sync::Arc;

use designcraft_color::swatch::BLACK;
use designcraft_compose::Cache;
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
/// looks as the field does on the page: the frame with what is in it, and the check mark of a check box that is
/// on. A frame with nothing in it shows the field's value, in the frame's text formatting and the field's size, or
/// smaller where that doesn't fit. `None` when the document has no field.
pub fn with_printed_fields(doc: &Document) -> Option<Document> {
    let mut fields: Vec<&Item> = doc.placed_items().into_iter().filter(|it| it.form_field.is_some()).collect();
    if fields.is_empty() {
        return None;
    }
    // A parent page laid among the pages to print holds the same items as the parent.
    fields.sort_by_key(|it| it.id);
    fields.dedup_by_key(|it| it.id);
    let mut out = doc.clone();
    let mut marks: HashMap<ItemId, [ItemId; 2]> = HashMap::new();
    let mut values: HashMap<ItemId, StoryId> = HashMap::new();
    for it in fields {
        let Some(field) = &it.form_field else { continue };
        if field.is_checked() {
            marks.insert(it.id, [ItemId(out.alloc()), ItemId(out.alloc())]);
        } else if let Some(value) = shown_value(doc, it, field) {
            let story = value_story(&mut out, it, &value);
            fit(&mut out, story, field.font_size);
            values.insert(it.id, story);
        }
    }
    out.update_placed_items(
        |it| it.form_field.is_some(),
        |it| {
            let field = it.form_field.take();
            // The actions of a field go with it, as with Convert to Object.
            it.button = None;
            if let Some(&ids) = marks.get(&it.id) {
                add_mark(it, ids);
            } else if let (Some(&story), Some(field)) = (values.get(&it.id), field) {
                match &mut it.content {
                    Content::Text(frame) => frame.story = story,
                    content => *content = Content::Text(TextFrame { story, options: value_options(&field) }),
                }
            }
        },
    );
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
        .collect();
    (empty && !text.trim().is_empty()).then_some(text)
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

/// Sets `story`, the value of a field whose text has `size` (0: the frame's own), at the largest size up to that one at
/// which its frame has room for it.
fn fit(out: &mut Document, story: StoryId, size: f64) {
    const STEP: f64 = 0.8;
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
    let cache = Cache::new();
    let mut composed = cache.get(out, story, None);
    let mut size = composed.styles.iter().map(|style| style.size).fold(size, f64::max);
    while composed.is_overset() && size > SMALLEST {
        size = (size * STEP).max(SMALLEST);
        set(out, size, true);
        composed = cache.get(out, story, None);
    }
}

/// Draws a check mark over `it`, with `ids` for the objects that takes.
fn add_mark(it: &mut Item, [mark, group]: [ItemId; 2]) {
    let r = it.local_bounds();
    let at = |x: f64, y: f64| Point::new(r.x0 + r.width() * x, r.y0 + r.height() * y);
    let path = PathData::new(vec![SubPath::polyline(&[at(0.22, 0.48), at(0.42, 0.72), at(0.78, 0.24)], false)]);
    let mut mark = Item::new(mark, it.layer, Shape::Path, path);
    let weight = (r.width().min(r.height()) * 0.12).max(0.8);
    mark.stroke = Stroke { swatch: BLACK.into(), weight, cap: Cap::Round, join: Join::Round, ..Default::default() };
    match &mut it.content {
        Content::Unassigned => it.content = Content::Group { items: vec![Arc::new(mark)] },
        Content::Group { items } if it.states.is_empty() => items.push(Arc::new(mark)),
        // Text, a graphic and the states of an object have no room for another object: the two become a group.
        _ => {
            mark.xf = it.xf;
            (mark.opacity, mark.blend) = (it.opacity, it.blend);
            (mark.hidden, mark.nonprinting) = (it.hidden, it.nonprinting);
            let mut both = Item::new(group, it.layer, Shape::Group, PathData::default());
            (both.hidden, both.nonprinting) = (it.hidden, it.nonprinting);
            let field = std::mem::replace(it, both);
            it.content = Content::Group { items: vec![Arc::new(field), Arc::new(mark)] };
        }
    }
}
