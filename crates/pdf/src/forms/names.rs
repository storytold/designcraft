//! The names of form fields in the PDF. ISO 32000-1 12.7.3.2: a field's own name (`/T`) can't
//! contain a period, and its full name joins the names from the root of the field tree down to it
//! with periods. A field named `a.b` is therefore written as `b` inside a field `a` that only holds
//! others, and actions and scripts reach it under the name the author typed.
//!
//! A name no such tree can hold ([`misfit`]) is written as one level with each period as `_`, as
//! button names are, and the export warns that the field has another name.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;

use super::{Placed, pdf_string};

/// Most levels a field's name is written with: each is an object of the file, nested in the one
/// before it, so a name of nothing but periods and letters must not decide how deep that goes.
const MAX_LEVELS: usize = 32;

/// The full names of the fields that hold field `name`, from the root down: `a` and `a.b` for
/// `a.b.c`.
fn holders(name: &str) -> impl Iterator<Item = &str> {
    name.match_indices('.').map(|(i, _)| &name[..i])
}

/// The name of field `name` on its own level.
fn own_name(name: &str) -> &str {
    name.rsplit('.').next().unwrap_or(name)
}

/// The name of the root field that holds field `name`, or is it.
pub(super) fn root_name(name: &str) -> &str {
    name.split('.').next().unwrap_or(name)
}

/// `base`, or the first of "`base` 2", "`base` 3", … that `taken` lacks.
pub(super) fn free_name(base: &str, taken: &HashSet<String>) -> String {
    let mut name = base.to_string();
    let mut n = 2;
    while taken.contains(&name) {
        name = format!("{base} {n}");
        n += 1;
    }
    name
}

/// Why no field tree can hold field `name` next to the fields named `all`, if none can.
fn misfit(name: &str, all: &HashSet<String>) -> Option<String> {
    if !name.contains('.') {
        return None;
    }
    if name.split('.').any(str::is_empty) {
        return Some("part of its name before or after a period is empty".into());
    }
    if name.split('.').count() > MAX_LEVELS {
        return Some(format!("periods divide its name into more than {MAX_LEVELS} parts"));
    }
    // A field with a widget can't hold other fields. The holder itself keeps its name: whatever
    // makes a holder a misfit makes `name` one as well.
    holders(name).find(|h| all.contains(*h)).map(|h| format!("\"{h}\" is a field too, so no field can be inside it"))
}

/// `fields` with the full names they are written under, and a warning per name that changed.
/// Fields that share a name still do.
pub(crate) fn settle(mut fields: Vec<Placed>) -> (Vec<Placed>, Vec<String>) {
    let all: HashSet<String> = fields.iter().map(|(_, _, f, _)| f.name.clone()).collect();
    let mut taken = HashSet::new();
    let mut misfits: Vec<(String, String)> = Vec::new();
    for (_, _, f, _) in &fields {
        match misfit(&f.name, &all) {
            Some(why) => misfits.push((f.name.clone(), why)),
            None => {
                taken.insert(root_name(&f.name).to_string());
            }
        }
    }
    let mut renamed: HashMap<String, String> = HashMap::new();
    let mut warnings = Vec::new();
    for (name, why) in misfits {
        if renamed.contains_key(&name) {
            continue;
        }
        let new = free_name(&name.replace('.', "_"), &taken);
        warnings.push(format!("form field \"{name}\" is named \"{new}\" in this PDF: {why}"));
        taken.insert(new.clone());
        renamed.insert(name, new);
    }
    for (_, _, f, _) in &mut fields {
        if let Some(new) = renamed.get(&f.name) {
            f.name.clone_from(new);
        }
    }
    (fields, warnings)
}

/// A field that only holds others.
struct Holder {
    /// Its `/T` and `/Parent` entries.
    entries: String,
    kids: Vec<usize>,
}

/// The field tree of a file being written, by object number.
#[derive(Default)]
pub(super) struct Tree {
    /// The object of each holder, by full name.
    ids: HashMap<String, usize>,
    holders: BTreeMap<usize, Holder>,
    /// The fields no other field holds, which the form lists.
    pub(super) roots: Vec<usize>,
}

impl Tree {
    /// Add field object `id` under its full name `name` (one [`settle`] returned), with the holders
    /// it needs that aren't there yet, numbered from `next` on. The result is its `/T` and
    /// `/Parent` entries.
    pub(super) fn add(&mut self, name: &str, id: usize, next: &mut usize) -> String {
        let mut parent = None;
        for full in holders(name) {
            let holder = match self.ids.get(full) {
                Some(&holder) => holder,
                None => {
                    let holder = *next;
                    *next += 1;
                    self.ids.insert(full.to_string(), holder);
                    let entries = self.list(own_name(full), holder, parent);
                    self.holders.insert(holder, Holder { entries, kids: Vec::new() });
                    holder
                }
            };
            parent = Some(holder);
        }
        self.list(own_name(name), id, parent)
    }

    /// List field object `id` in its parent, or as a root. The result is its `/T` (`own`) and
    /// `/Parent` entries.
    fn list(&mut self, own: &str, id: usize, parent: Option<usize>) -> String {
        let mut entries = format!("/T{}", pdf_string(own));
        match parent.and_then(|p| Some((p, self.holders.get_mut(&p)?))) {
            Some((p, holder)) => {
                holder.kids.push(id);
                let _ = write!(entries, "/Parent {p} 0 R");
            }
            None => self.roots.push(id),
        }
        entries
    }

    /// The object number and dictionary of each holder.
    pub(super) fn holders(&self) -> impl Iterator<Item = (usize, String)> {
        self.holders.iter().map(|(id, h)| (*id, format!("<<{}/Kids[{}]>>", h.entries, references(&h.kids))))
    }
}

/// References to the objects `ids`, as the entries of an array.
pub(super) fn references(ids: &[usize]) -> String {
    ids.iter().map(|i| format!("{i} 0 R")).collect::<Vec<_>>().join(" ")
}
