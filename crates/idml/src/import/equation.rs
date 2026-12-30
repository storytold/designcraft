//! Equations: `MathObject` (InDesign 20 and later), a placed SVG marked as an equation, and MathML
//! tagged in the text.

use craft_idml::model::{Container, ContainerKind, ContentPart, Range as TextRange, TextNode};
use designcraft_color::swatch;
use designcraft_doc::{
    AnchorPosition, AnchoredObject, Asset, AssetData, AssetId, CharAttrs, CharFormat, Content, EquationSource, Graphic, Item, ItemId, OBJECT_MARK,
    ParaFormat, Shape,
};
use designcraft_geom::{Affine, PathData, Rect, shapes};

use super::{El, Importer, sniff_image, story::StoryBuilder, unescape_id};

/// Type size of an equation that states none.
const DEFAULT_SIZE: f64 = 12.0;
/// Longest MathML read out of tagged text.
const MAX_TAGGED: usize = 1 << 20;
/// Equations the import names one by one when they can't be read as they are.
const MAX_WARNINGS: usize = 20;
/// Stands for the equation in a story's nodes, holding its MathML. No parser reads an element of
/// this name, so a file has none.
pub(super) const TAGGED_EQUATION: &str = "#equation";

/// The equations of one story that can't be read as they are.
#[derive(Default)]
pub(super) struct EquationWarnings {
    /// The first [`MAX_WARNINGS`].
    named: Vec<String>,
    count: usize,
}

impl EquationWarnings {
    pub(super) fn into_lines(self) -> Vec<String> {
        let more = unnamed(self.count);
        self.named.into_iter().chain(more).collect()
    }
}

/// The line for the equations of `count` that weren't named.
fn unnamed(count: usize) -> Option<String> {
    let more = count.saturating_sub(MAX_WARNINGS);
    (more > 0).then(|| format!("{more} more equation(s) can't be read as they are"))
}

