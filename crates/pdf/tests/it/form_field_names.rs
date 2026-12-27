//! Form field names in PDF: a period separates the levels of the field hierarchy (ISO 32000-1
//! 12.7.3.2), so a field named `a.b` is field `b` inside field `a`, and actions name it `a.b`.
use std::collections::HashSet;
use std::sync::Arc;

use craft_pdf::cos::{Dict, Document as PdfFile, ObjRef, Object, PdfString};
use designcraft_compose::Cache;
use designcraft_doc::{
    ActionEntry, Button, ButtonAction, ButtonEvent, Document, EventActions, FieldKind, FormField, Item, ItemId, Shape, SpreadRef, VisibilityTarget,
    build::NewDocument,
};
use designcraft_geom::{Rect, shapes};
use designcraft_pdf::{PdfOptions, export_pdf_with_report};

/// A field of the exported file's field tree that has a name of its own.
struct Field {
    object: ObjRef,
    /// The names from the root of the tree down to this field, joined with periods.
    name: String,
    parent: Option<ObjRef>,
    dict: Dict,
}

impl Field {
    /// The text the field holds, which tells the fields of [`export`] apart; none for a button or
    /// a field that only holds others.
    fn value(&self) -> Option<String> {
        self.dict.get(b"V").and_then(Object::as_string).map(PdfString::to_text)
    }
}

/// An exported PDF's named fields, and what its Hide actions name, in the order they run.
struct Exported {
    fields: Vec<Field>,
    hidden: Vec<String>,
    warnings: Vec<String>,
}

impl Exported {
    /// The full names of the fields whose text is `value`.
    fn names_of(&self, value: &str) -> Vec<&str> {
        self.fields.iter().filter(|f| f.value().as_deref() == Some(value)).map(|f| f.name.as_str()).collect()
    }

    fn field(&self, name: &str) -> &Field {
        let mut found = self.fields.iter().filter(|f| f.name == name);
        let field = found.next().unwrap_or_else(|| panic!("no field {name:?} in {:?}", self.fields.iter().map(|f| &f.name).collect::<Vec<_>>()));
        assert!(found.next().is_none(), "more than one field {name:?}");
        field
    }
}

/// Every named field of `file`, checked to be a well-formed tree: only roots in `/Fields`, every
/// kid pointing back at the field that lists it, and no level's own name empty or with a period.
fn field_tree(file: &PdfFile) -> Vec<Field> {
    let catalog = file.dict(&Object::Ref(file.root().unwrap())).unwrap();
    let form = file.dict(catalog.get(b"AcroForm").expect("a form")).unwrap();
    let list = |d: &Dict, key: &[u8]| -> Vec<ObjRef> {
        let Some(o) = d.get(key) else { return Vec::new() };
        file.resolve(o).as_array().unwrap().iter().map(|k| k.as_ref().unwrap()).collect()
    };
    let mut out: Vec<Field> = Vec::new();
    let mut seen = HashSet::new();
    let mut open: Vec<(ObjRef, Option<ObjRef>, String)> = list(&form, b"Fields").into_iter().rev().map(|r| (r, None, String::new())).collect();
    while let Some((object, parent, holder)) = open.pop() {
        assert!(seen.insert(object), "{object:?} is in the field tree twice");
        let dict = file.dict(&Object::Ref(object)).unwrap();
        assert_eq!(dict.reference(b"Parent"), parent, "{object:?} points back at the field that lists it");
        let Some(own) = dict.get(b"T").and_then(Object::as_string).map(PdfString::to_text) else {
            assert!(parent.is_some() && dict.name(b"Subtype") == Some(b"Widget".as_slice()), "only a field's widget has no name");
            continue;
        };
        assert!(!own.is_empty() && !own.contains('.'), "one level's name: {own:?}");
        let name = if parent.is_some() { format!("{holder}.{own}") } else { own };
        open.extend(list(&dict, b"Kids").into_iter().rev().map(|k| (k, Some(object), name.clone())));
        out.push(Field { object, name, parent, dict });
    }
    out
}

/// The field each Hide action of the button in `fields` names.
fn hide_targets(file: &PdfFile, fields: &[Field]) -> Vec<String> {
    let mut out = Vec::new();
    for button in fields.iter().filter(|f| f.dict.name(b"FT") == Some(b"Btn".as_slice())) {
        for widget in file.resolve(button.dict.get(b"Kids").unwrap()).as_array().unwrap() {
            let Some(first) = file.dict(widget).unwrap().get(b"A").and_then(|a| file.dict(a)) else { continue };
            let next = first.get(b"Next").map(|n| file.resolve(n).as_array().unwrap().clone()).unwrap_or_default();
            for action in std::iter::once(first).chain(next.iter().map(|a| file.dict(a).unwrap())) {
                if action.name(b"S") == Some(b"Hide".as_slice()) {
                    out.push(action.get(b"T").and_then(Object::as_string).expect("a Hide action names its field").to_text());
                }
            }
        }
    }
    out
}

