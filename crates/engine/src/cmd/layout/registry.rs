mod labels;
mod layers;
mod pages;
mod parents;
mod sections;
mod setup;
mod sizes;
mod spreads;

use super::{CommandSpec, Result, Session, Value, bad};

pub fn specs() -> Vec<CommandSpec> {
    let mut v = pages::specs();
    v.extend(parents::specs());
    v.extend(setup::specs());
    v.extend(spreads::specs());
    v.extend(sizes::specs());
    v.extend(sections::specs());
    v.extend(layers::specs());
    v.extend(labels::specs());
    v
}

/// Run a change to pages and spreads as one undo step, or none when it leaves the spreads and the
/// shuffle setting as they are.
fn edit_spreads(s: &mut Session, f: impl FnOnce(&mut designcraft_doc::Document) -> Result<Value>) -> Result<Value> {
    let old = s.doc()?.doc.clone();
    let mut new = (*old).clone();
    let out = f(&mut new)?;
    let same = old.spreads.len() == new.spreads.len()
        && old.spreads.iter().zip(&new.spreads).all(|(a, b)| std::sync::Arc::ptr_eq(a, b))
        && old.settings.shuffle_pages == new.settings.shuffle_pages;
    if same {
        return Ok(out);
    }
    s.edit(|d, _| {
        *d = new;
        Ok(out)
    })
}

/// The page indices a `layout.pages.*` command was given, in the order it passed them.
///
/// Both commands count pages from 0. An index past the last page used to be dropped in
/// silence, so a caller that was off by one deleted a different range and still read
/// `ok`; the sentence is the one the MCP export commands have used since #70.
pub(crate) fn page_indices(id: &str, count: usize, p: &Value) -> Result<Vec<usize>> {
    // A list that is missing, is not a list, or holds something that is not a whole number is
    // refused rather than filtered: dropping an entry silently is the same mistake this fixes,
    // one level up — the caller would be told a page was handled when it never was.
    let raw = p.get("pages").and_then(Value::as_array).ok_or_else(|| bad(id, "pages takes a list of page indices"))?;
    let mut out = Vec::with_capacity(raw.len());
    for v in raw {
        let n = v.as_u64().ok_or_else(|| bad(id, format!("pages takes whole numbers, and {v} is not one")))?;
        let i = usize::try_from(n).unwrap_or(usize::MAX);
        if i >= count {
            return Err(bad(id, format!("no page {i} (the document has {count} pages, indices are 0-based)")));
        }
        out.push(i);
    }
    Ok(out)
}

/// The page indices `layout.pages.applyParent` was given: either a list of 0-based indices or a
/// 1-based range string (`"1-5, 8"`, `"8-"`, `"all"`). Empty or invalid strings are refused rather
/// than silently becoming all pages or a no-op.
pub(super) fn apply_parent_pages(id: &str, count: usize, p: &Value) -> Result<Vec<usize>> {
    match p.get("pages") {
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                return Err(bad(id, "empty page range (use \"all\" or a 1-based range like \"1-5, 8\")"));
            }
            if !trimmed.eq_ignore_ascii_case("all") && trimmed.split([',', ';']).any(|part| matches!(part.trim(), "" | "-")) {
                return Err(bad(id, format!("bad page range `{s}`")));
            }
            let pages = designcraft_doc::page_range::resolve_page_range(None, trimmed, count, designcraft_doc::page_range::PageNumbering::Absolute)
                .map_err(|e| bad(id, e.to_string()))?;
            if pages.is_empty() {
                return Err(bad(id, format!("bad page range `{s}`")));
            }
            Ok(pages)
        }
        Some(Value::Array(_)) => page_indices(id, count, p),
        _ => Err(bad(id, "pages takes a list of 0-based page indices or a 1-based page range string")),
    }
}

/// How many pages a list of indices names, counting a repeated index once.
pub(super) fn distinct_pages(pages: &[usize]) -> usize {
    let mut v = pages.to_vec();
    v.sort_unstable();
    v.dedup();
    v.len()
}

#[cfg(test)]
mod page_index_tests {
    use serde_json::json;