impl Importer<'_> {
    /// The drawing of `math`, a `MathObject`, spanning the frame `item`.
    // Out of line, as the item reader recurses (see `read_levels`).
    #[inline(never)]
    pub(super) fn math_object(&mut self, math: &El, item: &mut Item) {
        let source = self.equation_source(math);
        let who = math.get("Self").unwrap_or("(unnamed)").to_string();
        let frame = item.path.bounds().unwrap_or(Rect::ZERO);
        let (svg, height) = drawing(math.get("MathmlSvgData").unwrap_or_default());
        let typeset = self.describe_equation(&source, &who, item);
        let mut size = (frame.width(), frame.height());
        let data = svg.unwrap_or_else(|| match typeset {
            Some(t) => {
                size = t.size;
                t.svg
            }
            None => {
                self.warn_equation(format!("equation {who}: its drawing can't be read, so it doesn't show; its MathML is kept"));
                Vec::new()
            }
        });
        let source = EquationSource { drawing_height: height, ..source };
        let asset = self.equation_asset("equation.svg", data, source);
        item.content = Content::Graphic(equation_graphic(asset, size, (frame.x0, frame.y0)));
    }

    /// The equation `g`, a placed SVG, is marked as drawing.
    pub(super) fn marked_equation(&mut self, g: &El) -> Option<Box<EquationSource>> {
        let marked = g.local() == "SVG" && g.get("MathMLDescription").is_some_and(|m| !m.trim().is_empty());
        marked.then(|| Box::new(EquationSource { placed_svg: true, ..self.equation_source(g) }))
    }

    /// Alt text for a placed SVG that is an equation.
    #[inline(never)]
    pub(super) fn describe_marked(&mut self, item: &mut Item, who: &str) {
        let source = item.graphic().and_then(|g| self.assets.get(&g.asset)).and_then(|a| a.equation()).cloned();
        if let Some(source) = source {
            self.describe_equation(&source, who, item);
        }
    }

    fn equation_source(&mut self, e: &El) -> EquationSource {
        let swatch = e.prop("AppliedMathMLSwatch").filter(|s| !matches!(s.trim(), "" | "n" | "Nothing"));
        EquationSource {
            mathml: e.get("MathMLDescription").unwrap_or_default().to_string(),
            placed_svg: false,
            font_size: e.num("AppliedMathMLFontSize").filter(|v| *v > 0.0),
            rgb: e.prop("AppliedMathMLRgbColor").filter(|c| !c.trim().is_empty()),
            swatch: swatch.map(|s| self.swatch_ref(s.trim())).filter(|s| s != swatch::NONE),
            tint: e.num("TintValue"),
            drawing_height: None,
        }
    }

    /// Typesets an equation, and makes its LaTeX the alt text of an `item` that has none. An
    /// equation that can't be converted is reported: it shows, but can't be edited.
    fn describe_equation(&mut self, source: &EquationSource, who: &str, item: &mut Item) -> Option<super::TypesetEquation> {
        let typeset = self.typeset_math?;
        match typeset(&source.mathml, source.font_size.unwrap_or(DEFAULT_SIZE)) {
            Ok(t) => {
                if item.alt_text.is_empty() && !item.export_options.artifact {
                    item.alt_text.clone_from(&t.latex);
                }
                Some(t)
            }
            Err(why) => {
                self.warn_equation(format!("equation {who} can't be edited, only shown: {}", short(&why)));
                None
            }
        }
    }

    fn equation_asset(&mut self, name: &str, svg: Vec<u8>, equation: EquationSource) -> AssetId {
        let asset = Asset {
            id: AssetId(self.alloc()),
            name: name.into(),
            mime: "image/svg+xml".into(),
            data: AssetData::embedded(svg),
            equation: Some(Box::new(equation)),
            ..Default::default()
        };
        self.asset_index.insert_asset(&mut self.assets, asset)
    }

    /// Reads a tagged element that holds a `<math>` element, as text or as elements tagged with
    /// their MathML names, as an inline equation. False: it is ordinary text, still to be read.
    #[inline(never)]
    pub(super) fn tagged_equation(
        &mut self,
        container: &Container,
        b: &mut StoryBuilder,
        pf: &ParaFormat,
        pchars: &CharAttrs,
        cf: &CharFormat,
        brk: Option<&str>,
    ) -> bool {
        let Some(typeset) = self.typeset_math else { return false };
        let Some(mathml) = tagged_mathml(container) else { return false };
        if let Err(why) = typeset(&mathml, DEFAULT_SIZE) {
            // An element inside that holds the MathML too is read next, and says so itself.
            if holds_tagged_mathml(&container.children) {
                return false;
            }
            let who = container.self_id().unwrap_or("(unnamed)");
            self.warn_equation(format!("tagged MathML {who} stays text, not an equation: {}", short(&why)));
            return false;
        }
        // The paragraph and character ranges around the text still set the equation's format, and a
        // paragraph that ends inside the element still ends, at the kind of break its own range sets.
        let mut element = craft_xml::El::new(TAGGED_EQUATION);
        element.children.push(craft_xml::Node::Text(mathml));
        let Some(mut nodes) = in_place_of_text(&container.children, &mut vec![TextNode::Other(element)]) else { return false };
        nodes.extend(final_break(&container.children));
        self.walk_story_nodes(&nodes, b, pf, pchars, cf, brk);
        true
    }

    /// Adds the equation of a [`TAGGED_EQUATION`] element at the size of the text around it.
    #[inline(never)]
    pub(super) fn push_equation(&mut self, mathml: &str, b: &mut StoryBuilder, pf: &ParaFormat, cf: &CharFormat) {
        let (_, chars) = self.styles.resolve_para(pf);
        let size = self.styles.resolve_char(&chars, cf).size;
        let Some(Ok(t)) = self.typeset_math.map(|typeset| typeset(mathml, size)) else {
            return b.push_literal(mathml, cf);
        };
        let source = EquationSource { mathml: mathml.to_string(), font_size: Some(size), ..Default::default() };
        let asset = self.equation_asset("math.svg", t.svg, source);
        let Some(layer) = self.parent_layer.or_else(|| self.layers.first().map(|l| l.id)) else { return };
        let path: PathData = shapes::rectangle(Rect::new(0.0, 0.0, t.size.0, t.size.1));
        let mut item = Item::new(ItemId(self.alloc()), layer, Shape::Rectangle, path);
        item.name = "Math".into();
        item.alt_text = t.latex;
        item.content = Content::Graphic(equation_graphic(asset, t.size, (0.0, 0.0)));
        b.objects.push(AnchoredObject::new(item, AnchorPosition::default()));
        b.push(&OBJECT_MARK.to_string(), cf);
    }

    pub(super) fn warn_equation(&mut self, line: String) {
        self.equation_warnings += 1;
        self.story_equations.count += 1;
        if self.story_equations.count <= MAX_WARNINGS {
            self.story_equations.named.push(line.clone());
        }
        if self.equation_warnings <= MAX_WARNINGS {
            self.warnings.push(line);
        }
    }

    /// The equations [`Self::warn_equation`] did not name.
    pub(super) fn unnamed_equations(&self) -> Option<String> {
        unnamed(self.equation_warnings)
    }
}

