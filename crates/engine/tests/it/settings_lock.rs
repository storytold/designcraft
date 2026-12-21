//! craft-proof keeps its dictionaries folder, user word lists and ignored words for the whole
//! process. Tests that change them hold this lock, so tests in this binary don't race each other.
use std::sync::{Mutex, MutexGuard, PoisonError};

static LOCK: Mutex<()> = Mutex::new(());

/// Hold until the test ends.
pub fn hold() -> MutexGuard<'static, ()> {
    LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}
