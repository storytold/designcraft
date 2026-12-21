//! Find/Change › All Documents: every open document searched as Document scope searches one, in
//! [`Session::documents`] order.

use designcraft_doc::Document;
use serde_json::{Value, json};

use super::{
    Domain, Search, bad, change_clipboard, change_request, check_document_change, document_targets, glyph, replacement, search, target_text,
};
use crate::{Result, Session};

/// Whether `p` searches all open documents.
pub(super) fn requested(p: &Value) -> bool {
    Domain::from_params(p) == Domain::AllDocuments
}

/// `p` as the same request with Document scope, for one document.
fn one_document(p: &Value) -> Value {
    let mut one = p.clone();
    if let Some(o) = one.as_object_mut() {
        o.insert("scope".into(), json!("document"));
    }
    one
}

/// The uids of the open documents after the active one, wrapping round, each once.
pub(super) fn others(s: &Session) -> Vec<u64> {
    let docs = s.documents();
    let at = s.active_index().unwrap_or(0);
    (1..docs.len()).filter_map(|k| docs.get((at + k) % docs.len())).map(|d| d.uid).collect()
}

/// Whether `d` has text the search `p` finds (its glyph resolved against `d`'s fonts). `None`:
/// `d` lacks a style its Find Format names, or, when it isn't the `active` document, a font the
/// glyph search names, so it can't hold a match.
fn has_match(d: &Document, p: &Value, active: bool) -> Result<Option<bool>> {
    let rewritten = match glyph::params(d, p, false) {
        Err(_) if !active => return Ok(None),
        r => r?,
    };
    let re = search(rewritten.as_ref().unwrap_or(p), d)?;
    if re.check(&d.styles).is_err() {
        return Ok(None);
    }
    for (sid, cell, r) in document_targets(d) {
        let text = target_text(d, sid, cell, &r)?;
        if !re.find_all(d, sid, cell, &r, text, 1)?.is_empty() {
            return Ok(Some(true));
        }
    }
    Ok(Some(false))
}

/// A Find Format style that no open document has is refused, as Document scope refuses it; a
/// document without it just has no match.
pub(super) fn check(s: &Session, re: &Search) -> Result<()> {
    if s.documents().iter().any(|st| re.check(&st.doc.styles).is_ok()) {
        return Ok(());
    }
    re.check(&s.doc()?.doc.styles)
}

/// Change All in every open document that has a match, each changed as Document scope changes
/// it, with an undo step of its own. The active document stays active, its session state (an IME
/// composition, a loaded place cursor, the find scope) as it was. `first` stops after the first
/// document with a change.
pub(super) fn change(s: &mut Session, p: &Value) -> Result<Value> {
    let one = one_document(p);
    let first_only = super::objects::bool_param(p, "first", "find.change")?.unwrap_or(false);
    let start = s.doc()?.uid;
    // The request itself is checked against the active document (a glyph Change needs its
    // `changeGlyph`, Change to must parse), whether or not any document has a match.
    let clip = {
        let active = &s.doc()?.doc;
        let rewritten = glyph::params(active, p, true)?;
        let rp = rewritten.as_ref().unwrap_or(p);
        let rep = replacement(rp, search(rp, active)?.re.is_some())?;
        change_clipboard(s, p, &rep)?
    };
    // Which documents have a match, decided before any changes. Another document whose fonts
    // can't resolve the glyph has none.
    let mut todo = Vec::new();
    let mut searchable = false;
    for st in s.documents() {
        let found = has_match(&st.doc, p, st.uid == start)?;
        searchable |= found.is_some();
        if found == Some(true) {
            // Every document to change takes the request, or none is changed.
            if st.interaction.is_some() {
                return Err(bad("find.change", format!("`{}` has an unfinished edit; finish or cancel it first", st.title())));
            }
            change_request(&st.doc, p)?;
            check_document_change(&st.doc, p, &clip)?;
            todo.push(st.uid);
            // `first` changes only this document, so the others needn't take the request.
            if first_only {
                break;
            }
        }
    }
    if !searchable {
        let rewritten = glyph::params(&s.doc()?.doc, p, false)?;
        let re = search(rewritten.as_ref().unwrap_or(p), &s.doc()?.doc)?;
        check(s, &re)?;
    }
    let journal = s.journal.len();
    let ran = change_each(s, &one, todo, start, first_only);
    // The journal holds this command, not the Document-scope ones it ran in each document, which
    // name no document and would replay in whichever is active. A command that fails is not
    // journaled, but this one leaves the documents before the failure changed, each with its
    // undo step: it is journaled as it was given, and a replay changes the same documents and
    // fails at the same one.
    s.journal.truncate(journal);
    if ran.is_err() {
        s.journal.push(("find.change".to_string(), p.clone()));
    }
    let (count, left_out, tables_as_text) = ran?;
    let mut out = json!({"count": count});
    if left_out {
        out["clipboardObjectsLeftOut"] = json!(true);
    }
    super::super::edit::report_tables_as_text(&mut out, tables_as_text);
    Ok(out)
}

/// Run the Document-scope request `one` in each document of `todo` (uids), each active while it
/// runs ([`Session::in_document`]), until the first with a change when `first_only`. The
/// document `start` was active when the command began: its undo step is the command's own.
/// Returns the count, whether clipboard objects were left out anywhere, and how many clipboard
/// tables went into type on a path as their text.
fn change_each(s: &mut Session, one: &Value, todo: Vec<u64>, start: u64, first_only: bool) -> Result<(u64, bool, usize)> {
    let (mut count, mut left_out, mut tables_as_text) = (0u64, false, 0usize);
    for uid in todo {
        let Some(i) = s.documents().iter().position(|st| st.uid == uid) else { continue };
        let r = s.in_document(i, |s| {
            if uid == start {
                super::change(s, one)
            } else {
                // Another document's step: recorded by the command run in it.
                let outer = std::mem::replace(&mut s.in_undo_step, false);
                let r = s.execute("find.change", one);
                s.in_undo_step = outer;
                r
            }
        })?;
        let n = r.get("count").and_then(Value::as_u64).unwrap_or(0);
        count += n;
        left_out |= r.get("clipboardObjectsLeftOut").and_then(Value::as_bool).unwrap_or(false);
        tables_as_text =
            tables_as_text.saturating_add(r.get("tablesAsText").and_then(Value::as_u64).and_then(|n| usize::try_from(n).ok()).unwrap_or(0));
        if first_only && n > 0 {
            break;
        }
    }
    Ok((count, left_out, tables_as_text))
}

/// Find Next past the end of the active document: the next document in the search's
/// `docs_left` that has a match becomes active, with a search from its start that has the rest
/// of `docs_left`. Documents without a match are passed over. False: none is left.
pub(super) fn next_document(s: &mut Session, p: &Value, docs_left: &mut Vec<u64>) -> Result<bool> {
    while !docs_left.is_empty() {
        let uid = docs_left.remove(0);
        let Some(i) = s.documents().iter().position(|st| st.uid == uid) else { continue };
        let found = match s.documents().get(i) {
            Some(st) => has_match(&st.doc, p, false)?,
            None => None,
        };
        if found != Some(true) {
            continue;
        }
        s.set_active(i);
        let mut context = super::scope(s, p)?;
        context.docs_left = std::mem::take(docs_left);
        context.rewind();
        s.find_context = Some(context);
        return Ok(true);
    }
    Ok(false)
}
