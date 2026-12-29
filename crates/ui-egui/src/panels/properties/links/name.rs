//! A link's name in the Links panel: a placed PDF says which of its pages it shows.

use serde_json::Value;

/// The name of the link in `row` (`links.list`), a placed PDF's page after it: `report.pdf : 3`.
pub(super) fn link_name(row: &Value) -> String {
    let name = file_name(row);
    pdf_page(row).map_or_else(|| name.to_owned(), |page| format!("{name} : {page}"))
}

/// [`link_name`], cut to what `fits`: the file name gives way and the PDF's page stays, in a narrow panel alone.
pub(super) fn cut_link_name(row: &Value, fits: impl Fn(&str) -> bool) -> String {
    let whole = link_name(row);
    let Some(page) = pdf_page(row).filter(|_| !fits(&whole)) else { return whole };
    let name = file_name(row);
    let cut = |end: usize| format!("{}… : {page}", name[..end].trim_end());
    let ends: Vec<usize> = name.char_indices().map(|(end, _)| end).collect();
    let kept = ends.partition_point(|end| fits(&cut(*end)));
    kept.checked_sub(1).and_then(|last| ends.get(last)).map_or_else(|| page.to_string(), |end| cut(*end))
}

fn file_name(row: &Value) -> &str {
    row["name"].as_str().unwrap_or("")
}

fn pdf_page(row: &Value) -> Option<u64> {
    row["pdfPage"].as_u64()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_narrow_row_cuts_the_file_name_and_keeps_the_pdf_page() {
        let row = json!({"name": "Rapport été 2026.pdf", "pdfPage": 12});
        let fits = |room: usize| move |text: &str| text.chars().count() <= room;
        assert_eq!(cut_link_name(&row, fits(80)), link_name(&row));
        for room in 7..link_name(&row).chars().count() {
            let cut = cut_link_name(&row, fits(room));
            assert!(cut.starts_with('R') && cut.ends_with("… : 12") && fits(room)(&cut), "{room}: {cut}");
        }
        assert_eq!(cut_link_name(&row, fits(2)), "12", "room for the page alone");
        assert_eq!(cut_link_name(&json!({"name": "", "pdfPage": 2}), fits(1)), "2");
        let picture = json!({"name": "a long picture name.png", "pdfPage": null});
        assert_eq!(cut_link_name(&picture, fits(4)), "a long picture name.png", "the button cuts it");
    }
}
