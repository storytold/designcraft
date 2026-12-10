use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use craft_pdf::syntax::content::UntypedIter;
use craft_pdf::syntax::object::{Array, Dict, Name, Object, ObjectIdentifier, Stream};
use craft_pdf::syntax::page::Resources;

use super::MAX_DEPTH;

#[cfg(test)]
mod tests;

// The file may be hostile, so the scan is bounded. `q`, `Tf`, `Do` and the text-showing operators read
// dictionaries or grow memory; the others only need parsing, so a long book may have far more of them.
const MAX_COSTLY_OPERATIONS: usize = 100_000;
const MAX_OPERATIONS: usize = 2_000_000;
// Past `MAX_COSTLY_OPERATIONS` of any kind, the scan reads only this much more content.
const MAX_LONG_SCAN_BYTES: usize = 64 << 20;
const LIMIT_WARNING: &str = "font scan operation limit reached: PDF/X-4 font embedding checks are incomplete";
const DEPTH_WARNING: &str = "font scan nesting depth limit reached: PDF/X-4 font embedding checks are incomplete";

pub(super) fn unembedded_fonts(pdf: &[u8]) -> Vec<String> {
    let Ok(file) = craft_pdf::syntax::Pdf::new(pdf.to_vec()) else { return Vec::new() };
    let mut found: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut scan = FontScan::default();
    for (i, page) in file.pages().iter().enumerate() {
        scan.font = None;
        scan.mode = 0;
        if let Some(content) = page.page_stream() {
            scan.content(content, page.resources(), 0);
        }
        for name in std::mem::take(&mut scan.found) {
            found.entry(name).or_default().push(i + 1);
        }
        if scan.limited {
            break;
        }
    }
    let mut warnings: Vec<String> = found
        .into_iter()
        .map(|(name, pages)| {
            let list: Vec<String> = pages.iter().take(10).map(ToString::to_string).collect();
            let more = if pages.len() > 10 { ", …" } else { "" };
            let s = if pages.len() == 1 { "" } else { "s" };
            format!("the font {name} isn't embedded (page{s} {}{more}): PDF/X-4 needs every font used for visible text embedded", list.join(", "))
        })
        .collect();
    if scan.limited {
        warnings.push(LIMIT_WARNING.to_string());
    }
    if scan.depth_limited {
        warnings.push(DEPTH_WARNING.to_string());
    }
    warnings
}

/// Dictionary entries and form results the Type 3 walk may read before it gives up: the file may be hostile.
const MAX_TYPE3_WORK: usize = 200_000;

struct Type3Walk {
    work: usize,
    limit: usize,
    active: HashSet<ObjectIdentifier>,
    // A form's names, found once however many pages draw it.
    memo: HashMap<ObjectIdentifier, Vec<String>>,
    // Set when a form cycle was cut: the names found meanwhile may be incomplete, so aren't memoized.
    cut: bool,
}

impl Type3Walk {
    fn spend(&mut self, n: usize) -> Option<()> {
        self.work += n;
        (self.work <= self.limit).then_some(())
    }

