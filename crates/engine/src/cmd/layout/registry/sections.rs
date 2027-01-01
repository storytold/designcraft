//! Numbering, sections and chapters.

use super::super::sections::{ChapterEdit, SectionEdit, chapter_numbering};
use super::super::{CommandSpec, Result, Value, cmd, has_doc, json, ok};

pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "layout.section",
            "Numbering & Section Options…",
            ["Layout"],
            None,
            "{page (1-based; starts a section there), startNumber?: n (1–99999)|null (continue), style?: arabic|upperRoman|lowerRoman|upperLetters|lowerLetters|arabicLeadingZero|arabicThreeDigits|arabicFourDigits|kanji, prefix? (up to 8 characters; no + or comma), includePrefix?, marker?, remove?: bool}",
            has_doc,
            |s, p| {
                let edit = SectionEdit::parse("layout.section", s, p)?;
                s.edit(|d, _| {
                    edit.apply(d);
                    Ok(json!({"names": (0..d.page_count()).map(|i| d.page_name(i)).collect::<Vec<_>>()}))
                })
            }
        ),
        cmd!(
            "layout.chapterNumbering",
            "Document Chapter Numbering",
            [],
            None,
            "{style?: arabic|upperRoman|lowerRoman|upperLetters|lowerLetters|arabicLeadingZero|arabicThreeDigits|arabicFourDigits, start?: n (Start Chapter Numbering at), source?: automatic|userDefined|sameAsPrevious} → {chapterNumber, label, style, source, book: the open book holding the document, or null}; no parameters reports the setting",
            has_doc,
            |s, p| {
                if p.as_object().is_none_or(|o| o.is_empty()) {
                    return chapter_numbering(s);
                }
                let edit = ChapterEdit::parse("layout.chapterNumbering", p)?;
                s.edit(|d, _| {
                    edit.apply(d);
                    ok()
                })?;
                chapter_numbering(s)
            }
        ),
        cmd!(
            on_document_change(numbering_noop) "layout.numberingOptions",
            "Apply Numbering & Section Options",
            [],
            None,
            "{page, …the settings as layout.section, chapter?: {…the settings as layout.chapterNumbering}} — the section and the document's chapter numbering in one undo step; if either is refused nothing changes",
            has_doc,
            |s, p| {
                // Re-parse after the original lifecycle prelude; never reuse a preflight plan.
                let (section, chapter) = numbering_edit(s, p)?;
                let current = &s.doc()?.doc;
                if numbering_is_unchanged(current, &section, chapter.as_ref()) {
                    return Ok(numbering_result(current));
                }
                s.edit(|d, _| {
                    section.apply(d);
                    if let Some(chapter) = &chapter {
                        chapter.apply(d);
                    }
                    Ok(numbering_result(d))
                })
            }
        ),
    ]
}

fn numbering_edit(s: &crate::Session, p: &Value) -> Result<(SectionEdit, Option<ChapterEdit>)> {
    let section = SectionEdit::parse("layout.numberingOptions", s, p)?;
    let chapter = match p.get("chapter") {
        Some(c) => Some(ChapterEdit::parse("layout.numberingOptions", c)?),
        None => None,
    };
    Ok((section, chapter))
}

fn numbering_is_unchanged(d: &designcraft_doc::Document, section: &SectionEdit, chapter: Option<&ChapterEdit>) -> bool {
    section.planned_sections(&d.sections) == d.sections && chapter.is_none_or(|chapter| !chapter.changes(d))
}

fn numbering_result(d: &designcraft_doc::Document) -> Value {
    json!({"names": (0..d.page_count()).map(|i| d.page_name(i)).collect::<Vec<_>>(), "chapter": d.chapter_label()})
}

/// Pure, validated no-op probe. Errors and real changes MUST use the original execution path.
fn numbering_noop(s: &crate::Session, p: &Value) -> Option<Value> {
    let (section, chapter) = numbering_edit(s, p).ok()?;
    let d = &s.doc().ok()?.doc;
    numbering_is_unchanged(d, &section, chapter.as_ref()).then(|| numbering_result(d))
}
