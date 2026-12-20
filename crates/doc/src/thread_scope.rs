//! Thread-local state that can be carried to another thread.
//!
//! Some work runs on worker threads of its own (image decoding, link checks) that do not inherit
//! thread-local state. Work asked for on a thread with a scope ([`current`]) can put that scope in
//! force on the thread that runs it ([`run`]). The engine's automation folder roots
//! ([`designcraft_engine::file_access`]) are one such scope.

use std::any::Any;
use std::cell::RefCell;
use std::sync::Arc;

/// State in force on a thread that can be carried to another thread.
pub trait Scope: Send + Sync {
    /// Put this scope in force on the current thread. The guard puts the previous scope back when
    /// dropped.
    fn enter(&self) -> Box<dyn Any>;
}

thread_local! {
    /// This thread's scope, if any.
    static CURRENT: RefCell<Option<Arc<dyn Scope>>> = const { RefCell::new(None) };
}

/// The scope in force on this thread, if any.
pub fn current() -> Option<Arc<dyn Scope>> {
    CURRENT.with(|s| s.borrow().clone())
}

/// Replace the scope in force on this thread, returning the previous one.
pub fn replace(scope: Option<Arc<dyn Scope>>) -> Option<Arc<dyn Scope>> {
    CURRENT.with(|s| s.replace(scope))
}

/// Puts the scope it replaced back when dropped, including on a panic.
struct Restore(Option<Arc<dyn Scope>>);

impl Drop for Restore {
    fn drop(&mut self) {
        replace(self.0.take());
    }
}

/// Run `f` with `scope` in force on this thread, when there is one.
pub fn run<T>(scope: Option<&Arc<dyn Scope>>, f: impl FnOnce() -> T) -> T {
    let Some(scope) = scope else { return f() };
    let _restore = Restore(replace(Some(scope.clone())));
    let _guard = scope.enter();
    f()
}