    /// The Type 3 fonts named by one resource scope's own font and XObject dictionaries, and by the forms
    /// it draws. `None` when the work limit is passed.
    fn names(&mut self, fonts: &Dict<'_>, x_objects: &Dict<'_>, depth: usize) -> Option<Vec<String>> {
        let mut out: Vec<String> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        for key in fonts.keys() {
            self.spend(1)?;
            let Some(font) = fonts.get::<Dict<'_>>(&*key) else { continue };
            if font.get::<Name<'_>>(b"Subtype").as_deref() != Some(b"Type3") {
                continue;
            }
            let raw = font.get::<Name<'_>>(b"Name").or_else(|| font.get::<Name<'_>>(b"BaseFont")).map(|n| n.as_str().to_string());
            // A subset tag is six capitals and a plus sign.
            let name = raw.map_or_else(
                || "(unnamed)".to_string(),
                |n| match n.split_once('+') {
                    Some((tag, rest)) if tag.len() == 6 && tag.bytes().all(|b| b.is_ascii_uppercase()) => rest.to_string(),
                    _ => n,
                },
            );
            if seen.insert(name.clone()) {
                out.push(name);
            }
        }
        for key in x_objects.keys() {
            self.spend(1)?;
            let Some(form) = x_objects.get::<Stream<'_>>(&*key) else { continue };
            if form.dict().get::<Name<'_>>(b"Subtype").as_deref() != Some(b"Form") {
                continue;
            }
            let id = form.obj_id();
            let inner = if let Some(done) = self.memo.get(&id) {
                done.clone()
            } else if depth >= MAX_DEPTH || !self.active.insert(id) {
                self.cut = true;
                continue;
            } else {
                let cut_before = std::mem::replace(&mut self.cut, false);
                let res = form.dict().get::<Dict<'_>>(b"Resources").unwrap_or_default();
                let result =
                    self.names(&res.get::<Dict<'_>>(b"Font").unwrap_or_default(), &res.get::<Dict<'_>>(b"XObject").unwrap_or_default(), depth + 1);
                self.active.remove(&id);
                let names = result?;
                if !self.cut {
                    self.memo.insert(id, names.clone());
                }
                self.cut |= cut_before;
                names
            };
            self.spend(inner.len())?;
            for name in inner {
                if seen.insert(name.clone()) {
                    out.push(name);
                }
            }
        }
        Some(out)
    }
}

/// The Type 3 fonts the pages' resources (and the forms they draw) name, each with the 1-based
/// pages it is named on, in order of first use. The name is the font's own, without its subset tag.
/// `None` when the file is too large to walk within the limit.
pub(super) fn type3_fonts(file: &craft_pdf::syntax::Pdf) -> Option<Vec<(String, Vec<usize>)>> {
    type3_fonts_within(file, MAX_TYPE3_WORK)
}

fn type3_fonts_within(file: &craft_pdf::syntax::Pdf, limit: usize) -> Option<Vec<(String, Vec<usize>)>> {
    let mut walk = Type3Walk { work: 0, limit, active: HashSet::new(), memo: HashMap::new(), cut: false };
    let mut found: Vec<(String, Vec<usize>)> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    for (i, page) in file.pages().iter().enumerate() {
        walk.spend(1)?;
        let res = page.resources();
        for name in walk.names(&res.fonts, &res.x_objects, 0)? {
            let at = *index.entry(name.clone()).or_insert_with(|| {
                found.push((name, Vec::new()));
                found.len() - 1
            });
            found[at].1.push(i + 1);
        }
    }
    Some(found)
}

fn font_embedded(font: &Dict<'_>) -> bool {
    let descriptor = match font.get::<Name<'_>>(b"Subtype").as_deref() {
        Some(b"Type3") => return true,
        Some(b"Type0") => {
            font.get::<Array<'_>>(b"DescendantFonts").and_then(|a| a.iter::<Dict<'_>>().next()).and_then(|d| d.get::<Dict<'_>>(b"FontDescriptor"))
        }
        _ => font.get::<Dict<'_>>(b"FontDescriptor"),
    };
    descriptor.is_some_and(|d| d.contains_key(b"FontFile") || d.contains_key(b"FontFile2") || d.contains_key(b"FontFile3"))
}

#[derive(Default)]
struct FontScan<'a> {
    found: BTreeSet<String>,
    active: HashSet<ObjectIdentifier>,
    path: Vec<ObjectIdentifier>,
    completed: HashMap<FormContext<'a>, BTreeSet<String>>,
    font: Option<Dict<'a>>,
    mode: i32,
    operations: usize,
    costly_operations: usize,
    // Content read since passing `MAX_COSTLY_OPERATIONS` operators.
    long_scan_bytes: usize,
    limited: bool,
    // A form nested too deeply to follow. The scan goes on (unlike `limited`), and the flag is
    // never cleared, so a memoized subtree that was cut short can't hide it.
    depth_limited: bool,
}

// Forms inherit text state and missing resource names. Depth and ancestors also affect
// which descendants the depth/cycle guards permit; only identical contexts may share results.
#[derive(Hash, PartialEq, Eq)]
struct FormContext<'a> {
    form: ObjectIdentifier,
    font: Option<&'a [u8]>,
    mode: i32,
    resources: Vec<(&'a [u8], &'a [u8])>,
    ancestors: Vec<ObjectIdentifier>,
}

