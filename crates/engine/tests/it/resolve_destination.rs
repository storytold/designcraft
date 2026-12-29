//! `Session::resolve_destination` against a small model of its order, over generated documents and
//! typed text: absolute position, `Prefix:N`, page name, section prefix, position, then parents.

use designcraft_doc::SpreadId;
use designcraft_engine::{Destination, MAX_DESTINATION_CHARS, Session};
use serde_json::json;

const PAGES: usize = 6;

/// A section from `start` (0-based), numbered from 1.
#[derive(Clone, Copy)]
struct Sec {
    start: usize,
    prefix: &'static str,
    shown: bool,
}

struct Model {
    sections: Vec<Sec>,
    absolute: bool,
    /// (id, prefix, name), in the document's order.
    parents: Vec<(SpreadId, String, String)>,
}

impl Model {
    /// The section page `p` is in and the page's number there.
    fn section(&self, p: usize) -> (Sec, usize) {
        let s = self.sections.iter().rfind(|s| s.start <= p).expect("a section starts on the first page");
        (*s, p - s.start + 1)
    }

    fn page(&self, t: &str) -> Option<usize> {
        let position = |t: &str| t.parse::<usize>().ok().filter(|n| (1..=PAGES).contains(n)).map(|n| n - 1);
        if let Some(n) = t.strip_prefix('+').filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())) {
            return position(n);
        }
        if !self.absolute {
            let same = |a: &str, b: &str| a.to_lowercase() == b.to_lowercase();
            let first_with = |prefix: &str| self.sections.iter().find(|s| same(s.prefix, prefix));
            if let Some((prefix, number)) = t.split_once(':')
                && let Some(sec) = first_with(prefix)
                && let Some(p) = (0..PAGES).find(|&p| self.section(p).0.start == sec.start && self.section(p).1.to_string() == number)
            {
                return Some(p);
            }
            let name = |p: usize| {
                let (s, n) = self.section(p);
                if s.shown { format!("{}{n}", s.prefix) } else { n.to_string() }
            };
            if let Some(p) = (0..PAGES).find(|&p| same(&name(p), t)) {
                return Some(p);
            }
            if let Some(s) = first_with(t.strip_suffix(':').unwrap_or(t)) {
                return Some(s.start);
            }
        }
        position(t).filter(|_| t.bytes().all(|b| b.is_ascii_digit()))
    }

    fn destination(&self, t: &str) -> Option<Destination> {
        if let Some(p) = self.page(t) {
            return Some(Destination::Page(p));
        }
        let t = t.to_lowercase();
        let rank = |(_, prefix, name): &(SpreadId, String, String)| {
            let label = format!("{prefix}-{name}").to_lowercase();
            if label == t {
                Some(0)
            } else if prefix.to_lowercase() == t {
                Some(1)
            } else {
                label.starts_with(&t).then_some(2)
            }
        };
        // `min_by_key` keeps the first of equals.
        self.parents.iter().filter_map(|p| rank(p).map(|r| (r, p.0))).min_by_key(|(r, _)| *r).map(|(_, id)| Destination::Parent(id))
    }
}

#[test]
fn a_typed_destination_is_read_in_the_models_order() {
    let layouts: [&[Sec]; 4] = [
        &[Sec { start: 0, prefix: "F", shown: false }],
        // A section named like a position, and one named like a parent.
        &[Sec { start: 0, prefix: "5", shown: false }, Sec { start: 2, prefix: "B", shown: true }],
        // Page names that look like other positions ("11", "12"), and a repeated prefix.
        &[Sec { start: 0, prefix: "1", shown: true }, Sec { start: 3, prefix: "C", shown: false }, Sec { start: 5, prefix: "c", shown: true }],
        &[Sec { start: 0, prefix: "AB", shown: true }, Sec { start: 4, prefix: "7", shown: true }],
    ];
    // After AB-Cover, whose label starts with the prefix of the next one: digit prefixes, and a label that starts another.
    let parents = [("A", "Parent"), ("B", "Chapter Opener"), ("B", "Chapter"), ("7", "Seven"), ("3", "Three"), ("5", "2")];
    let typed = [
        "1",
        "2",
        "3",
        "5",
        "6",
        "7",
        "9",
        "0",
        "11",
        "12",
        "71",
        "+1",
        "+3",
        "+6",
        "+7",
        "+0",
        "+",
        "+B",
        "A",
        "a",
        "AB",
        "ab",
        "ab1",
        "AB:2",
        "B",
        "b",
        "B1",
        "B:1",
        "B:9",
        "b-",
        "B-Chapter",
        "b-chapter",
        "B-Chapter Opener",
        "b-chapter o",
        "Chapter",
        "C",
        "c1",
        "C:1",
        "C:2",
        "c:",
        "5:1",
        "5:3",
        "5-2",
        "3-Three",
        "3-t",
        "7-seven",
        "7:1",
        "7:2",
        "A-Parent",
        "a-par",
        "-",
        "x",
        "F",
        "F:4",
    ];
    for (l, sections) in layouts.iter().enumerate() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": PAGES})).unwrap();
        for sec in *sections {
            s.execute(
                "layout.section",
                &json!({"page": sec.start + 1, "startNumber": 1, "style": "arabic", "prefix": sec.prefix, "includePrefix": sec.shown}),
            )
            .unwrap();
        }
        s.execute("layout.parents.options", &json!({"parent": "A", "prefix": "AB", "name": "Cover"})).unwrap();
        for (prefix, name) in parents {
            s.execute("layout.parents.new", &json!({"prefix": prefix, "name": name})).unwrap();
        }
        for absolute in [false, true] {
            s.execute("prefs.set", &json!({"absolutePageNumbers": absolute})).unwrap();
            let doc = &s.doc().unwrap().doc;
            let model = Model {
                sections: sections.to_vec(),
                absolute,
                parents: doc.parents.iter().filter_map(|p| p.parent.as_ref().map(|i| (p.id, i.prefix.clone(), i.name.clone()))).collect(),
            };
            for t in typed {
                assert_eq!(s.resolve_destination(t), model.destination(t), "{t:?} in document {l}, absolute numbering {absolute}");
            }
        }
        // A parent's exact prefix wins over AB-Cover, which is listed first.
        let a = s.doc().unwrap().doc.parents[1].id;
        assert_eq!(s.resolve_destination("A"), Some(Destination::Parent(a)));
        assert_eq!(s.resolve_destination(" "), None);
        assert_eq!(s.resolve_destination(&"B".repeat(MAX_DESTINATION_CHARS + 1)), None);
    }
}

/// Every start of a parent's label opens that parent, in any script and with spaces round it.
#[test]
fn the_start_of_a_label_is_found_in_any_script() {
    for name in ["ΠΑΣΧΑ", "Οδός Αθηνών", "Обложка", "Éclair", "İstanbul", "表紙", "غلاف"] {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 2})).unwrap();
        s.execute("layout.parents.options", &json!({"parent": "A", "prefix": "Q", "name": name})).unwrap();
        let id = s.doc().unwrap().doc.parents[0].id;
        let label = format!("Q-{name}");
        for end in 1..=label.chars().count() {
            let start: String = label.chars().take(end).collect();
            for typed in [start.clone(), start.to_lowercase(), format!("  {start}\t")] {
                assert_eq!(s.resolve_destination(&typed), Some(Destination::Parent(id)), "{typed:?} of {label:?}");
            }
        }
    }
}
