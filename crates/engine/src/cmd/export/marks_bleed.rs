//! The `marks`, `bleed` and `slug` parameters, which `file.exportPdf`, `file.print`, `book.exportPdf` and `file.package`'s `pdf`
//! read alike. `file.printBooklet` takes `marks` and `bleed`, and refuses `slug`.

use designcraft_pdf::{MarkStyle, Marks, Slug};
use serde_json::{Map, Value};

use super::{Result, bad};

/// The largest bleed or slug of an export's own on a side, in points (6 in).
pub const MAX_OWN_EDGE: f64 = 432.0;
/// The largest distance of the marks from the page, in points (10 in).
pub const MAX_MARK_OFFSET: f64 = 720.0;

/// The heaviest line of a mark, and the weight and offset of marks that name none, in points.
pub const MAX_MARK_WEIGHT: f64 = Marks::MAX_WEIGHT;
pub const DEFAULT_MARK_WEIGHT: f64 = Marks::NONE.weight;
pub const DEFAULT_MARK_OFFSET: f64 = Marks::NONE.offset;

/// Top, bottom, inside, outside, in points.
type Edges = [f64; 4];

/// The `marks` parameter: `true` is crop marks, bleed marks and page information; an object names the marks one by one and
/// their type, weight and offset. Members it doesn't know are ignored.
pub(super) fn marks_param(id: &str, p: &Value) -> Result<Marks> {
    let given = match p.get("marks") {
        None | Some(Value::Null | Value::Bool(false)) => return Ok(Marks::NONE),
        Some(Value::Bool(true)) => return Ok(Marks::ALL),
        Some(Value::Object(given)) => given,
        Some(_) => return Err(bad(id, "`marks` is true, false or an object")),
    };
    let member = |key: &str| given.get(key).filter(|v| !v.is_null());
    let on = |key: &str| flag(id, given, key);
    let points = |key: &str, default: f64, allowed: fn(f64) -> bool, range: String| match member(key) {
        None => Ok(default),
        Some(v) => v.as_f64().filter(|n| allowed(*n)).ok_or_else(|| bad(id, format!("`marks.{key}` is a number of points from {range}"))),
    };
    Ok(Marks {
        crop: on("crop")?,
        bleed: on("bleed")?,
        registration: on("registration")?,
        color_bars: on("colorBars")?,
        page_info: on("pageInfo")?,
        style: match member("type").map(Value::as_str) {
            None | Some(Some("default")) => MarkStyle::Default,
            Some(Some("japanese")) => MarkStyle::Japanese,
            Some(_) => return Err(bad(id, "`marks.type` is default or japanese")),
        },
        // A thinner line than the least is drawn at the least.
        weight: points("weight", DEFAULT_MARK_WEIGHT, |n| n > 0.0 && n <= MAX_MARK_WEIGHT, format!("{} to {MAX_MARK_WEIGHT}", Marks::MIN_WEIGHT))?,
        offset: points("offset", DEFAULT_MARK_OFFSET, |n| (0.0..=MAX_MARK_OFFSET).contains(&n), format!("0 to {MAX_MARK_OFFSET}"))?,
    })
}

fn flag(id: &str, given: &Map<String, Value>, key: &str) -> Result<bool> {
    match given.get(key) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(on)) => Ok(*on),
        Some(_) => Err(bad(id, format!("`marks.{key}` must be true or false"))),
    }
}

/// The `bleed` parameter as `PdfOptions::bleed` and `PdfOptions::bleed_override`.
pub(super) fn bleed_param(id: &str, p: &Value) -> Result<(bool, Option<Edges>)> {
    Ok(match edges(id, p, "bleed")? {
        Given::Off => (false, None),
        Given::Document => (true, None),
        Given::Own(amounts) => (true, Some(amounts)),
    })
}

/// The `slug` parameter: whether the slug area prints, and which.
pub(super) fn slug_param(id: &str, p: &Value) -> Result<Slug> {
    Ok(match edges(id, p, "slug")? {
        Given::Off => Slug::Off,
        Given::Document => Slug::Document,
        Given::Own(amounts) => Slug::Own(amounts),
    })
}

enum Given {
    Off,
    /// `true`: the document's.
    Document,
    Own(Edges),
}