    fn four_pages() -> crate::Session {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({"pages": 4})).unwrap();
        s
    }

    fn pages_left(s: &crate::Session) -> usize {
        s.doc().unwrap().doc.page_count()
    }

    /// An index past the last page is an error that names it, and nothing is removed.
    #[test]
    fn a_page_index_past_the_end_is_refused_and_nothing_is_deleted() {
        let mut s = four_pages();
        let err = s.execute("layout.pages.delete", &json!({"pages": [4]})).unwrap_err().to_string();
        assert!(err.contains("no page 4"), "the message names the index: {err}");
        assert!(err.contains("indices are 0-based"), "and the base: {err}");
        assert_eq!(pages_left(&s), 4, "nothing went");
    }

    /// The reply says how many pages went, and a page named twice is one page.
    #[test]
    fn deleting_says_how_many_pages_went() {
        let mut s = four_pages();
        let r = s.execute("layout.pages.delete", &json!({"pages": [0, 1]})).unwrap();
        assert_eq!(r["deleted"], 2);
        assert_eq!(pages_left(&s), 2);
        // A page named twice is one page, not two.
        let mut s = four_pages();
        let r = s.execute("layout.pages.delete", &json!({"pages": [1, 1]})).unwrap();
        assert_eq!(r["deleted"], 1);
        assert_eq!(pages_left(&s), 3);
    }

    /// Three pages named of four leave one, which is allowed even with a repeat.
    #[test]
    fn a_page_named_twice_does_not_count_as_two_against_the_last_one_left() {
        // Four pages, three named (one of them twice): that leaves one and is allowed.
        let mut s = four_pages();
        let r = s.execute("layout.pages.delete", &json!({"pages": [0, 0, 1, 2]})).unwrap();
        assert_eq!(r["deleted"], 3);
        assert_eq!(pages_left(&s), 1);
    }

    /// Applying a parent reports how many pages took it, and the pages really do.
    #[test]
    fn applying_a_parent_says_how_many_pages_took_it() {
        let mut s = four_pages();
        s.execute("layout.parents.new", &json!({"prefix": "B"})).unwrap();
        let r = s.execute("layout.pages.applyParent", &json!({"pages": [1, 2], "parent": "B"})).unwrap();
        assert_eq!(r["applied"], 2);
        let doc = s.doc().unwrap();
        for page in [1usize, 2] {
            assert!(doc.doc.page(page).unwrap().parent.is_some(), "page {page} took the parent");
        }
    }

    /// Refused before the edit starts, so no page changes parent.
    #[test]
    fn a_page_index_past_the_end_is_refused_by_a_parent() {
        let mut s = four_pages();
        // Pages are born on the default parent A, so what must not change is which parent they have.
        let b = s.execute("layout.parents.new", &json!({"prefix": "B"})).unwrap()["id"].as_u64().unwrap();
        let before: Vec<_> = (0..4).map(|i| s.doc().unwrap().doc.page(i).unwrap().parent.map(|p| p.0)).collect();
        let err = s.execute("layout.pages.applyParent", &json!({"pages": [4], "parent": "B"})).unwrap_err().to_string();
        assert!(err.contains("no page 4"), "{err}");
        let after: Vec<_> = (0..4).map(|i| s.doc().unwrap().doc.page(i).unwrap().parent.map(|p| p.0)).collect();
        assert_eq!(before, after, "no page changed parent");
        assert!(!after.contains(&Some(b)), "and none took B");
    }

    /// A malformed list is refused instead of quietly dropping the entries it cannot read.
    #[test]
    fn a_malformed_page_list_is_refused_instead_of_ignored() {
        let mut s = four_pages();
        for list in [json!({"pages": "4"}), json!({"pages": [1, "2"]}), json!({})] {
            let err = s.execute("layout.pages.delete", &list).unwrap_err().to_string();
            assert!(err.contains("pages takes"), "refused: {list} → {err}");
        }
        assert_eq!(pages_left(&s), 4, "and nothing went");
    }

    /// Both commands' `params` doc states that the indices count from 0.
    #[test]
    fn both_commands_state_the_base_in_their_params() {
        for id in ["layout.pages.delete", "layout.pages.applyParent"] {
            let spec = crate::cmd::command_specs().iter().find(|s| s.id == id).unwrap();
            assert!(spec.params.contains("0-based"), "{id} says its base: {}", spec.params);
        }
    }

    /// `layout.pages.applyParent` accepts 1-based range strings and `"all"` and undoes in one step.
    #[test]
    fn apply_parent_accepts_one_based_page_ranges_and_all() {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({"pages": 6, "facingPages": false})).unwrap();
        let a = s.doc().unwrap().doc.parents[0].id;
        let b = designcraft_doc::SpreadId(s.execute("layout.parents.new", &json!({"prefix": "B"})).unwrap()["id"].as_u64().unwrap());
        let parents = |s: &crate::Session| (0..6).map(|i| s.doc().unwrap().doc.page(i).unwrap().parent).collect::<Vec<_>>();

        let r = s.execute("layout.pages.applyParent", &json!({"pages": "1-3, 5", "parent": "B"})).unwrap();
        assert_eq!(r["applied"], 4);
        assert_eq!(parents(&s), [Some(b), Some(b), Some(b), Some(a), Some(b), Some(a)]);
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(parents(&s), [Some(a); 6], "single-step undo restores all pages");

        let r = s.execute("layout.pages.applyParent", &json!({"pages": "5-", "parent": "B"})).unwrap();
        assert_eq!(r["applied"], 2);
        assert_eq!(parents(&s), [Some(a), Some(a), Some(a), Some(a), Some(b), Some(b)]);

        let r = s.execute("layout.pages.applyParent", &json!({"pages": "-2", "parent": "[None]"})).unwrap();
        assert_eq!(r["applied"], 2);
        assert_eq!(parents(&s), [None, None, Some(a), Some(a), Some(b), Some(b)]);

        let r = s.execute("layout.pages.applyParent", &json!({"pages": "2-4, 3-5", "parent": "B"})).unwrap();
        assert_eq!(r["applied"], 4);
        assert_eq!(parents(&s), [None, Some(b), Some(b), Some(b), Some(b), Some(b)]);

        let r = s.execute("layout.pages.applyParent", &json!({"pages": "ALL", "parent": null})).unwrap();
        assert_eq!(r["applied"], 6);
        assert_eq!(parents(&s), [None; 6]);

        let r = s.execute("layout.pages.applyParent", &json!({"pages": "all", "parent": "A"})).unwrap();
        assert_eq!(r["applied"], 6);
        assert_eq!(parents(&s), [Some(a); 6]);
    }

    /// Invalid, empty, and out-of-range page ranges are refused atomically with no document or undo change.
    #[test]
    fn apply_parent_refuses_invalid_and_out_of_range_page_ranges_without_mutating() {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({"pages": 6, "facingPages": false})).unwrap();
        s.execute("layout.parents.new", &json!({"prefix": "B"})).unwrap();
        let before: Vec<_> = (0..6).map(|i| s.doc().unwrap().doc.page(i).unwrap().parent).collect();
        let undo_before = s.doc().unwrap().history.undo.len();

        for bad_pages in [
            json!(""),
            json!("   "),
            json!(","),
            json!("1,"),
            json!(",2"),
            json!("1,,3"),
            json!("-"),
            json!("1, -"),
            json!("1;-"),
            json!("0"),
            json!("0-2"),
            json!("4-2"),
            json!("1-2-3"),
            json!("abc"),
            json!("7"),
            json!("2-7"),
            json!("7-"),
            json!(4),
            json!(null),
        ] {
            let err = s.execute("layout.pages.applyParent", &json!({"pages": bad_pages, "parent": "B"})).unwrap_err().to_string();
            assert!(!err.is_empty(), "refused: {bad_pages}");
        }
        assert!(s.execute("layout.pages.applyParent", &json!({"parent": "B"})).is_err());

        let after: Vec<_> = (0..6).map(|i| s.doc().unwrap().doc.page(i).unwrap().parent).collect();
        assert_eq!(before, after, "no page changed parent");
        assert_eq!(s.doc().unwrap().history.undo.len(), undo_before, "no undo step recorded");
    }
}
