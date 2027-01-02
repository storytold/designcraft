use super::chapters::toc_entries;
use super::css::stylesheet_with;
use super::markup::{language_tag, xml_attr, xml_text};
use super::story_writer::StoryWriter;
use super::*;

/// Reading order of document content: (page, y, x) of each story's first frame and of graphics.
#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    Story(StoryId),
    Image(ItemId),
}

pub fn reading_order(doc: &Document) -> Vec<Block> {
    // Articles, when there are any to export, decide the order (and what's included).
    if doc.articles.iter().any(|a| a.export) {
        let hidden_layers: Vec<_> = doc.layers.iter().filter(|l| !l.visible).map(|l| l.id).collect();
        let mut out = Vec::new();
        let mut seen = Vec::new();
        for a in doc.articles.iter().filter(|a| a.export) {
            for id in &a.items {
                let Some(top) = doc.item(*id) else { continue };
                // A hidden item or group hides everything in it. The layer that counts is the
                // top-level item's: pages draw a group's members on the group's layer.
                // Nothing on a hidden spread is exported.
                if doc.find(*id).is_some_and(|loc| {
                    doc.spread(loc.spread).is_some_and(|sp| sp.hidden)
                        || (1..=loc.path.len()).any(|n| {
                            doc.item_at(&designcraft_doc::ItemLoc { spread: loc.spread, path: loc.path[..n].to_vec() })
                                .is_some_and(|g| g.hidden || n == 1 && hidden_layers.contains(&g.layer))
                        })
                }) {
                    continue;
                }
                let mut push = |it: &Item| match &it.content {
                    Content::Text(tf) if !seen.contains(&tf.story) => {
                        seen.push(tf.story);
                        out.push(Block::Story(tf.story));
                    }
                    Content::Graphic(_) => out.push(Block::Image(it.id)),
                    _ => {}
                };
                // Hidden items (with everything in them) aren't on the page.
                let mut stack = vec![top];
                while let Some(it) = stack.pop() {
                    if it.hidden {
                        continue;
                    }
                    push(it);
                    stack.extend(it.children().iter().rev().map(|c| &**c));
                }
            }
        }
        return out;
    }
    let hidden_layers: Vec<_> = doc.layers.iter().filter(|l| !l.visible).map(|l| l.id).collect();
    let shown = shown_items(doc, &hidden_layers);
    let mut keyed: Vec<((usize, i64, i64), Block)> = Vec::new();
    let mut seen_stories = Vec::new();
    for (si, sp) in doc.spreads.iter().enumerate().filter(|(_, sp)| !sp.hidden) {
        let first = doc.first_page_of_spread(si);
        for top in &sp.items {
            // Preserve traversal order while carrying each group's transform to spread space.
            // The iterator stack grows with nesting depth, without repeated document lookups.
            let mut stack = vec![(std::slice::from_ref(top).iter(), Affine::IDENTITY)];
            while let Some((items, parent)) = stack.last_mut() {
                let Some(it) = items.next() else {
                    stack.pop();
                    continue;
                };
                let xf = *parent * it.xf;
                // Hidden items, and top-level items on hidden layers (with everything in them), aren't on the page.
                if it.hidden || stack.len() == 1 && hidden_layers.contains(&it.layer) {
                    continue;
                }
                let children = it.children();
                if !children.is_empty() {
                    stack.push((children.iter(), xf));
                }
                let block = match &it.content {
                    Content::Text(tf) => {
                        let Some(story) = doc.story(tf.story) else { continue };
                        // A story is placed where its first frame on the page is: a story is left out
                        // only when every frame of it is hidden, and a hidden first frame does not hide
                        // the rest of the thread.
                        if story.frames.iter().find(|f| shown.contains(f)) != Some(&it.id)
                            || seen_stories.contains(&tf.story)
                            || story.text.trim().is_empty()
                        {
                            continue;
                        }
                        seen_stories.push(tf.story);
                        Block::Story(tf.story)
                    }
                    Content::Graphic(_) => Block::Image(it.id),
                    _ => continue,
                };
                // Transform the path once: rotating a local axis-aligned box again would
                // enlarge it and give a different top-left from the actual spread geometry.
                let b = it.path.transformed(xf).bounds().unwrap_or(Rect::ZERO);
                let page = first + sp.page_at_x(b.center().x).unwrap_or(0);
                let key = (page, (b.y0 * 10.0) as i64, (b.x0 * 10.0) as i64);
                keyed.push((key, block));
            }
        }
    }
    let _ = SpreadRef::Doc(0);
    keyed.sort_by_key(|(k, _)| *k);
    keyed.into_iter().map(|(_, b)| b).collect()
}