/// An area around the page: off, the document's, or amounts of its own, one for every side or a list of four. Four zeros are
/// no area.
fn edges(id: &str, p: &Value, key: &str) -> Result<Given> {
    let amount = |v: &Value| {
        let valid = v.as_f64().filter(|n| (0.0..=MAX_OWN_EDGE).contains(n));
        valid.ok_or_else(|| bad(id, format!("`{key}` amounts are lengths from 0 to {MAX_OWN_EDGE} pt")))
    };
    let own = match p.get(key) {
        None | Some(Value::Null | Value::Bool(false)) => return Ok(Given::Off),
        Some(Value::Bool(true)) => return Ok(Given::Document),
        Some(n @ Value::Number(_)) => [amount(n)?; 4],
        Some(Value::Array(sides)) => match sides.as_slice() {
            [top, bottom, inside, outside] => [amount(top)?, amount(bottom)?, amount(inside)?, amount(outside)?],
            _ => return Err(bad(id, format!("`{key}` takes [top, bottom, inside, outside]"))),
        },
        Some(_) => return Err(bad(id, format!("`{key}` is true, false, a number of points or [top, bottom, inside, outside]"))),
    };
    Ok(if own == [0.0; 4] { Given::Off } else { Given::Own(own) })
}

#[cfg(test)]
mod tests {
    use designcraft_pdf::{MarkStyle, Marks, Slug};
    use serde_json::{Value, json};

    use crate::cmd::export::options;

    /// What the older forms mean, and each new form.
    #[test]
    fn marks_bleed_and_slug_are_read_as_documented() {
        let read = |p: Value| {
            let o = options(&p, 1).unwrap();
            (o.marks, o.bleed, o.bleed_override, o.slug)
        };
        assert_eq!(read(json!({})), (Marks::NONE, false, None, Slug::Off));
        assert_eq!(read(json!({"marks": true, "bleed": true, "slug": true})), (Marks::ALL, true, None, Slug::Document));
        let all = json!({"crop": true, "bleed": true, "registration": true, "colorBars": true, "pageInfo": true, "type": "japanese",
            "weight": 2, "offset": 720, "later": "ignored"});
        let (marks, bleed, own, slug) = read(json!({"marks": all, "bleed": 9, "slug": [1, 2.5, 3, 432]}));
        assert!(marks.crop && marks.bleed && marks.registration && marks.color_bars && marks.page_info);
        assert_eq!((marks.style, marks.weight, marks.offset), (MarkStyle::Japanese, 2.0, 720.0));
        assert_eq!((bleed, own, slug), (true, Some([9.0; 4]), Slug::Own([1.0, 2.5, 3.0, 432.0])));
        assert_eq!(read(json!({"bleed": [0, 0, 0, 0], "slug": 0, "marks": {"crop": null}})), (Marks::NONE, false, None, Slug::Off));
    }

    /// Wrong shapes and amounts out of range are refused naming the key, never read as none.
    #[test]
    fn what_marks_bleed_and_slug_cannot_be_is_refused() {
        let mut hostile = Vec::new();
        for key in ["bleed", "slug"] {
            for v in [
                json!("yes"),
                json!({}),
                json!(-1),
                json!(433),
                json!([1, 2, 3]),
                json!([-1, 0, 0, 0]),
                json!([0, 0, 0, 1e300]),
                json!([1, 2, 3, "4"]),
            ] {
                hostile.push((key.to_owned(), json!({ key: v })));
            }
            hostile.push((key.to_owned(), json!({ key: vec![1; 1000] })));
            hostile.push((key.to_owned(), json!({ key: [[1], [2], [3], [4]] })));
        }
        for (key, values) in [
            ("crop", vec![json!(1), json!("true")]),
            ("registration", vec![json!("yes"), json!([])]),
            ("colorBars", vec![json!({})]),
            ("type", vec![json!("double"), json!(1)]),
            ("weight", vec![json!(0), json!(-1), json!(6.01), json!("NaN"), json!(1e300)]),
            ("offset", vec![json!(-1), json!(720.5), json!("6 pt"), json!([6])]),
        ] {
            hostile.extend(values.into_iter().map(|v| (format!("marks.{key}"), json!({"marks": {key: v}}))));
        }
        hostile.push(("marks".into(), json!({"marks": "all"})));
        for (key, p) in hostile {
            let refused = options(&p, 1).unwrap_err().to_string();
            assert!(refused.contains(&format!("`{key}`")), "{p}: {refused}");
        }
    }
}
