//! Text variables (Type → Text Variables): named values inserted into stories as a single
//! character (`U+E100 + index`) and resolved at composition, per page where it matters.

use serde::{Deserialize, Serialize};

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::{DocError, Document, Story};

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

impl TextVariable {
    /// Whether `other` is of the same type, whatever its settings and text.
    fn same_type(&self, other: &TextVariable) -> bool {
        match (&self.kind, &other.kind) {
            (VarKind::Imported { variable_type: a, .. }, VarKind::Imported { variable_type: b, .. }) => a == b,
            (a, b) => std::mem::discriminant(a) == std::mem::discriminant(b),
        }
    }
}

/// Nesting limit for tables in cells and notes (hostile documents).
const MAX_DEPTH: usize = 32;

/// Collects the variable indices of the instances in `st` and in its tables' cells and its notes.
pub(crate) fn used_variables(st: &Story, depth: usize, used: &mut BTreeSet<usize>) {
    if depth > MAX_DEPTH {
        return;
    }
    used.extend(st.text.chars().filter_map(var_index));
    for c in st.tables.values().flat_map(|t| &t.cells) {
        used_variables(&c.text, depth + 1, used);
    }
    for n in st.notes.iter().chain(&st.endnotes) {
        used_variables(&n.text, depth + 1, used);
    }
}

/// Like [`used_variables`], but an error when the story nests tables or notes deeper than the
/// scan reaches: a marker the scan cannot see must not be left at its source index or get a
/// pasted definition.
pub(crate) fn used_variables_checked(st: &Story, depth: usize, used: &mut BTreeSet<usize>) -> Result<(), DocError> {
    if depth > MAX_DEPTH {
        return Err(DocError::Invalid("pasted text nests tables or notes too deeply".into()));
    }
    used.extend(st.text.chars().filter_map(var_index));
    for c in st.tables.values().flat_map(|t| &t.cells) {
        used_variables_checked(&c.text, depth + 1, used)?;
    }
    for n in st.notes.iter().chain(&st.endnotes) {
        used_variables_checked(&n.text, depth + 1, used)?;
    }
    Ok(())
}

/// Gives the instances [`used_variables`] finds in `st` the variable indices `map` has for theirs.
/// Tables and notes without one stay shared. Every instance is three bytes long, so text
/// positions stay as they are.
pub(crate) fn renumber_variables(st: &mut Story, map: &BTreeMap<usize, usize>, depth: usize) {
    let holds = |st: &Story| {
        let mut used = BTreeSet::new();
        used_variables(st, depth, &mut used);
        used.iter().any(|i| map.contains_key(i))
    };
    if map.is_empty() || !holds(st) {
        return;
    }
    let renumbered = |c: char| var_index(c).and_then(|i| var_char(*map.get(&i)?)).unwrap_or(c);
    st.text = st.text.chars().map(renumbered).collect();
    for t in st.tables.values_mut().filter(|t| t.cells.iter().any(|c| holds(&c.text))) {
        Arc::make_mut(t).cells.iter_mut().for_each(|c| renumber_variables(&mut c.text, map, depth + 1));
    }
    for n in st.notes.iter_mut().chain(&mut st.endnotes).filter(|n| holds(&n.text)) {
        renumber_variables(&mut Arc::make_mut(n).text, map, depth + 1);
    }
    st.rev = st.rev.wrapping_add(1);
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
                // The document's own pages, also while parent pages are laid out after them to print.
                let n = self.laid_parent_pages().start;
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

    /// This document's variables for the variables `used` of `src`, whose text is pasted here, as
    /// a map of the indices that differ: the variable this document has of the same name and type,
    /// else `src`'s definition, added. Where the name is taken by another type the definition gets
    /// a free name that no variable in `used` has, and a later paste finds it again. An index
    /// `src` has no variable for gets one that this document has none for either. `reserved`
    /// holds indices named by markers in other stories that have no definition here; a new
    /// definition must not land on one, or it would bind that marker. An error when this
    /// document has no room for a definition.
    pub(crate) fn adopt_variables(
        &mut self,
        src: &Document,
        used: &BTreeSet<usize>,
        reserved: &BTreeSet<usize>,
    ) -> Result<BTreeMap<usize, usize>, DocError> {
        let wanted: Vec<(usize, &TextVariable)> = used.iter().filter_map(|&i| Some((i, src.text_variables.get(i)?))).collect();
        // What this document has, before any definition is added.
        let mut map: BTreeMap<usize, usize> = wanted.iter().filter_map(|&(i, v)| Some((i, self.variable_like(i, v)?))).collect();
        for (i, v) in wanted.iter().copied() {
            if map.contains_key(&i) {
                continue;
            }
            if self.text_variables.len() >= VAR_MAX {
                let msg = format!("the text variable \"{}\" can't come along: this document already has {VAR_MAX} text variables", v.name);
                return Err(DocError::Invalid(msg));
            }
            if reserved.contains(&self.text_variables.len()) {
                let msg = format!("the text variable \"{}\" can't come along: another story already uses its variable place", v.name);
                return Err(DocError::Invalid(msg));
            }
            let taken = |n: &str| self.variable(n).is_some() || (n != v.name && wanted.iter().any(|(_, w)| w.name == n));
            let name = crate::Styles::unique_name(taken, &v.name);
            self.text_variables.push(TextVariable { name, ..v.clone() });
            map.insert(i, self.text_variables.len() - 1);
        }
        let n = self.text_variables.len();
        map.extend(used.iter().filter(|&&i| i >= src.text_variables.len() && i < n && n < VAR_MAX).map(|&i| (i, VAR_MAX - 1)));
        map.retain(|from, to| from != to);
        Ok(map)
    }

    /// This document's variable for `v`, variable `i` of another document: `v` itself, at the same
    /// index in the same document or a copy of it; the one of its name and type; or, where another
    /// type has the name, `v`'s definition under a numbered name that an earlier paste gave it.
    fn variable_like(&self, i: usize, v: &TextVariable) -> Option<usize> {
        let k = self.variable(&v.name)?;
        if self.text_variables.get(i) == Some(v) {
            return Some(i);
        }
        if self.text_variables[k].same_type(v) {
            return Some(k);
        }
        let numbered = |name: &str| name.strip_prefix(&v.name).and_then(|n| n.strip_prefix(' ')).is_some_and(|n| n.parse::<usize>().is_ok());
        self.text_variables.iter().position(|x| numbered(&x.name) && TextVariable { name: v.name.clone(), ..x.clone() } == *v)
    }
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