/// The items the exported pages show: not hidden themselves, in a hidden group, (top level) on a hidden layer, or on a
/// hidden spread.
fn shown_items(doc: &Document, hidden_layers: &[designcraft_doc::LayerId]) -> std::collections::HashSet<ItemId> {
    let mut shown = std::collections::HashSet::new();
    for sp in doc.spreads.iter().filter(|sp| !sp.hidden) {
        let mut stack: Vec<(&Item, bool)> = sp.items.iter().map(|i| (&**i, true)).collect();
        while let Some((it, top)) = stack.pop() {
            if it.hidden || top && hidden_layers.contains(&it.layer) {
                continue;
            }
            shown.insert(it.id);
            stack.extend(it.children().iter().map(|c| (&**c, false)));
        }
    }
    shown
}

/// Package path of an asset: `{dir}/{name}-{id}.{ext}`, the name from its original file name
/// (lowercase ASCII, so the package stays readable) and the id keeping two assets of the same
/// name apart.
pub(crate) fn asset_path(dir: &str, a: &designcraft_doc::Asset, mime: &str) -> String {
    let stem = a.name.rsplit(['/', '\\']).next().unwrap_or("");
    let stem = stem.rsplit_once('.').map_or(stem, |(s, _)| s);
    let name: String = stem.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    let name: String = name.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-").chars().take(40).collect();
    let ext = ext(mime).unwrap_or("bin");
    if name.is_empty() { format!("{dir}/{}.{ext}", a.id.0) } else { format!("{dir}/{name}-{}.{ext}", a.id.0) }
}

/// Whether a picture of type `mime` goes into HTML and EPUB as it is: the image types browsers show
/// and EPUB readers must. [`export_html`] and [`export_epub`] leave out pictures of other types, so
/// the caller converts them first, or says that they are missing.
pub fn is_web_image(mime: &str) -> bool {
    mime.starts_with("image/") && ext(mime).is_some()
}

/// File extension of the types the exports write; `None` for the others.
fn ext(mime: &str) -> Option<&'static str> {
    Some(match mime {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/svg+xml" => "svg",
        "video/mp4" => "mp4",
        "video/quicktime" => "mov",
        "video/webm" => "webm",
        "video/ogg" => "ogv",
        "audio/mpeg" => "mp3",
        "audio/mp4" => "m4a",
        "audio/wav" => "wav",
        "audio/ogg" => "ogg",
        "audio/aac" => "aac",
        _ => return None,
    })
}

/// The document content as HTML, with the files it names.
pub(crate) struct Body<'a> {
    pub(crate) html: String,
    /// Images, video and sound by package name: (media type, bytes).
    pub(crate) images: BTreeMap<String, (&'a str, &'a [u8])>,
    /// Table of contents: (element id, label, level).
    pub(crate) toc: Vec<(String, String, u8)>,
    /// Asset names of the images written without alt text.
    no_alt: Vec<String>,
}

/// Pre-order index of items on all spreads, built only when `order` contains top-level images.
fn item_index<'a>(doc: &'a Document, order: &[Block]) -> std::collections::HashMap<ItemId, &'a Item> {
    let mut items = std::collections::HashMap::new();
    if order.iter().any(|b| matches!(b, Block::Image(_))) {
        for sp in doc.spreads.iter().map(|s| &**s).chain(doc.parents.iter().map(|s| &**s)) {
            for it in &sp.items {
                it.walk(&mut |i| {
                    items.entry(i.id).or_insert(i);
                });
            }
        }
    }
    items
}

