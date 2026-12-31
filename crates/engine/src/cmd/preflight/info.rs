//! What each kind of issue means: its name, why it is reported and how to fix it. The Preflight
//! panel, `preflight.info` and the reports all read [`INFO`].

use serde_json::{Value, json};

use super::Issue;
use crate::preflight_profile::GROUPS;

/// A kind of issue, in English.
#[derive(Debug, PartialEq, Eq)]
pub struct Info {
    pub kind: &'static str,
    pub label: &'static str,
    pub why: &'static str,
    pub fix: &'static [&'static str],
    /// The cause is usually a style or swatch that many objects share.
    pub from_style: bool,
}

/// The last step for a kind that is [`Info::from_style`].
const FIX_THE_STYLE: &str = "Fix the style or swatch, not each object.";
/// The step after it for a document of the open book.
const FIX_THE_STYLE_SOURCE: &str = "Change it in the style source document, then synchronize the book.";

const fn info(kind: &'static str, label: &'static str, why: &'static str, fix: &'static [&'static str]) -> Info {
    Info { kind, label, why, fix, from_style: false }
}

impl Info {
    const fn styled(self) -> Self {
        Info { from_style: true, ..self }
    }

    /// How to fix it, a step per entry. `in_book`: the document belongs to the open book.
    pub fn steps(&self, in_book: bool) -> Vec<&'static str> {
        let mut out = self.fix.to_vec();
        if self.from_style {
            out.push(FIX_THE_STYLE);
            if in_book {
                out.push(FIX_THE_STYLE_SOURCE);
            }
        }
        out
    }

    pub(super) fn json(&self, in_book: bool) -> Value {
        json!({"kind": self.kind, "label": self.label, "why": self.why, "fix": self.steps(in_book), "fromStyle": self.from_style})
    }
}

/// An entry for every kind of the rule table (`preflight_profile::RULES`).
pub static INFO: [Info; 27] = [
    info(
        "missingLink",
        "Missing link",
        "The placed file is not where the document last found it. The page shows a preview at most, so the output can have a coarse image or none.",
        &["Relink it to the file in the Links panel.", "Or put the file back in its old place."],
    ),
    info(
        "modifiedLink",
        "Modified link",
        "The placed file changed after it was placed, so the page may not show what the output will have.",
        &["Update the link in the Links panel, then check the page."],
    ),
    info(
        "rgbColor",
        "RGB swatch",
        "The document is for print and this swatch is mixed from red, green and blue. It is converted to process inks on output, and the result can look different.",
        &["Edit the swatch and set its color mode to CMYK, or use a spot color."],
    )
    .styled(),
    info(
        "whiteOverprint",
        "White overprint",
        "White or [Paper] puts no ink on the page. Set to overprint, it leaves the colors under it as they are, so the object disappears in print.",
        &["Turn off its overprint setting in the Attributes panel, or in the ruby or kenten settings of the text.", "Or give it a color that prints."],
    )
    .styled(),
    info(
        "blendSpace",
        "Transparency blend space",
        "Transparent objects are blended in a color space the profile does not allow, which can shift the colors where they overlap.",
        &["Choose the required space in Edit › Transparency Blend Space."],
    ),
    info(
        "duplicateSpot",
        "Duplicate spot ink",
        "Two spot inks look the same but have different names, so each one gets a printing plate of its own.",
        &["Use one of the two swatches everywhere and delete the other.", "Or make one an alias of the other in the Ink Manager."],
    ),
    info(
        "inkLimit",
        "Total ink over the limit",
        "The inks printed on top of each other add up to more than the paper takes. Too much ink dries slowly and can smear or show through.",
        &["Use lighter mixes, or replace dark mixes of cyan, magenta and yellow with black.", "Reduce the ink in placed images in an image editor."],
    ),
    info(
        "registrationUsed",
        "[Registration] in use",
        "[Registration] prints at full strength on every plate. On an object of the page it uses far too much ink, and any plate that is slightly off shows as colored edges.",
        &["Use a process or spot color, such as [Black].", "Keep [Registration] for printer's marks."],
    ),
    info(
        "lowResolution",
        "Low resolution",
        "At the size it is placed, the image has fewer pixels per inch than the profile asks for, so it can look soft or blocky in print.",
        &["Place a version of the image with more pixels.", "Or make the image smaller on the page."],
    ),
    info(
        "highResolution",
        "High resolution",
        "At the size it is placed, the image has more pixels per inch than the profile allows. They make the file larger without a visible gain.",
        &["Place a version of the image with fewer pixels.", "Or downsample images when you export the PDF."],
    ),
    info(
        "unsupportedGraphicLayers",
        "Graphic layer visibility",
        "Layers of a placed file were shown or hidden for this document, and not every output follows that choice.",
        &["Check the graphic in the output.", "Or save the layers as wanted in the file itself, and place it again."],
    ),
    info(
        "thinStroke",
        "Thin stroke",
        "The stroke is thinner than the profile allows. Very thin lines can break up or vanish in print.",
        &["Make the stroke heavier in the Stroke panel.", "Undo any scaling that made it thinner."],
    ),
    info(
        "missingFont",
        "Missing font",
        "The text uses a font that is not installed. It is set in another font, so its look and its line breaks can change.",
        &["Install the font.", "Or replace it everywhere with Type › Find/Replace Font."],
    ),
    info(
        "missingFontStyle",
        "Missing font style",
        "The font is installed, but not the style the text asks for. Another style stands in for it.",
        &["Install the style.", "Or replace it everywhere with Type › Find/Replace Font."],
    )
    .styled(),
    info(
        "overset",
        "Overset text",
        "The text does not fit its frames. The part that is left over is not in the output.",
        &["Make the frame larger, or thread it to another frame.", "Or shorten the text, or set it smaller."],
    ),
    info(
        "unplacedStory",
        "Text without a frame",
        "The document holds a text that no frame shows, so none of it is in the output.",
        &["Place the text in a frame.", "Or leave it, when it is not meant to be printed."],
    ),
    info(
        "missingGlyphs",
        "Missing glyphs",
        "The font has no shape for some characters, so an empty box is printed for each of them.",
        &["Set those characters in a font that has them.", "Or turn on Draw Missing Glyphs from Fallback Fonts in Preferences › Composition."],
    ),
    info(
        "emptyText",
        "Empty text frame",
        "The text frame has no text. It is often left over from an edit, or still waits for its text.",
        &["Delete the frame, or fill it."],
    ),
    info(
        "hyphenationUnavailable",
        "Hyphenation not available",
        "The text is set to be hyphenated in a language there are no hyphenation patterns for, so its words are not divided.",
        &["Check the language of the text in the Character panel.", "Or turn hyphenation off for it."],
    )
    .styled(),
    info(
        "unsupportedTypography",
        "Setting not applied",
        "The text has a typographic setting that DesignCraft keeps but does not apply, so it can look different from the application that made it.",
        &["Check the text on the page.", "Choose a setting that is supported."],
    )
    .styled(),
    info(
        "rubyKentenExport",
        "Ruby or kenten in exports",
        "Some export formats leave out ruby and kenten, or change them.",
        &["Export as PDF to keep them.", "For the other formats, write the readings into the text."],
    ),
    info(
        "unresolvedCrossRef",
        "Unresolved cross-reference",
        "The text a cross-reference points to is no longer in the document, so its page number or text can be wrong.",
        &["Give it a new destination in Type › Hyperlinks & Cross-References.", "Or delete it."],
    ),
    info(
        "pageSize",
        "Page size",
        "The page does not have a size or orientation that the profile allows.",
        &["Change the page with the Page tool, or all pages in File › Document Setup."],
    ),
    info(
        "pageCount",
        "Page count",
        "The number of pages is not one the profile allows.",
        &["Add or delete pages in the Pages panel."],
    ),
    info(
        "blankPage",
        "Blank page",
        "Nothing is on the page, not even an object from its parent page.",
        &["Delete the page if it is not needed.", "Or leave it, when it is meant to be blank."],
    ),
    info(
        "bleed",
        "Bleed",
        "The bleed is narrower than the profile asks for. Color that runs to the page edge can then leave a white line where the paper is cut.",
        &["Set the bleed in File › Document Setup.", "Extend objects at the page edge to the new bleed."],
    ),
    info(
        "slug",
        "Slug",
        "The slug area is narrower than the profile asks for, so the notes for the printer may not fit.",
        &["Set the slug in File › Document Setup."],
    ),
];

