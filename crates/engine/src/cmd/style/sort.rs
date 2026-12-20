//! `style.sort` (Sort By Name in the style panels' menus) and the list reorder it shares with
//! `style.group {before}`.

use designcraft_doc::{StyleKind, Styles};

use super::kinds::kind_param;
use super::{Result, Session, Value, json};

/// The sorted order as indices into `names` of kind `kind`: built-ins first in their current order,
/// then ungrouped styles, then each group (`Group/Name`) with its styles among themselves. Names
/// compare lowercased, ties by bytes.
fn sorted(kind: StyleKind, names: &[&str]) -> Vec<usize> {
    let (mut order, mut rest): (Vec<usize>, Vec<usize>) = (0..names.len()).partition(|&i| kind.is_builtin(names[i]));
    rest.sort_by_cached_key(|&i| {
        let name = names[i];
        let (group, base) = name.rsplit_once('/').unwrap_or(("", name));
        (group.to_lowercase(), group, base.to_lowercase(), name)
    });
    order.extend(rest);
    order
}

fn reorder<T>(v: &mut Vec<T>, order: &[usize]) {
    let mut slots: Vec<Option<T>> = std::mem::take(v).into_iter().map(Some).collect();
    *v = order.iter().filter_map(|&i| slots.get_mut(i).and_then(Option::take)).collect();
}

/// `style.sort {kind}` → `{order}`: one undo step, none when the list is already in order.
pub(super) fn sort(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "style.sort";
    let kind = kind_param(ID, p)?;
    let order = sorted(kind, &s.doc()?.doc.styles.names(kind));
    if order.iter().enumerate().all(|(i, &j)| i == j) {
        return Ok(json!({"order": s.doc()?.doc.styles.names(kind)}));
    }
    s.edit(|d, _| {
        reorder_kind(d.styles_mut(), kind, &order);
        Ok(json!({"order": d.styles.names(kind)}))
    })
}

/// Put the kind's styles in `order` (indices into the list as it is).
pub(super) fn reorder_kind(st: &mut Styles, kind: StyleKind, order: &[usize]) {
    match kind {
        StyleKind::Paragraph => reorder(&mut st.paragraph, order),
        StyleKind::Character => reorder(&mut st.character, order),
        StyleKind::Object => reorder(&mut st.object, order),
        StyleKind::Cell => reorder(&mut st.cell, order),
        StyleKind::Table => reorder(&mut st.table, order),
    }
}
