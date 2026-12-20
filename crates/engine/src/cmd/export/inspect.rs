//! `file.inspectPdf`: what an exported PDF paints, for checking an export from automation.

use designcraft_pdf::inspect::{PageContent, PageRect};
use serde_json::{Value, json};

use super::{bad, str_param};
use crate::{EngineError, Result, Session};

const ID: &str = "file.inspectPdf";
/// Largest PDF read.
const MAX_BYTES: u64 = 256 << 20;

pub(super) fn inspect_pdf(_: &mut Session, p: &Value) -> Result<Value> {
    let path = str_param(p, "path").filter(|s| !s.is_empty()).ok_or_else(|| bad(ID, "`path` names the PDF to read"))?;
    let page = match p.get("page") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_u64().and_then(|n| usize::try_from(n).ok()).ok_or_else(|| bad(ID, "`page` is a page index from 0"))?),
    };
    let bytes = crate::io::read_capped(path, MAX_BYTES).map_err(|e| EngineError::Other(format!("{path}: {e}")))?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(EngineError::Other(format!("{path} is larger than {} MB", MAX_BYTES >> 20)));
    }
    let pages = designcraft_pdf::inspect::inspect(&bytes, page).map_err(|e| EngineError::Other(format!("{path}: {e}")))?;
    let first = page.unwrap_or(0);
    Ok(json!({"pages": pages.iter().enumerate().map(|(i, c)| page_json(first + i, c)).collect::<Vec<_>>()}))
}

fn page_json(index: usize, c: &PageContent) -> Value {
    let clip = |r: &Option<PageRect>| r.map_or(Value::Null, |r| json!(r));
    json!({
        "page": index,
        "size": c.size,
        "paths": c.paths.iter().map(|p| json!({
            "rect": p.rect,
            "fill": p.fill,
            "stroke": p.stroke,
            "overprintFill": p.overprint_fill,
            "overprintStroke": p.overprint_stroke,
            "clip": clip(&p.clip),
        })).collect::<Vec<_>>(),
        "texts": c.texts.iter().map(|t| json!({
            "at": t.at,
            "fill": t.fill,
            "stroke": t.stroke,
            "overprintFill": t.overprint_fill,
            "overprintStroke": t.overprint_stroke,
            "clip": clip(&t.clip),
        })).collect::<Vec<_>>(),
        "clips": c.clips,
        "truncated": c.truncated,
    })
}
