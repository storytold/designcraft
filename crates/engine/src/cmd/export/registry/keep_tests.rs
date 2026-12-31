//! `document.keepPrintSettings` against the undo history.

use crate::Session;
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug)]
enum Op {
    /// `document.outputSettings`, as Done runs it.
    Done(u32),
    /// `document.keepPrintSettings`, as a print does.
    Print(u32),
    Edit,
    /// A change of the preferences, which writes the document's settings.
    Preferences,
    Undo,
    Redo,
}

const OPS: [Op; 8] = [Op::Done(2), Op::Done(3), Op::Print(2), Op::Print(3), Op::Edit, Op::Preferences, Op::Undo, Op::Redo];

/// A state: its page count and which of the model's cells holds its copies.
type State = (usize, usize);

/// What the settings should be: each Done that changes them makes a cell, a print writes into the current
/// state's, and every state reads the cell it was made with.
struct Model {
    cells: Vec<Option<u32>>,
    current: State,
    undo: Vec<State>,
    redo: Vec<State>,
}

impl Model {
    fn step(&mut self, op: Op) {
        let cell = self.current.1;
        match op {
            Op::Done(copies) if self.cells[cell] != Some(copies) => {
                self.cells.push(Some(copies));
                self.push((self.current.0, self.cells.len() - 1));
            }
            Op::Done(_) => {}
            Op::Print(copies) => self.cells[cell] = Some(copies),
            Op::Edit => self.push((self.current.0 + 1, cell)),
            Op::Preferences => self.push((self.current.0, cell)),
            Op::Undo => {
                if let Some(state) = self.undo.pop() {
                    self.redo.push(std::mem::replace(&mut self.current, state));
                }
            }
            Op::Redo => {
                if let Some(state) = self.redo.pop() {
                    self.undo.push(std::mem::replace(&mut self.current, state));
                }
            }
        }
    }

    fn push(&mut self, state: State) {
        self.undo.push(std::mem::replace(&mut self.current, state));
        self.redo.clear();
    }
}

fn session() -> Session {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s
}

fn copies(s: &mut Session) -> Value {
    s.execute("document.outputSettings", &json!({"kind": "print"})).unwrap()["settings"]["copies"].clone()
}

fn run(s: &mut Session, op: Op) {
    let settings = |copies: u32| json!({"kind": "print", "settings": {"copies": copies}});
    match op {
        Op::Done(n) => drop(s.execute("document.outputSettings", &settings(n)).unwrap()),
        Op::Print(n) => drop(s.execute("document.keepPrintSettings", &settings(n)).unwrap()),
        Op::Edit => drop(s.execute("layout.pages.insert", &json!({})).unwrap()),
        Op::Preferences => drop(s.execute("document.preferences", &json!({"kerningIncrement": 30})).unwrap()),
        // Refused with nothing to take back, as the model ignores it.
        Op::Undo => drop(s.execute("edit.undo", &json!({}))),
        Op::Redo => drop(s.execute("edit.redo", &json!({}))),
    }
}

fn check(ops: &[Op]) {
    let mut s = session();
    let pages = s.active().unwrap().doc.page_count();
    let mut model = Model { cells: vec![None], current: (pages, 0), undo: Vec::new(), redo: Vec::new() };
    for (i, &op) in ops.iter().enumerate() {
        run(&mut s, op);
        model.step(op);
        let got = (s.active().unwrap().doc.page_count(), copies(&mut s));
        assert_eq!(got, (model.current.0, json!(model.cells[model.current.1])), "{:?}", &ops[..=i]);
    }
}

#[test]
fn every_short_history_keeps_a_print_on_its_side_of_each_done() {
    use Op::{Done, Print, Redo, Undo};
    // A print back to the value beyond a Done, then another: both sides of the Done looked alike.
    check(&[Done(2), Done(3), Print(2), Print(5), Undo]);
    check(&[Done(2), Done(3), Undo, Print(3), Print(5), Redo]);
    for mut n in 0..OPS.len().pow(4) {
        let ops: Vec<Op> = (0..4)
            .map(|_| {
                let op = OPS[n % OPS.len()];
                n /= OPS.len();
                op
            })
            .collect();
        check(&ops);
    }
}

/// A script can't keep a print: the step it would belong to may be on another document than the one it changes.
#[test]
fn a_script_cannot_keep_a_print() {
    let mut s = session();
    let script = json!({"text": r#"document.keepPrintSettings {"kind":"print","settings":{"copies":5}}"#});
    let refused = s.execute("script.run", &script).unwrap_err().to_string();
    assert!(refused.contains("document.outputSettings"), "{refused}");
    assert_eq!(copies(&mut s), Value::Null);
}