/// The content in reading order as HTML sections and figures; `img_src` names each image
/// (a package path, or a data URI for single-file HTML).
pub(crate) fn body_html<'a>(doc: &'a Document, epub: bool, split: Option<&EpubSplit>, img_src: &dyn Fn(&str, &str, &[u8]) -> String) -> Body<'a> {
    let order = reading_order(doc);
    let mut writer = StoryWriter::new(doc, epub, Some(img_src));
    if let Some(split) = split {
        writer.split = split.clone();
    }
    let mut body = String::new();
    let mut toc = toc_entries(doc, &order);
    // `Document::item` searches every spread: one pre-order index for all the placed graphics.
    let items = item_index(doc, &order);
    for (k, b) in order.iter().enumerate() {
        match b {
            // The endnote frame's text is generated from the endnotes, which end the body as a
            // linked section instead.
            Block::Story(sid) if doc.endnote_story == Some(*sid) => {}
            Block::Story(sid) => {
                let anchor = format!("s{k}");
                let _ = write!(body, "<section id=\"{anchor}\">\n{}</section>\n", writer.story(*sid, epub.then_some(anchor.as_str())));
            }
            Block::Image(iid) => {
                let Some(&it) = items.get(iid) else { continue };
                let Some((markup, media)) = writer.graphic(it) else { continue };
                if media {
                    let _ = writeln!(body, "<figure>{markup}</figure>");
                    continue;
                }
                // Object Export Options: alignment and a page break before.
                let eo = &it.export_options;
                let mut css = String::new();
                if matches!(eo.align.as_str(), "left" | "center" | "right") {
                    css.push_str(&format!("text-align:{};", eo.align));
                }
                if eo.page_break_before {
                    css.push_str("page-break-before:always;break-before:page;");
                }
                let style = if css.is_empty() { String::new() } else { format!(" style=\"{}\"", xml_attr(&css)) };
                let _ = writeln!(body, "<figure{style}>{markup}</figure>");
            }
        }
    }
    let endnotes = writer.endnotes_section();
    if !endnotes.is_empty() {
        let heading = &doc.endnote_options.heading;
        if !heading.trim().is_empty() {
            toc.push(("endnotes".into(), heading.clone(), 1));
        }
        body.push_str(&endnotes);
    }
    Body { html: body, images: writer.images, toc, no_alt: writer.no_alt }
}

/// Assets that HTML and reflowable EPUB export will read: placed graphics in reading order,
/// anchored graphics in exported stories (including visible tables, footnotes and endnotes),
/// and their media posters.
pub fn used_assets(doc: &Document) -> std::collections::BTreeSet<designcraft_doc::AssetId> {
    let order = reading_order(doc);
    let items = item_index(doc, &order);
    let mut out = std::collections::BTreeSet::new();
    for b in &order {
        match b {
            Block::Story(sid) if doc.endnote_story == Some(*sid) => {}
            Block::Story(sid) => {
                if let Some(st) = doc.story(*sid) {
                    super::story_writer::collect_story_assets(doc, st, 0, &mut out);
                }
            }
            Block::Image(iid) => {
                if let Some(&it) = items.get(iid) {
                    super::story_writer::collect_graphic_assets(doc, it, &mut out);
                }
            }
        }
    }
    out
}

/// Placed and anchored images (not video or sound) without alt text, by asset name: they are exported as
/// decorative (`alt=""`), which an export can report.
pub fn images_without_alt(doc: &Document) -> Vec<String> {
    body_html(doc, true, None, &|name, _, _| name.to_string()).no_alt
}

/// Options for [`export_html`].
#[derive(Clone, Debug, Default)]
pub struct HtmlOptions {
    pub title: Option<String>,
    pub language: Option<String>,
    /// Generic CSS family per font family (see [`EpubOptions::generic_families`]).
    pub generic_families: BTreeMap<String, String>,
}

/// Bytes of data URIs one HTML export may write (a document can place one large asset many times).
const MAX_DATA_URI_BYTES: usize = 512 * 1024 * 1024;

/// File › Export › HTML: one self-contained page (styles inline, images as data URIs) with the
/// document's stories and graphics in reading order.
pub fn export_html(doc: &Document, opts: &HtmlOptions) -> String {
    let title = opts.title.clone().unwrap_or_else(|| doc.metadata_title().to_string());
    let language = opts.language.as_deref().unwrap_or("en");
    let lang = language_tag(language);
    // Each placement embeds its own copy of the asset; past the budget a placement gets no source.
    let spent = std::cell::Cell::new(0usize);
    let body = body_html(doc, false, None, &|_, mime, data| {
        let n = data.len().div_ceil(3).saturating_mul(4).saturating_add(mime.len() + 13);
        if n > MAX_DATA_URI_BYTES - spent.get() {
            return String::new();
        }
        spent.set(spent.get() + n);
        format!("data:{mime};base64,{}", base64(data))
    })
    .html;
    format!(
        "<!DOCTYPE html>\n<html lang=\"{lang}\">\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<meta name=\"generator\" content=\"DesignCraft\">\n<title>{}</title>\n<style>\nbody {{ max-width: 40em; margin: 2em auto; padding: 0 1em; }}\nfigure {{ margin: 1em 0; }} figure img {{ max-width: 100%; height: auto; }}\n{}</style>\n</head>\n<body>\n{body}</body>\n</html>\n",
        xml_text(&title),
        stylesheet_with(doc, &opts.generic_families, &[])
    )
}

pub(crate) use craft_mime::transfer::base64;