fn equation_graphic(asset: AssetId, size: (f64, f64), at: (f64, f64)) -> Graphic {
    Graphic {
        transparency: Default::default(),
        layer_options: None,
        asset,
        size,
        xf: Affine::translate(at),
        auto_fit: Default::default(),
        fit_align: 4,
        crop: [0.0; 4],
        wrap: Default::default(),
        clip: None,
        fill: Default::default(),
        color: None,
    }
}

/// The SVG and height in `MathmlSvgData`, a JSON object; None for an SVG that isn't one.
fn drawing(json: &str) -> (Option<Vec<u8>>, Option<f64>) {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(json) else { return (None, None) };
    let svg = value.get("svg_str").and_then(|s| s.as_str()).map(|s| s.as_bytes().to_vec());
    let height = value.get("height").and_then(serde_json::Value::as_f64).filter(|h| h.is_finite());
    (svg.filter(|s| sniff_image(s).0 == Some("image/svg+xml")), height)
}

/// The start of a reason that may quote the file.
fn short(why: &str) -> String {
    why.chars().take(200).collect()
}

/// The `<math>` element a tagged element holds.
fn tagged_mathml(container: &Container) -> Option<String> {
    if tag_name(container) == "math" && container_has_elements(&container.children) {
        return element_of(container).map(|e| e.to_xml());
    }
    let mut text = String::new();
    if !written_text(&container.children, &mut text) {
        return None;
    }
    let text = text.trim();
    // `math`, with or without a prefix, is the first name and the last.
    let first = text.strip_prefix('<')?.split(|c: char| c.is_whitespace() || matches!(c, '>' | '/')).next()?;
    let last = text.strip_suffix('>')?.rsplit("</").next()?.trim_end();
    (local(first) == "math" && first == last).then(|| text.to_string())
}

/// Whether an element tagged inside `nodes` holds a `<math>` element of its own.
fn holds_tagged_mathml(nodes: &[TextNode]) -> bool {
    nodes.iter().any(|n| match n {
        TextNode::Paragraph(r) | TextNode::Character(r) => holds_tagged_mathml(&r.children),
        TextNode::Container(c) if c.kind() == ContainerKind::XMLElement => tagged_mathml(c).is_some() || holds_tagged_mathml(&c.children),
        _ => false,
    })
}

fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

fn tag_name(container: &Container) -> String {
    let tag = unescape_id(container.values.get("MarkupTag").unwrap_or_default());
    local(tag.strip_prefix("XMLTag/").unwrap_or(&tag)).to_string()
}

fn container_has_elements(nodes: &[TextNode]) -> bool {
    nodes.iter().any(|n| match n {
        TextNode::Paragraph(r) | TextNode::Character(r) => container_has_elements(&r.children),
        TextNode::Container(c) => c.kind() == ContainerKind::XMLElement,
        _ => false,
    })
}

/// Adds the text in `nodes` to `out`. False as soon as it can't be a written element: it doesn't
/// start with a tag, is too long, or has something in it that isn't text.
fn written_text(nodes: &[TextNode], out: &mut String) -> bool {
    nodes.iter().all(|n| match n {
        TextNode::Paragraph(r) | TextNode::Character(r) => written_text(&r.children, out),
        TextNode::Container(c) if c.kind() == ContainerKind::XMLElement => written_text(&c.children, out),
        TextNode::Content(parts) => {
            let read = push_parts(parts, out);
            // White space before the element goes now, so that the next text doesn't search it again.
            let blank = out.len() - out.trim_start().len();
            out.drain(..blank);
            read && out.len() <= MAX_TAGGED && (out.is_empty() || out.starts_with('<'))
        }
        TextNode::Break => {
            out.push('\n');
            true
        }
        TextNode::Other(e) => e.local().starts_with("XML"),
        _ => false,
    })
}

