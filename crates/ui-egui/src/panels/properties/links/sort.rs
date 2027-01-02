//! The Links panel's list order: the document's own order, or by name, status or page.

use std::cmp::Ordering;

use serde_json::Value;

/// A column the Links list can be sorted by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Column {
    Name,
    Status,
    Page,
}

/// The chosen sort: a column and its direction. No sort keeps the document's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Sort {
    pub column: Column,
    pub descending: bool,
}

impl Sort {
    /// The sort after the header of `column` is activated: its column ascending, then descending, then none.
    pub fn after_click(current: Option<Sort>, column: Column) -> Option<Sort> {
        match current {
            Some(s) if s.column == column && s.descending => None,
            Some(s) if s.column == column => Some(Sort { column, descending: true }),
            _ => Some(Sort { column, descending: false }),
        }
    }
}

/// How urgent a link status is: missing first, a link that is fine last.
fn status_rank(status: &str) -> u8 {
    match status {
        "missing" => 0,
        "modified" => 1,
        "tooLarge" => 2,
        "checking" => 3,
        "embedded" => 5,
        _ => 4,
    }
}

/// The order in which `rows` are listed: indices into `rows`. `page_of` gives the page index of a row's first use
/// (none when it is unused or on the pasteboard, which sort after every page). Equal rows keep the document's order,
/// in both directions.
pub(super) fn order(rows: &[Value], sort: Option<Sort>, page_of: impl Fn(&Value) -> Option<usize>) -> Vec<usize> {
    let mut order: Vec<usize> = (0..rows.len()).collect();
    let Some(Sort { column, descending }) = sort else { return order };
    let name = |r: &Value| r["name"].as_str().unwrap_or("").to_lowercase();
    let compare = |a: &Value, b: &Value| -> Ordering {
        match column {
            // Links of the same name are told apart by their folders, and pages of one PDF by their numbers.
            Column::Name => name(a)
                .cmp(&name(b))
                .then_with(|| a["path"].as_str().unwrap_or("").cmp(b["path"].as_str().unwrap_or("")))
                .then_with(|| a["pdfPage"].as_u64().cmp(&b["pdfPage"].as_u64())),
            Column::Status => status_rank(a["status"].as_str().unwrap_or("")).cmp(&status_rank(b["status"].as_str().unwrap_or(""))),
            // A row on no page stays last whichever way the pages run.
            Column::Page => match (page_of(a), page_of(b)) {
                (Some(x), Some(y)) if descending => y.cmp(&x),
                (Some(x), Some(y)) => x.cmp(&y),
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (None, None) => Ordering::Equal,
            },
        }
    };
    order.sort_by(|&i, &j| {
        let by = compare(&rows[i], &rows[j]);
        if descending && column != Column::Page { by.reverse() } else { by }
    });
    order
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn rows() -> Vec<Value> {
        vec![
            json!({"asset": 1, "name": "b.png", "status": "ok", "page": 2}),
            json!({"asset": 2, "name": "A.png", "status": "missing", "page": 1}),
            json!({"asset": 3, "name": "c.png", "status": "modified"}),
            json!({"asset": 4, "name": "a2.png", "status": "modified", "page": 1}),
        ]
    }

    fn page(r: &Value) -> Option<usize> {
        r["page"].as_u64().map(|p| p as usize)
    }

    fn ids(sort: Option<Sort>) -> Vec<u64> {
        let rows = rows();
        order(&rows, sort, page).into_iter().map(|i| rows[i]["asset"].as_u64().unwrap()).collect()
    }

    #[test]
    fn no_sort_keeps_the_document_order() {
        assert_eq!(ids(None), [1, 2, 3, 4]);
    }

    #[test]
    fn name_ignores_case_and_reverses() {
        let name = |descending| Some(Sort { column: Column::Name, descending });
        assert_eq!(ids(name(false)), [2, 4, 1, 3]);
        assert_eq!(ids(name(true)), [3, 1, 4, 2]);
    }

    #[test]
    fn status_lists_what_needs_attention_first_and_ties_keep_the_document_order() {
        let status = |descending| Some(Sort { column: Column::Status, descending });
        assert_eq!(ids(status(false)), [2, 3, 4, 1]);
        assert_eq!(ids(status(true)), [1, 3, 4, 2]);
    }

    #[test]
    fn a_row_on_no_page_is_last_in_both_directions() {
        let by_page = |descending| Some(Sort { column: Column::Page, descending });
        assert_eq!(ids(by_page(false)), [2, 4, 1, 3]);
        assert_eq!(ids(by_page(true)), [1, 2, 4, 3]);
    }

    #[test]
    fn clicking_a_header_cycles_ascending_descending_none() {
        let a = Sort::after_click(None, Column::Name);
        assert_eq!(a, Some(Sort { column: Column::Name, descending: false }));
        let d = Sort::after_click(a, Column::Name);
        assert_eq!(d, Some(Sort { column: Column::Name, descending: true }));
        assert_eq!(Sort::after_click(d, Column::Name), None);
        assert_eq!(Sort::after_click(d, Column::Page), Some(Sort { column: Column::Page, descending: false }));
    }
}
