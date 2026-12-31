//! A finished composition with other run styles: the glyphs stay where they were set, only what
//! paints them changes (Text As Black).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use crate::{ComposedStory, RunStyle};

type Change = Arc<dyn Fn(&mut RunStyle) + Send + Sync>;

/// A change to every run style, with the compositions it has been applied to: a caller that asks
/// for a story again gets the same allocation, as from the cache itself.
pub(crate) struct Restyle {
    change: Change,
    /// By the source composition's address; the source is held so the address stays its own.
    done: Mutex<HashMap<usize, (Arc<ComposedStory>, Arc<ComposedStory>)>>,
}

impl Restyle {
    /// `change`, after `earlier`'s change when there is one.
    pub(crate) fn new(earlier: Option<&Restyle>, change: impl Fn(&mut RunStyle) + Send + Sync + 'static) -> Self {
        let change: Change = match earlier.map(|e| e.change.clone()) {
            Some(first) => Arc::new(move |st: &mut RunStyle| {
                first(st);
                change(st);
            }),
            None => Arc::new(change),
        };
        Self { change, done: Mutex::default() }
    }

    pub(crate) fn apply(&self, cs: &Arc<ComposedStory>) -> Arc<ComposedStory> {
        let key = Arc::as_ptr(cs) as usize;
        if let Some((_, out)) = self.done.lock().unwrap_or_else(PoisonError::into_inner).get(&key) {
            return out.clone();
        }
        let out = Arc::new(restyled(cs, &*self.change));
        self.done.lock().unwrap_or_else(PoisonError::into_inner).entry(key).or_insert_with(|| (cs.clone(), out)).1.clone()
    }
}

/// `cs` with `change` applied to the styles of its text, its footnotes and its table cells at any
/// depth. Anchored text frames are stories of their own.
fn restyled(cs: &ComposedStory, change: &dyn Fn(&mut RunStyle)) -> ComposedStory {
    let mut out = cs.clone();
    out.styles.iter_mut().for_each(change);
    for ft in &mut out.frames {
        for note in &mut ft.notes {
            note.text = Arc::new(restyled(&note.text, change));
        }
        for cell in ft.tables.iter_mut().flat_map(|t| &mut t.cells) {
            cell.text = Arc::new(restyled(&cell.text, change));
        }
    }
    out
}
