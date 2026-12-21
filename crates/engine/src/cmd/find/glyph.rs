//! Find/Change › Glyph: the `glyph` and `changeGlyph` params, a character in a given font family
//! and style, resolved and turned into the text search and Change Format that do the work.

use designcraft_doc::Document;
use serde_json::{Map, Value, json};

use crate::Result;
use crate::cmd::bad;

/// A glyph a request names: its character and the font family and style it is set in.
struct Glyph {
    family: String,
    style: String,
    ch: char,
}

/// Whether the request searches for a glyph (its params already rewritten by [`params`]).
pub(super) fn requested(p: &Value) -> bool {
    p.get("glyph").is_some_and(|g| !g.is_null())
}

/// The request `p` as the text search it means when it names a `glyph`: that character alone,
/// case-sensitive, where the resolved font family and style are the glyph's. With `change`, a
/// `changeGlyph` replaces each match with its character and sets its family and style. `find`,
/// `grep`, `caseSensitive`, `wholeWord` and `findFormat` are ignored, and with `change` also
/// `change`, `attrs`, `charStyle` and `paraStyle`. `None`: no glyph, the request as it is.
pub(super) fn params(d: &Document, p: &Value, change: bool) -> Result<Option<Value>> {
    if !requested(p) {
        return Ok(None);
    }
    let cmd = if change { "find.change" } else { "find" };
    let Some(mut out) = p.as_object().cloned() else { return Err(bad(cmd, "params are an object")) };
    let find = resolve(d, p.get("glyph"), "glyph", false, cmd)?;
    out.insert("find".into(), json!(find.ch.to_string()));
    out.insert("grep".into(), json!(false));
    out.insert("caseSensitive".into(), json!(true));
    out.insert("wholeWord".into(), json!(false));
    out.insert("findFormat".into(), json!({"chars": {"fontFamily": find.family, "fontStyle": find.style}}));
    if change {
        let to = match p.get("changeGlyph").filter(|g| !g.is_null()) {
            Some(g) => resolve(d, Some(g), "changeGlyph", true, cmd)?,
            None => return Err(bad(cmd, "a glyph search changes matches to `changeGlyph`, which is missing")),
        };
        // Change to is read as Text-tab text, where `^` starts a code.
        out.insert("change".into(), json!(to.ch.to_string().replace('^', "^^")));
        out.insert("attrs".into(), json!({"fontFamily": to.family, "fontStyle": to.style}));
        out.remove("charStyle");
        out.remove("paraStyle");
    }
    Ok(Some(Value::Object(out)))
}

/// The glyph `v` names (`{family, style, char? | unicode? | gid?}`, param `key`). A glyph ID is
/// looked up in the font; so is every change glyph, which sets text in that font. A story marker
/// character is refused, however it is named.
fn resolve(d: &Document, v: Option<&Value>, key: &str, need_face: bool, cmd: &str) -> Result<Glyph> {
    let o: &Map<String, Value> =
        v.and_then(Value::as_object).ok_or_else(|| bad(cmd, format!("`{key}` is an object {{family, style, char | unicode | gid}}")))?;
    let text = |k: &str| match o.get(k) {
        Some(Value::String(s)) if !s.is_empty() => Ok(s.clone()),
        _ => Err(bad(cmd, format!("`{key}.{k}` is a font {k} name"))),
    };
    let (family, style) = (text("family")?, text("style")?);
    let named: Vec<&str> = ["char", "unicode", "gid"].into_iter().filter(|k| o.get(*k).is_some_and(|v| !v.is_null())).collect();
    if named.len() != 1 {
        return Err(bad(cmd, format!("`{key}` names its glyph by exactly one of char, unicode or gid")));
    }
    let face = || {
        designcraft_fonts::FontDb::global()
            .scoped(d.font_scope)
            .exact_face(&family, &style)
            .ok_or_else(|| bad(cmd, format!("font {family} {style} is not available")))
    };
    let ch = match named[0] {
        "char" => {
            let s = o.get("char").and_then(Value::as_str).unwrap_or("");
            let mut chars = s.chars();
            match (chars.next(), chars.next()) {
                (Some(c), None) => c,
                _ => return Err(bad(cmd, format!("`{key}.char` is one character"))),
            }
        }
        "unicode" => {
            unicode(o.get("unicode")).ok_or_else(|| bad(cmd, format!("`{key}.unicode` is a Unicode value: \"U+20AC\", \"20AC\" or a number")))?
        }
        _ => {
            let gid = o
                .get("gid")
                .and_then(Value::as_u64)
                .and_then(|g| u32::try_from(g).ok())
                .ok_or_else(|| bad(cmd, format!("`{key}.gid` is a glyph ID")))?;
            face()?
                .char_for_glyph(gid)
                .ok_or_else(|| bad(cmd, format!("glyph {gid} has no Unicode value in {family} {style}; it can't be searched yet")))?
        }
    };
    // A marker stands for a break, an object, a note, a table or a variable, not for a glyph:
    // put in as a glyph it would be a marker without what it carries.
    if designcraft_doc::is_story_marker(ch) {
        return Err(bad(cmd, format!("`{key}` names U+{:04X}, a story marker character, not a glyph", u32::from(ch))));
    }
    if need_face {
        face()?;
    }
    Ok(Glyph { family, style, ch })
}

/// A Unicode value: a number, or hex digits with or without `U+`.
fn unicode(v: Option<&Value>) -> Option<char> {
    let n = match v? {
        Value::Number(n) => u32::try_from(n.as_u64()?).ok()?,
        Value::String(s) => {
            let s = s.trim();
            let hex = s.strip_prefix("U+").or_else(|| s.strip_prefix("u+")).unwrap_or(s);
            u32::from_str_radix(hex, 16).ok()?
        }
        _ => return None,
    };
    char::from_u32(n)
}