/// The interactive PDF of a page with a text field per name in `names`, in order, and a button
/// named `button` that hides every one of them. Field `i` holds the text `i`; every Hide action is
/// checked to name the field it was made for.
fn export(names: &[&str], button: &str) -> Exported {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let place = |d: &mut Document, row: usize| {
        let y = 36.0 + 20.0 * row as f64;
        Item::new(ItemId(d.alloc()), lid, Shape::Rectangle, shapes::rectangle(Rect::new(72.0, y, 200.0, y + 16.0)))
    };
    let mut targets = Vec::new();
    for (i, name) in names.iter().enumerate() {
        let mut it = place(&mut d, i);
        it.form_field = Some(FormField {
            kind: FieldKind::TextField,
            name: (*name).into(),
            value: i.to_string(),
            options: Vec::new(),
            multiline: false,
            required: false,
            font_size: 0.0,
        });
        targets.push(VisibilityTarget { id: it.id, show: false });
        d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
    }
    let mut it = place(&mut d, names.len());
    it.name = button.into();
    let actions = vec![ActionEntry::new(ButtonAction::ShowHide { targets })];
    it.button = Some(Button { events: vec![EventActions { event: ButtonEvent::ReleaseOrTap, actions }] });
    d.insert_item(SpreadRef::Doc(0), it, None).unwrap();

    let report = export_pdf_with_report(&d, &Cache::new(), &PdfOptions { media: true, ..PdfOptions::default() }).expect("export");
    let file = PdfFile::open(Arc::new(report.bytes)).unwrap();
    let fields = field_tree(&file);
    let hidden = hide_targets(&file, &fields);
    let out = Exported { fields, hidden, warnings: report.warnings };
    assert_eq!(out.hidden.len(), names.len(), "every field is hidden: {:?}", out.hidden);
    for (i, target) in out.hidden.iter().enumerate() {
        assert_eq!(out.names_of(&i.to_string()), [target.as_str()], "the Hide action for {:?} names its field", names[i]);
    }
    out
}

/// Whether an export warning is about the field typed as `typed` and quotes its name in the file.
fn renamed_warning(e: &Exported, typed: &str, written: &str) -> bool {
    e.warnings.iter().any(|w| w.split('"').skip(1).step_by(2).take(2).eq([typed, written]))
}

/// Fields whose names share a first part are written inside one field of that name, and a Hide
/// action finds each under the name the author typed (#4767).
#[test]
fn a_period_in_a_field_name_separates_levels_of_the_field_tree() {
    let names = ["a.b", "a.c", "plain", "Stärke.力.max", "a.d.e"];
    let e = export(&names, "Toggle");
    assert_eq!(e.hidden, names, "actions name the fields as typed");
    let a = e.field("a");
    assert!(a.parent.is_none() && a.value().is_none(), "\"a\" is a root that only holds others");
    assert_eq!(e.field("a.b").parent, Some(a.object));
    assert_eq!(e.field("a.c").parent, Some(a.object), "both are inside the one field \"a\"");
    assert_eq!(e.field("a.d.e").parent, Some(e.field("a.d").object));
    assert!(e.field("plain").parent.is_none());
    assert!(e.warnings.is_empty(), "nothing is renamed: {:?}", e.warnings);
}

/// Names no field tree can hold are written without levels under a name no other field has, and
/// the export says so: one inside a field that has a widget itself, one with an empty part, and
/// one with a hundred parts.
#[test]
fn a_name_no_field_tree_can_hold_is_written_as_one_level_with_a_warning() {
    let deep = vec!["x"; 100].join(".");
    let names = ["a", "a.b", "a.b.c", "a_b", "x..y", ".x", "x.", ".", "ok.y", deep.as_str()];
    let fit = ["a", "a_b", "ok.y"];
    let e = export(&names, "Toggle");
    assert_eq!(e.hidden.iter().collect::<HashSet<_>>().len(), names.len(), "no two fields share a name: {:?}", e.hidden);
    for (typed, written) in names.iter().zip(&e.hidden) {
        let kept = fit.contains(typed);
        assert_eq!(typed == written, kept, "{typed:?} is written as {written:?}");
        assert_eq!(renamed_warning(&e, typed, written), !kept, "{typed:?} is reported exactly when renamed: {:?}", e.warnings);
        assert!(kept || !written.contains('.'), "{typed:?} is one level: {written:?}");
    }
}

/// Fields that share a name on purpose, so viewers fill them together, still share one after it
/// is written in levels or renamed.
#[test]
fn fields_that_share_a_name_keep_sharing_it() {
    let e = export(&["hp.max", "hp.max", "a", "a.b", "a.b"], "Toggle");
    assert_eq!(e.hidden[0], "hp.max");
    assert_eq!(e.hidden[0], e.hidden[1]);
    assert_eq!(e.hidden[3], e.hidden[4]);
    assert_ne!(e.hidden[3], "a.b");
    assert_eq!(e.warnings.len(), 1, "one warning for the shared name: {:?}", e.warnings);
}

/// A line break or other control character in a field's name reads back as typed, so a Hide action
/// finds the field and names that differ only in it stay apart. Written as it is, a carriage
/// return reads back as a line feed, and U+0018 as an accent.
#[test]
fn a_control_character_in_a_field_name_is_kept_as_typed() {
    let names = ["a\r.é", "a\n.é", "b\rc", "d\r\ne", "f\u{18}g"];
    let e = export(&names, "Toggle");
    assert_eq!(e.hidden, names, "actions name the fields as typed");
    assert!(e.warnings.is_empty(), "nothing is renamed: {:?}", e.warnings);
}

/// A button named like the first part of a field's name, or like a renamed field, gets a name of
/// its own, or an action naming it would reach those fields.
#[test]
fn a_button_never_takes_a_name_the_field_tree_uses() {
    for (names, button) in [(["stats.str", "stats.dex"], "stats"), (["a", "a.b"], "a_b")] {
        let e = export(&names, button);
        let roots: Vec<&str> = e.fields.iter().filter(|f| f.parent.is_none()).map(|f| f.name.as_str()).collect();
        assert_eq!(roots.iter().collect::<HashSet<_>>().len(), roots.len(), "{button:?}: {roots:?}");
        assert!(roots.iter().any(|r| r.starts_with(button) && *r != button), "{button:?} is numbered: {roots:?}");
    }
}
