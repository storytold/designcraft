//! Text variables (Type → Text Variables): named values inserted into stories as a single
//! character (`U+E100 + index`) and resolved at composition, per page where it matters.

use std::collections::{BTreeSet, HashMap};

use serde::{Deserialize, Serialize};

use crate::{DocError, Document, Story, StoryId};

/// First character of the variable-instance range; instance `i` refers to `doc.text_variables[i]`.
pub const VAR_BASE: u32 = 0xE100;
pub const VAR_MAX: usize = 256;

/// The story character for variable index `i`.
pub fn var_char(i: usize) -> Option<char> {
    (i < VAR_MAX).then(|| char::from_u32(VAR_BASE + i as u32)).flatten()
}

/// The variable index of a story character, if it is a variable instance.
pub fn var_index(c: char) -> Option<usize> {
    let u = c as u32;
    (VAR_BASE..VAR_BASE + VAR_MAX as u32).contains(&u).then(|| (u - VAR_BASE) as usize)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Use {
    #[default]
    FirstOnPage,
    LastOnPage,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum VarKind {
    Custom {
        text: String,
    },
    /// The last page number of the document (or of the section).
    LastPageNumber {
        #[serde(default)]
        section: bool,
    },
    ChapterNumber,
    /// Document title (InDesign: file name).
    FileName {
        #[serde(default)]
        extension: bool,
    },
    /// Date formats use `yyyy`, `MM`, `MMMM`, `MMM`, `dd`, `d`, `HH`, `mm`.
    CreationDate {
        format: String,
    },
    ModificationDate {
        format: String,
    },
    OutputDate {
        format: String,
    },
    /// The first/last paragraph (or character-style run) on the page using `style`;
    /// pages without one carry the last value from earlier pages.
    RunningHeader {
        style: String,
        #[serde(default, rename = "use")]
        use_: Use,
        /// `style` names a character style instead of a paragraph style.
        #[serde(default)]
        character: bool,
    },
    /// A variable type that isn't computed here (an image caption, say): it shows the result
    /// recorded in the imported file, which already includes any text before and after.
    Imported {
        /// The file's name for the type, e.g. `LiveCaptionType`.
        variable_type: String,
        #[serde(default)]
        result: String,
        /// The type's settings element as read (name and attributes), written back on export.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        settings_element: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        settings: Vec<(String, String)>,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextVariable {
    pub name: String,
    #[serde(flatten)]
    pub kind: VarKind,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub before: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub after: String,
}

impl TextVariable {
    pub fn new(name: &str, kind: VarKind) -> TextVariable {
        TextVariable { name: name.into(), kind, before: String::new(), after: String::new() }
    }
}

/// InDesign's predefined variables.
pub fn defaults() -> Vec<TextVariable> {
    vec![
        TextVariable::new("Chapter Number", VarKind::ChapterNumber),
        TextVariable::new("Creation Date", VarKind::CreationDate { format: "MM/dd/yy".into() }),
        TextVariable::new("File Name", VarKind::FileName { extension: false }),
        TextVariable::new("Last Page Number", VarKind::LastPageNumber { section: false }),
        TextVariable::new("Modification Date", VarKind::ModificationDate { format: "MMMM d, yyyy h:mm aa".into() }),
        TextVariable::new("Output Date", VarKind::OutputDate { format: "MM/dd/yy".into() }),
        TextVariable::new(
            "Running Header",
            VarKind::RunningHeader { style: crate::story::BASIC_PARAGRAPH.into(), use_: Use::FirstOnPage, character: false },
        ),
    ]
}

/// Seconds since the Unix epoch (0 where the platform has no clock).
pub fn now() -> i64 {
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
    }
    #[cfg(target_arch = "wasm32")]
    {
        0
    }
}

/// (year, month 1–12, day 1–31) from days since 1970-01-01, exact for every `days`
/// (see [`crate::time::date_parts`]).
fn civil(days: i64) -> (i64, u32, u32) {
    use chrono::Datelike;
    let (y, d) = crate::time::date_parts(days);
    (y, d.month(), d.day())
}

/// Days since 1970-01-01 of a civil date (inverse of [`civil`]), exact for any year.
///
/// The Gregorian calendar repeats every 400 years (146_097 days): chrono converts the year within
/// its cycle and whole cycles are added back as days (an i128 so the extremes can't overflow),
/// which matches the proleptic Gregorian count the old hand-rolled code gave. 1970-01-01 is
/// `num_days_from_ce` 719_163.
///
/// A day past the end of its month carries into the next one, as before chrono (`2019-02-30`
/// is 2019-03-02: `parse_iso_date` accepts any day 1..=31): chrono places the 1st of the month
/// and the rest of the days are added on. Only a month outside 1..=12 reads as 0.
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let (cycles, year) = (i128::from(y.div_euclid(400)), y.rem_euclid(400));
    i32::try_from(year)
        .ok()
        .and_then(|year| chrono::NaiveDate::from_ymd_opt(year, m, 1))
        .and_then(|first| {
            let days = i128::from(chrono::Datelike::num_days_from_ce(&first)) - 719_163 + cycles * 146_097 + i128::from(d) - 1;
            i64::try_from(days).ok()
        })
        .unwrap_or(0)
}

/// Unix seconds of an ISO 8601 timestamp such as `2019-12-16T09:48:02+01:00` (seconds, the
/// time and the zone are optional; no zone means UTC).
pub fn parse_iso_date(s: &str) -> Option<i64> {
    let s = s.trim();
    let num = |a: usize, b: usize| -> Option<i64> {
        let t = s.get(a..b)?;
        t.bytes().all(|c| c.is_ascii_digit()).then(|| t.parse().ok()).flatten()
    };
    let (y, mo, d) = (num(0, 4)?, num(5, 7)?, num(8, 10)?);
    if s.get(4..5) != Some("-") || s.get(7..8) != Some("-") || !(1..=12).contains(&mo) || !(1..=31).contains(&d) {
        return None;
    }
    let mut secs = days_from_civil(y, mo as u32, d as u32) * 86_400;
    let rest = s.get(10..).unwrap_or("");
    let Some(time) = rest.strip_prefix('T') else { return rest.is_empty().then_some(secs) };
    let tnum = |a: usize, b: usize| -> Option<i64> {
        let t = time.get(a..b)?;
        t.bytes().all(|c| c.is_ascii_digit()).then(|| t.parse().ok()).flatten()
    };
    if time.get(2..3) != Some(":") {
        return None;
    }
    let (h, mi) = (tnum(0, 2)?, tnum(3, 5)?);
    let mut i = 5;
    let mut sec = 0;
    if time.get(5..6) == Some(":") {
        sec = tnum(6, 8)?;
        i = 8;
        // Fractional seconds are ignored.
        if time.get(8..9) == Some(".") {
            i = 9 + time.get(9..)?.bytes().take_while(u8::is_ascii_digit).count();
        }
    }
    if h > 23 || mi > 59 || sec > 60 {
        return None;
    }
    secs += h * 3600 + mi * 60 + sec;
    let zone = time.get(i..)?;
    match zone.chars().next() {
        None | Some('Z') => Some(secs),
        Some(sign @ ('+' | '-')) => {
            let z = zone.get(1..)?;
            let digits = |t: &str| -> Option<i64> { t.bytes().all(|c| c.is_ascii_digit()).then(|| t.parse().ok()).flatten() };
            let zh = digits(z.get(0..2)?)?;
            let zm = match z.get(2..)? {
                "" => 0,
                r if r.len() == 2 => digits(r)?,
                r => digits(r.strip_prefix(':').filter(|m| m.len() == 2)?)?,
            };
            if zh > 23 || zm > 59 {
                return None;
            }
            let off = zh * 3600 + zm * 60;
            Some(if sign == '+' { secs - off } else { secs + off })
        }
        _ => None,
    }
}

const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

/// Format Unix seconds (UTC) with an InDesign-style pattern.
pub fn format_date(secs: i64, fmt: &str) -> String {
    let (y, mo, d) = civil(secs.div_euclid(86_400));
    let sod = secs.rem_euclid(86_400);
    let (h, mi) = ((sod / 3600) as u32, ((sod % 3600) / 60) as u32);
    let tokens: [(&str, String); 13] = [
        ("yyyy", format!("{y:04}")),
        ("yy", format!("{:02}", y.rem_euclid(100))),
        ("MMMM", MONTHS[(mo - 1) as usize].into()),
        ("MMM", MONTHS[(mo - 1) as usize][..3].into()),
        ("MM", format!("{mo:02}")),
        ("M", mo.to_string()),
        ("dd", format!("{d:02}")),
        ("d", d.to_string()),
        ("HH", format!("{h:02}")),
        ("H", h.to_string()),
        ("h", (if h % 12 == 0 { 12 } else { h % 12 }).to_string()),
        ("mm", format!("{mi:02}")),
        ("aa", (if h < 12 { "AM" } else { "PM" }).into()),
    ];
    let mut out = String::new();
    let mut rest = fmt;
    'outer: while !rest.is_empty() {
        for (t, v) in &tokens {
            if let Some(r) = rest.strip_prefix(t) {
                out.push_str(v);
                rest = r;
                continue 'outer;
            }
        }
        let c = rest.chars().next().unwrap_or(' ');
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

impl Document {
    /// The value of variable `i` on absolute page `page`, except running headers (which need the
    /// composed document; see the compose crate). `None` for unknown indices and running headers.
    pub fn variable_value(&self, i: usize, page: Option<usize>) -> Option<String> {
        let v = self.text_variables.get(i)?;
        let body = match &v.kind {
            VarKind::Custom { text } => text.clone(),
            VarKind::LastPageNumber { section } => {
                let n = self.page_count();
                if n == 0 {
                    return Some(String::new());
                }
                let last = if *section {
                    let p = page.unwrap_or(0);
                    let next = self.sections.iter().map(|s| s.start).filter(|s| *s > p).min().unwrap_or(n);
                    next.saturating_sub(1)
                } else {
                    n - 1
                };
                self.page_name(last)
            }
            VarKind::ChapterNumber => self.chapter_label(),
            VarKind::FileName { extension } => {
                if *extension {
                    format!("{}.designcraft", self.title)
                } else {
                    self.title.clone()
                }
            }
            VarKind::CreationDate { format } => format_date(self.created, format),
            VarKind::ModificationDate { format } => format_date(if self.modified > 0 { self.modified } else { self.created }, format),
            VarKind::OutputDate { format } => format_date(now(), format),
            VarKind::RunningHeader { .. } => return None,
            VarKind::Imported { result, .. } => return Some(result.clone()),
        };
        Some(format!("{}{}{}", v.before, body, v.after))
    }

    pub fn variable(&self, name: &str) -> Option<usize> {
        self.text_variables.iter().position(|v| v.name == name)
    }

    /// The paragraph and character styles named by running-header variables that
    /// [`Document::adopt_text_variables`] will copy from `src`. Style adoption runs before the
    /// variable is added, so it uses this to bring the named style along with the definition. A
    /// destination variable of the same name keeps its own definition and style.
    pub(crate) fn running_header_styles_to_adopt(&self, src: &Document, slice: &Story) -> (BTreeSet<String>, BTreeSet<String>) {
        let mut refs = BTreeSet::new();
        // A scan past the nesting limit makes `adopt_text_variables` refuse the paste, so the
        // caller rolls this style adoption back with the failed edit.
        let _ = collect_var_refs(slice, 0, &mut refs);
        for id in self.anchored_stories(slice).keys() {
            if let Some(st) = self.story(*id) {
                let _ = collect_var_refs(st, 0, &mut refs);
            }
        }
        let mut paras = BTreeSet::new();
        let mut chars = BTreeSet::new();
        for i in refs {
            let Some(v) = src.text_variables.get(i) else { continue };
            if self.variable(&v.name).is_some() {
                continue;
            }
            if let VarKind::RunningHeader { style, character, .. } = &v.kind {
                if *character {
                    chars.insert(style.clone());
                } else {
                    paras.insert(style.clone());
                }
            }
        }
        (paras, chars)
    }

    /// Adopt the text variables that pasted text `slice` names, from `src`: the variables in the
    /// slice's text, its table cells and notes, and the stories of its anchored text frames. A
    /// variable whose name this document already has keeps this document's definition; another
    /// comes in as a copy of `src`'s. A running header also brings its named style from `src`
    /// when this document lacks that style; if neither document defines it, the header shows no
    /// text. The instance markers in the pasted text follow. When no variable index is free
    /// ([`VAR_MAX`]), or the next free index is named by a marker in another story (which must
    /// stay unbound), an instance becomes plain text of the value `src` gives it. A running
    /// header or a section's last page number has no value without its composed page, so such an
    /// instance is an error instead of wrong text. A scan that would pass [`MAX_PASTED_DEPTH`] is
    /// also an error, so no new index is assigned while a marker is out of reach.
    pub fn adopt_text_variables(&mut self, src: &Document, slice: &mut Story) -> Result<(), DocError> {
        let mut refs = BTreeSet::new();
        collect_var_refs(slice, 0, &mut refs)?;
        let ids: Vec<StoryId> = self.anchored_stories(slice).keys().copied().collect();
        for id in &ids {
            if let Some(st) = self.story(*id) {
                collect_var_refs(st, 0, &mut refs)?;
            }
        }
        if refs.is_empty() {
            return Ok(());
        }
        // Markers in other stories that name an index not yet defined: a new definition must
        // not bind them.
        let mut outside = BTreeSet::new();
        let needs_new = refs.iter().any(|i| src.text_variables.get(*i).is_some_and(|v| self.variable(&v.name).is_none()));
        if needs_new && self.text_variables.len() < VAR_MAX {
            let free = self.text_variables.len();
            for (sid, st) in self.stories.iter() {
                if !ids.contains(sid) {
                    collect_var_refs(st, 0, &mut outside)?;
                }
            }
            outside.retain(|i| *i >= free);
        }
        let mut targets = HashMap::new();
        for i in refs {
            let Some(v) = src.text_variables.get(i) else {
                targets.insert(i, VarTarget::Text(String::new()));
                continue;
            };
            if let Some(here) = self.variable(&v.name) {
                targets.insert(i, VarTarget::Index(here));
            } else if self.text_variables.len() < VAR_MAX && !outside.contains(&self.text_variables.len()) {
                self.text_variables.push(v.clone());
                targets.insert(i, VarTarget::Index(self.text_variables.len() - 1));
            } else if matches!(v.kind, VarKind::RunningHeader { .. } | VarKind::LastPageNumber { section: true }) {
                return Err(DocError::Invalid(format!("too many variables to paste `{}`; its value depends on the page", v.name)));
            } else {
                let text = src.variable_value(i, Some(0)).unwrap_or_default().chars().filter(|c| !('\u{E000}'..='\u{E1FF}').contains(c)).collect();
                targets.insert(i, VarTarget::Text(text));
            }
        }
        remap_vars(slice, &targets, 0)?;
        for id in ids {
            if let Some(st) = self.stories.get_mut(&id)
                && story_has_target(st, &targets, 0)?
            {
                remap_vars(std::sync::Arc::make_mut(st), &targets, 0)?;
            }
        }
        Ok(())
    }
}

/// Where a pasted instance marker goes: another variable index here, or plain text when the
/// document has no free variable index.
enum VarTarget {
    Index(usize),
    Text(String),
}

/// Nesting limit for tables and notes in pasted text (hostile documents).
const MAX_PASTED_DEPTH: usize = 32;

fn too_deep() -> DocError {
    DocError::Invalid("pasted text nests tables or notes too deeply".into())
}

fn collect_var_refs(st: &Story, depth: usize, out: &mut BTreeSet<usize>) -> Result<(), DocError> {
    if depth > MAX_PASTED_DEPTH {
        return Err(too_deep());
    }
    out.extend(st.text.chars().filter_map(var_index));
    for t in st.tables.values() {
        for c in &t.cells {
            collect_var_refs(&c.text, depth + 1, out)?;
        }
    }
    for n in st.notes.iter().chain(st.endnotes.iter()) {
        collect_var_refs(&n.text, depth + 1, out)?;
    }
    Ok(())
}

fn text_has_target(text: &str, targets: &HashMap<usize, VarTarget>) -> bool {
    text.chars().filter_map(var_index).any(|i| targets.contains_key(&i))
}

fn story_has_target(st: &Story, targets: &HashMap<usize, VarTarget>, depth: usize) -> Result<bool, DocError> {
    if depth > MAX_PASTED_DEPTH {
        return Err(too_deep());
    }
    if text_has_target(&st.text, targets) {
        return Ok(true);
    }
    for t in st.tables.values() {
        for c in &t.cells {
            if story_has_target(&c.text, targets, depth + 1)? {
                return Ok(true);
            }
        }
    }
    for n in st.notes.iter().chain(st.endnotes.iter()) {
        if story_has_target(&n.text, targets, depth + 1)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Remap the variable instance markers in `st`'s text, its table cells and notes. An index target
/// keeps the text's length; a plain text target replaces the marker with that text.
fn remap_vars(st: &mut Story, targets: &HashMap<usize, VarTarget>, depth: usize) -> Result<(), DocError> {
    if depth > MAX_PASTED_DEPTH {
        return Err(too_deep());
    }
    if text_has_target(&st.text, targets) {
        let flatten = st.text.chars().filter_map(var_index).any(|i| matches!(targets.get(&i), Some(VarTarget::Text(_))));
        if flatten {
            let mut edits: Vec<(usize, usize, String)> = Vec::new();
            for (pos, c) in st.text.char_indices() {
                let Some(i) = var_index(c) else { continue };
                let Some(target) = targets.get(&i) else { continue };
                let replacement = match target {
                    VarTarget::Index(j) => var_char(*j).map_or_else(String::new, |c| c.to_string()),
                    VarTarget::Text(t) => t.clone(),
                };
                edits.push((pos, pos + c.len_utf8(), replacement));
            }
            for (a, b, text) in edits.into_iter().rev() {
                st.replace(a..b, &text);
            }
        } else {
            let text: String = st
                .text
                .chars()
                .map(|c| match var_index(c) {
                    Some(i) => match targets.get(&i) {
                        Some(VarTarget::Index(j)) => var_char(*j).unwrap_or(c),
                        _ => c,
                    },
                    None => c,
                })
                .collect();
            if text != st.text {
                st.text = text;
                st.rev = st.rev.wrapping_add(1);
            }
        }
    }
    for t in st.tables.values_mut() {
        let mut any = false;
        for c in &t.cells {
            if story_has_target(&c.text, targets, depth + 1)? {
                any = true;
                break;
            }
        }
        if any {
            for c in &mut std::sync::Arc::make_mut(t).cells {
                remap_vars(&mut c.text, targets, depth + 1)?;
            }
        }
    }
    for n in st.notes.iter_mut().chain(st.endnotes.iter_mut()) {
        if story_has_target(&n.text, targets, depth + 1)? {
            remap_vars(&mut std::sync::Arc::make_mut(n).text, targets, depth + 1)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_date_requires_colon_separator() {
        assert_eq!(parse_iso_date("2019-12-16T09:48:00Z"), Some(1_576_489_680));
        assert_eq!(parse_iso_date("2019-12-16T09x48:00Z"), None);
    }

    #[test]
    fn dates() {
        // 2026-10-01 14:05 UTC
        let t = 1_790_863_500;
        assert_eq!(format_date(t, "yyyy-MM-dd HH:mm"), "2026-10-01 14:05");
        assert_eq!(format_date(t, "MMMM d, yyyy h:mm aa"), "October 1, 2026 2:05 PM");
        assert_eq!(format_date(0, "MM/dd/yy"), "01/01/70");
        assert_eq!(format_date(951_782_400, "yyyy-MM-dd"), "2000-02-29");
    }

    #[test]
    fn dates_beyond_chrono_range() {
        // Past `NaiveDate`'s ±262143 the 400-year cycles carry the year; the clock can reach this,
        // so keep the proleptic Gregorian date the old formula gave rather than the epoch, on both
        // sides of the epoch. Values from the pre-chrono formula, through the public `format_date`.
        assert_eq!(format_date(10_000_000_000_000, "yyyy-MM-dd HH:mm"), "318857-05-20 17:46");
        assert_eq!(format_date(-8_334_659_289_600, "yyyy-MM-dd"), "-262145-03-01");
        // `days_from_civil` is exact and inverts `civil` past the range, both sides.
        for (y, m, d, days) in
            [(262_144i64, 1u32, 1u32, 95_026_602i64), (300_000, 6, 15, 108_853_388), (-262_145, 3, 1, -96_465_964), (-300_000, 2, 29, -110_292_219)]
        {
            assert_eq!(days_from_civil(y, m, d), days, "{y}-{m}-{d}");
            assert_eq!(civil(days), (y, m, d), "{days}");
        }
        // The extremes must not overflow or panic (i128 intermediates).
        let _ = (civil(i64::MAX), civil(i64::MIN), days_from_civil(i64::MAX, 12, 31), days_from_civil(i64::MIN, 1, 1));
        // A day past the end of its month carries over, as before chrono, instead of reading as 1970.
        assert_eq!(days_from_civil(2019, 2, 30), days_from_civil(2019, 3, 2));
        assert_eq!(days_from_civil(2024, 2, 30), days_from_civil(2024, 3, 1));
        assert_eq!(days_from_civil(2019, 4, 31), days_from_civil(2019, 5, 1));
        assert_eq!(parse_iso_date("2019-02-30"), Some(1_551_484_800));
        assert_eq!(parse_iso_date("2019-02-30T09:48:02Z"), parse_iso_date("2019-03-02T09:48:02Z"));
    }

    #[test]
    fn iso_dates() {
        assert_eq!(parse_iso_date("2026-10-01T14:05:00Z"), Some(1_790_863_500));
        assert_eq!(parse_iso_date("2026-10-01T16:05:00+02:00"), Some(1_790_863_500));
        assert_eq!(parse_iso_date("2026-10-01T09:05-05:00"), Some(1_790_863_500));
        assert_eq!(parse_iso_date("2000-02-29"), Some(951_782_400));
        assert_eq!(parse_iso_date("2019-12-16T09:48:02.5+01:00").map(|t| format_date(t, "MM/dd/yy HH:mm")), Some("12/16/19 08:48".into()));
        for bad in ["", "2019", "2019-13-01", "2019-12-16T25:00", "2019-12-16T09:48+0x", "２０１９-12-16"] {
            assert_eq!(parse_iso_date(bad), None, "{bad}");
        }
    }

    #[test]
    fn iso_date_rejects_malformed_zone() {
        for bad in [
            "2019-12-16T09:48:02+-5:00",
            "2019-12-16T09:48:02+05:+30",
            "2019-12-16T09:48:02+24:00",
            "2019-12-16T09:48:02+05:60",
            "2019-12-16T09:48:02+05::30",
            "2019-12-16T09:48:02+05:",
            "2019-12-16T09:48:02+053",
            "2019-12-16T09:48:02+05:3",
        ] {
            assert_eq!(parse_iso_date(bad), None, "{bad}");
        }
    }

    #[test]
    fn chars() {
        assert_eq!(var_index(var_char(3).unwrap()), Some(3));
        assert_eq!(var_index('\u{E000}'), None);
    }
}