/// The entry for `kind`.
pub fn info_of(kind: &str) -> Option<&'static Info> {
    INFO.iter().find(|i| i.kind == kind)
}

/// The name of `kind`; the kind itself when it has no entry.
pub fn label_of(kind: &'static str) -> &'static str {
    info_of(kind).map_or(kind, |i| i.label)
}

/// The issues of one kind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Kind {
    pub kind: &'static str,
    /// Places in the list that was grouped: errors before warnings, then by page (those of no
    /// page last), then by message.
    pub rows: Vec<usize>,
}

/// The issues of one category.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Category {
    pub label: &'static str,
    /// The kind with the most issues first, then by name.
    pub kinds: Vec<Kind>,
}

impl Category {
    pub fn count(&self) -> usize {
        self.kinds.iter().map(|k| k.rows.len()).sum()
    }
}

/// `issues` by category (in the order of [`GROUPS`]) and kind. Categories and kinds without issues
/// are left out.
pub fn grouped(issues: &[Issue]) -> Vec<Category> {
    let mut out: Vec<Category> = GROUPS.iter().map(|(label, _)| Category { label, kinds: Vec::new() }).collect();
    for (i, issue) in issues.iter().enumerate() {
        let Some(at) = GROUPS.iter().position(|(_, ids)| ids.iter().any(|c| c.id() == issue.category)) else { continue };
        let Some(category) = out.get_mut(at) else { continue };
        match category.kinds.iter_mut().find(|k| k.kind == issue.kind) {
            Some(k) => k.rows.push(i),
            None => category.kinds.push(Kind { kind: issue.kind, rows: vec![i] }),
        }
    }
    out.retain(|c| !c.kinds.is_empty());
    for category in &mut out {
        for k in &mut category.kinds {
            k.rows.sort_by_key(|i| issues.get(*i).map(|x| (!x.is_error(), x.page.is_none(), x.page, x.message.as_str(), x.item)));
        }
        category.kinds.sort_by_key(|k| (std::cmp::Reverse(k.rows.len()), label_of(k.kind)));
    }
    out
}