impl<'a> FontScan<'a> {
    fn over_budget(&self) -> bool {
        self.costly_operations > MAX_COSTLY_OPERATIONS || self.operations > MAX_OPERATIONS || self.long_scan_bytes > MAX_LONG_SCAN_BYTES
    }

    fn content(&mut self, data: &[u8], res: &Resources<'a>, depth: usize) {
        if depth > MAX_DEPTH {
            return;
        }
        if self.operations > MAX_COSTLY_OPERATIONS {
            self.long_scan_bytes = self.long_scan_bytes.saturating_add(data.len());
        }
        if self.over_budget() {
            self.limited = true;
            return;
        }
        let mut saved = Vec::new();
        let mut ops = UntypedIter::new(data);
        while let Some(op) = ops.next() {
            let operator: &[u8] = op.operator;
            self.operations += 1;
            self.costly_operations += usize::from(matches!(operator, b"q" | b"Tf" | b"Do" | b"Tj" | b"TJ" | b"'" | b"\""));
            if self.over_budget() {
                self.limited = true;
                return;
            }
            match operator {
                b"q" => saved.push((self.font.clone(), self.mode)),
                b"Q" => {
                    if let Some(state) = saved.pop() {
                        (self.font, self.mode) = state;
                    }
                }
                b"Tf" => self.font = op.operands().next().cloned().and_then(Object::into_name).and_then(|n| res.get_font(&n)),
                b"Tr" => {
                    if let Some(mode) = op.operands().next().cloned().and_then(|n| i32::try_from(n).ok()) {
                        self.mode = mode;
                    }
                }
                b"Tj" | b"TJ" | b"'" | b"\"" if self.mode != 3 => {
                    if let Some(font) = self.font.as_ref().filter(|f| !font_embedded(f)) {
                        let name = font.get::<Name<'_>>(b"BaseFont").map_or_else(|| "(unnamed)".to_string(), |n| n.as_str().to_string());
                        self.found.insert(name);
                    }
                }
                b"Do" => {
                    let xo = op.operands().last().cloned().and_then(Object::into_name).and_then(|n| res.get_x_object(&n));
                    if let Some(form) = xo.filter(|x| x.dict().get::<Name<'_>>(b"Subtype").as_deref() == Some(b"Form"))
                        && (depth < MAX_DEPTH || {
                            // A form already being scanned is a cycle: it can't hide new content.
                            self.depth_limited |= !self.active.contains(&form.obj_id());
                            false
                        })
                        && self.active.insert(form.obj_id())
                        && self.scan_form(form, res, depth)
                    {
                        return;
                    }
                }
                _ => {}
            }
        }
    }

    /// Scans a form XObject the caller has marked active. Returns `true` when the operation
    /// limit stopped the scan, so the caller must stop too.
    fn scan_form(&mut self, form: Stream<'a>, res: &Resources<'a>, depth: usize) -> bool {
        let mut resources = Vec::new();
        let mut parent = Some(res);
        while let Some(r) = parent {
            resources.push((r.fonts.data(), r.x_objects.data()));
            parent = r.parent();
        }
        let key =
            FormContext { form: form.obj_id(), font: self.font.as_ref().map(Dict::data), mode: self.mode, resources, ancestors: self.path.clone() };
        if let Some(found) = self.completed.get(&key) {
            self.found.extend(found.iter().cloned());
            self.active.remove(&form.obj_id());
            return false;
        }
        let inner = Resources::from_parent(form.dict().get::<Dict<'_>>(b"Resources").unwrap_or_default(), res.clone());
        let state = (self.font.clone(), self.mode);
        let outer_found = std::mem::take(&mut self.found);
        self.path.push(form.obj_id());
        if let Ok(data) = form.decoded() {
            self.content(&data, &inner, depth + 1);
        }
        self.path.pop();
        if !self.limited {
            self.completed.insert(key, self.found.clone());
        }
        self.found.extend(outer_found);
        (self.font, self.mode) = state;
        self.active.remove(&form.obj_id());
        self.limited
    }
}
