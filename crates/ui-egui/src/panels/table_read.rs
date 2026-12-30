//! Reads of the target table that the Table panel, the Control bar's table mode and the table and cell style panels
//! make on every frame. Each answer is kept until the active document, its revision or its selection changes, so a
//! frame that changes none of them asks the engine nothing: `table.get` alone serializes every row and column, and
//! the reads grow with the table.

use std::sync::Arc;

use serde_json::{Value, json};

use crate::DesignApp;

/// What a kept answer was read from: the active document (uid, identity epoch, revision) and its selection.
type State = Option<(u64, u64, u64, designcraft_doc::Selection)>;

fn state(app: &DesignApp) -> State {
    app.session.active().map(|st| (st.uid, st.identity_epoch, st.revision, st.selection.clone()))
}

/// `read`'s answer for the current document state and selection. `read` runs again only when one of them differs
/// from the state the kept answer was read in; `key` tells the kept answers apart.
pub(crate) fn per_state<T: Clone + Send + Sync + 'static>(
    app: &mut DesignApp,
    ctx: &egui::Context,
    key: impl std::hash::Hash + std::fmt::Debug,
    read: impl FnOnce(&mut DesignApp) -> T,
) -> T {
    let now = state(app);
    let id = egui::Id::unique(("table-read", key));
    if let Some((was, kept)) = ctx.data(|d| d.get_temp::<(State, T)>(id))
        && was == now
    {
        return kept;
    }
    let found = read(app);
    ctx.data_mut(|d| d.insert_temp(id, (now, found.clone())));
    found
}

/// `table.get` without the cell list, for the target table; `None` when there is none.
pub(crate) fn table(app: &mut DesignApp, ctx: &egui::Context) -> Option<Arc<Value>> {
    per_state(app, ctx, "table.get", |app| app.session.execute("table.get", &json!({"cells": false})).ok().map(Arc::new))
}

/// `table.getCellOptions` for the target cells; `None` when there is no target table.
pub(crate) fn cell_options(app: &mut DesignApp, ctx: &egui::Context) -> Option<Arc<Value>> {
    per_state(app, ctx, "table.getCellOptions", |app| app.session.execute("table.getCellOptions", &json!({})).ok().map(Arc::new))
}