fn push_parts(parts: &[ContentPart], out: &mut String) -> bool {
    parts.iter().all(|p| match p {
        ContentPart::Text(t) => {
            // InDesign marks a tag's place with U+FEFF, and a forced line break is only layout.
            out.extend(t.chars().filter(|c| *c != '\u{FEFF}').map(|c| if matches!(c, '\u{2028}' | '\u{2029}') { '\n' } else { c }));
            true
        }
        _ => false,
    })
}

/// An element of MathML from the element tagged with its name.
fn element_of(container: &Container) -> Option<craft_xml::El> {
    let mut e = craft_xml::El::new(tag_name(container));
    add_children(&container.children, &mut e).then_some(e)
}

fn add_children(nodes: &[TextNode], e: &mut craft_xml::El) -> bool {
    nodes.iter().all(|n| match n {
        TextNode::Paragraph(r) | TextNode::Character(r) => add_children(&r.children, e),
        TextNode::Container(c) if c.kind() == ContainerKind::XMLElement => match element_of(c) {
            Some(child) => {
                e.children.push(craft_xml::Node::El(child));
                true
            }
            None => false,
        },
        TextNode::Content(parts) => {
            let mut text = String::new();
            let read = push_parts(parts, &mut text);
            e.children.push(craft_xml::Node::Text(text));
            read
        }
        TextNode::Break => true,
        TextNode::Other(o) => {
            if o.local() == "XMLAttribute"
                && let (Some(name), Some(value)) = (o.attr("Name"), o.attr("Value"))
                // A prefix would need its declaration, which the tags don't carry.
                && !name.contains(':')
            {
                e.attrs.push((name.to_string(), value.to_string()));
            }
            o.local().starts_with("XML")
        }
        _ => false,
    })
}

/// The end of a paragraph that is the last of the text in `nodes`, inside the ranges that format it.
fn final_break(nodes: &[TextNode]) -> Option<TextNode> {
    /// `Some(None)`: the last of the text is no break.
    fn last(nodes: &[TextNode]) -> Option<Option<TextNode>> {
        let within = |r: &TextRange, end: TextNode| TextRange { values: r.values.clone(), children: vec![end] };
        nodes.iter().rev().find_map(|n| match n {
            TextNode::Break => Some(Some(TextNode::Break)),
            TextNode::Content(_) => Some(None),
            TextNode::Paragraph(r) => last(&r.children).map(|end| end.map(|end| TextNode::Paragraph(within(r, end)))),
            TextNode::Character(r) => last(&r.children).map(|end| end.map(|end| TextNode::Character(within(r, end)))),
            TextNode::Container(c) => last(&c.children),
            _ => None,
        })
    }
    last(nodes).flatten()
}

/// `with` where the first text of `nodes` is, inside the ranges that format that text; the rest of
/// `nodes` is left out. White space before the equation counts only when there is no other text.
fn in_place_of_text(nodes: &[TextNode], with: &mut Vec<TextNode>) -> Option<Vec<TextNode>> {
    fn place(nodes: &[TextNode], with: &mut Vec<TextNode>, blank: bool) -> Option<Vec<TextNode>> {
        nodes.iter().find_map(|n| match n {
            TextNode::Content(parts) => (blank || !is_blank(parts)).then(|| std::mem::take(with)),
            TextNode::Paragraph(r) => {
                Some(vec![TextNode::Paragraph(TextRange { values: r.values.clone(), children: place(&r.children, with, blank)? })])
            }
            TextNode::Character(r) => {
                Some(vec![TextNode::Character(TextRange { values: r.values.clone(), children: place(&r.children, with, blank)? })])
            }
            TextNode::Container(c) => place(&c.children, with, blank),
            _ => None,
        })
    }
    place(nodes, with, false).or_else(|| place(nodes, with, true))
}

/// Whether [`written_text`] reads nothing but white space in `parts`.
fn is_blank(parts: &[ContentPart]) -> bool {
    let mut text = String::new();
    push_parts(parts, &mut text) && text.trim().is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// White space kept while it is read would be searched again for every fragment after it.
    #[test]
    fn white_space_before_the_element_is_not_gathered() {
        let content = |s: &str| TextNode::Content(vec![ContentPart::Text(s.into())]);
        let mut out = String::new();
        assert!(written_text(&[content(" "), content("\t "), content("\n")], &mut out));
        assert_eq!(out, "");
        assert!(written_text(&[content(" <math>"), content(" "), content("</math>")], &mut out));
        assert_eq!(out, "<math> </math>");
        assert!(!written_text(&[content(" "), content("prose")], &mut String::new()));
    }
}
