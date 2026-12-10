use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::rc::Rc;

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

/// Dictionary entries and form visits the Type 3 walk may spend before it gives up: the file may be hostile.
const MAX_TYPE3_WORK: usize = 200_000;
// A font's name comes from the file: only this much of it is read, and less is shown.
const MAX_NAME_BYTES: usize = 512;
const MAX_NAME_CHARS: usize = 100;

/// What one resource scope lists: the names of its Type 3 fonts, and its XObjects.
struct Scope {
    fonts: Vec<String>,
    x_objects: Vec<ObjectIdentifier>,
}

struct Type3Walk<'a> {
    file: &'a craft_pdf::syntax::Pdf,
    work: usize,
    limit: usize,
    // What referenced names and dictionaries hold. See `Type3Walk::name`.
    names: HashMap<ObjectIdentifier, Option<Name<'a>>>,
    dicts: HashMap<ObjectIdentifier, Option<Dict<'a>>>,
    // Objects looked up. Tests count them, as what a lookup costs isn't seen in what it returns.
    #[cfg(test)]
    reads: usize,
    // Each font and XObject is read once. `None`: not a Type 3 font, or not a form.
    fonts: HashMap<ObjectIdentifier, Option<String>>,
    forms: HashMap<ObjectIdentifier, Option<Rc<Scope>>>,
    // The names reached from the XObjects a page lists, so pages listing the same ones walk them once.
    reached: HashMap<Vec<ObjectIdentifier>, Rc<BTreeSet<String>>>,
}

impl<'a> Type3Walk<'a> {
    fn new(file: &'a craft_pdf::syntax::Pdf, limit: usize) -> Self {
        Self {
            file,
            work: 0,
            limit,
            names: HashMap::new(),
            dicts: HashMap::new(),
            #[cfg(test)]
            reads: 0,
            fonts: HashMap::new(),
            forms: HashMap::new(),
            reached: HashMap::new(),
        }
    }

    fn count_read(&mut self) {
        #[cfg(test)]
        {
            self.reads += 1;
        }
    }

    fn spend(&mut self, n: usize) -> Option<()> {
        self.work += n;
        (self.work <= self.limit).then_some(())
    }

    /// Long names and dictionaries cost by the length: the file can have one read again for every
    /// page. Ordinary ones are free. `None` when the work limit is passed, as for the methods below.
    fn spend_bytes(&mut self, bytes: usize) -> Option<()> {
        self.spend(bytes / MAX_NAME_BYTES)
    }

    /// The name under `key`. A referenced one is looked up once, by its number: finding it can
    /// mean passing a long comment or a whole object of another kind, which what comes back
    /// doesn't show, and the file can refer to it from every page.
    fn name<'d>(&mut self, dict: &Dict<'d>, key: &[u8]) -> Option<Option<Name<'d>>>
    where
        'a: 'd,
    {
        let name: Option<Name<'d>> = match dict.get_ref(key).map(ObjectIdentifier::from) {
            Some(id) => match self.names.get(&id) {
                Some(done) => done.clone(),
                None => {
                    self.count_read();
                    let name = self.file.xref().get::<Name<'a>>(id);
                    self.names.insert(id, name.clone());
                    name
                }
            },
            None => dict.get::<Name<'d>>(key),
        };
        self.spend_bytes(name.as_ref().map_or(0, |n| n.len()))?;
        Some(name)
    }

    /// The dictionary under `key`, looked up as `name` does.
    fn dict<'d>(&mut self, dict: &Dict<'d>, key: &[u8]) -> Option<Option<Dict<'d>>>
    where
        'a: 'd,
    {
        let found: Option<Dict<'d>> = match dict.get_ref(key).map(ObjectIdentifier::from) {
            Some(id) => match self.dicts.get(&id) {
                Some(done) => done.clone(),
                None => {
                    self.count_read();
                    let found = self.file.xref().get::<Dict<'a>>(id);
                    self.dicts.insert(id, found.clone());
                    found
                }
            },
            None => dict.get::<Dict<'d>>(key),
        };
        self.spend_bytes(found.as_ref().map_or(0, |d| d.data().len()))?;
        Some(found)
    }

    /// How to call a font in a message, if it is a Type 3 font.
    fn type3_name<'d>(&mut self, font: &Dict<'d>, id: Option<ObjectIdentifier>) -> Option<Option<String>>
    where
        'a: 'd,
    {
        self.spend_bytes(font.data().len())?;
        if self.name(font, b"Subtype")?.as_deref() != Some(b"Type3") {
            return Some(None);
        }
        let mut shown = match self.dict(font, b"FontDescriptor")? {
            Some(descriptor) => self.name(&descriptor, b"FontName")?.and_then(|n| readable(&n)),
            None => None,
        };
        for key in [b"Name".as_slice(), b"BaseFont"] {
            if shown.is_none() {
                shown = self.name(font, key)?.and_then(|n| readable(&n));
            }
        }
        Some(Some(shown.unwrap_or_else(|| id.map_or_else(|| "(unnamed)".to_string(), |id| format!("(unnamed, object {})", id.obj_number)))))
    }

    fn scope(&mut self, fonts: &Dict<'_>, x_objects: &Dict<'_>) -> Option<Scope> {
        let mut scope = Scope { fonts: Vec::new(), x_objects: Vec::new() };
        let file = self.file;
        for key in fonts.keys() {
            self.spend(1)?;
            self.spend_bytes(key.len())?;
            let id: Option<ObjectIdentifier> = fonts.get_ref(&*key).map(Into::into);
            let name = match id.and_then(|id| self.fonts.get(&id)) {
                Some(done) => done.clone(),
                None => {
                    // An indirect font is looked up by its number alone, as a form is below, so what
                    // is kept for it doesn't depend on which resources listed it first.
                    let font = match id {
                        Some(id) => {
                            self.count_read();
                            file.xref().get::<Dict<'_>>(id)
                        }
                        None => fonts.get::<Dict<'_>>(&*key),
                    };
                    let name = match font {
                        Some(font) => self.type3_name(&font, id)?,
                        None => None,
                    };
                    if let Some(id) = id {
                        self.fonts.insert(id, name.clone());
                    }
                    name
                }
            };
            scope.fonts.extend(name);
        }
        for key in x_objects.keys() {
            self.spend(1)?;
            self.spend_bytes(key.len())?;
            scope.x_objects.extend(x_objects.get_ref(&*key).map(ObjectIdentifier::from));
        }
        Some(scope)
    }

    /// What the XObject lists, if it is a form. It is looked up by its number alone: the reader refuses
    /// a reference back to an object it came through, so read from the form that lists it, what a
    /// form in a cycle seems to hold would depend on the way there.
    fn form(&mut self, id: ObjectIdentifier) -> Option<Option<Rc<Scope>>> {
        if let Some(done) = self.forms.get(&id) {
            return Some(done.clone());
        }
        let file = self.file;
        let mut form = None;
        self.count_read();
        if let Some(stream) = file.xref().get::<Stream<'_>>(id)
            && self.name(stream.dict(), b"Subtype")?.as_deref() == Some(b"Form")
        {
            let res = self.dict(stream.dict(), b"Resources")?.unwrap_or_default();
            let fonts = self.dict(&res, b"Font")?.unwrap_or_default();
            let x_objects = self.dict(&res, b"XObject")?.unwrap_or_default();
            form = Some(Rc::new(self.scope(&fonts, &x_objects)?));
        }
        self.forms.insert(id, form.clone());
        Some(form)
    }

    /// The names in the forms among `roots` and in the forms those list, `MAX_DEPTH` forms deep.
    /// Breadth first, so each form counts at its shallowest depth, in whatever order they are listed.
    fn reach(&mut self, mut roots: Vec<ObjectIdentifier>) -> Option<Rc<BTreeSet<String>>> {
        roots.sort_by_key(|id| (id.obj_number, id.gen_number));
        roots.dedup();
        if let Some(done) = self.reached.get(&roots) {
            return Some(done.clone());
        }
        let mut names = BTreeSet::new();
        let mut seen: HashSet<ObjectIdentifier> = roots.iter().copied().collect();
        let mut level = roots.clone();
        for _ in 0..MAX_DEPTH {
            let mut next = Vec::new();
            for id in level {
                self.spend(1)?;
                let Some(form) = self.form(id)? else { continue };
                self.spend(form.fonts.len() + form.x_objects.len())?;
                names.extend(form.fonts.iter().cloned());
                next.extend(form.x_objects.iter().copied().filter(|&child| seen.insert(child)));
            }
            level = next;
        }
        let names = Rc::new(names);
        self.reached.insert(roots, names.clone());
        Some(names)
    }

    /// The walk over all pages, giving what `type3_fonts` returns.
    fn pages(&mut self) -> Option<Vec<(String, Vec<usize>)>> {
        let file = self.file;
        let mut found: Vec<(String, Vec<usize>)> = Vec::new();
        let mut index: HashMap<String, usize> = HashMap::new();
        for (i, page) in file.pages().iter().enumerate() {
            self.spend(1)?;
            let res = page.resources();
            let own = self.scope(&res.fonts, &res.x_objects)?;
            let reached = self.reach(own.x_objects)?;
            self.spend(reached.len())?;
            let mut names: BTreeSet<String> = own.fonts.into_iter().collect();
            names.extend(reached.iter().cloned());
            for name in names {
                let at = *index.entry(name.clone()).or_insert_with(|| {
                    found.push((name, Vec::new()));
                    found.len() - 1
                });
                if let Some((_, pages)) = found.get_mut(at) {
                    pages.push(i + 1);
                }
            }
        }
        Some(found)
    }
}

/// A name from the file without its subset tag or control characters, cut short. `None` if nothing is left.
fn readable(name: &[u8]) -> Option<String> {
    let name = String::from_utf8_lossy(name.get(..MAX_NAME_BYTES).unwrap_or(name));
    // A subset tag is six capitals and a plus sign.
    let name = match name.split_once('+') {
        Some((tag, rest)) if tag.len() == 6 && tag.bytes().all(|b| b.is_ascii_uppercase()) => rest,
        _ => &name,
    };
    // Line separators and direction overrides would garble the message as control characters do.
    let mut chars =
        name.chars().filter(|&c| !c.is_control() && !matches!(c, '\u{2028}' | '\u{2029}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'));
    let mut shown: String = chars.by_ref().take(MAX_NAME_CHARS).collect();
    if chars.next().is_some() {
        shown.push('…');
    }
    (!shown.is_empty()).then_some(shown)
}

/// The Type 3 fonts listed in the pages' resources and in those of the forms listed there, each with
/// the 1-based pages that list it, ordered by first such page and then name.
/// `None` when the file is too large to walk within the limit.
pub(super) fn type3_fonts(file: &craft_pdf::syntax::Pdf) -> Option<Vec<(String, Vec<usize>)>> {
    type3_fonts_within(file, MAX_TYPE3_WORK)
}

fn type3_fonts_within(file: &craft_pdf::syntax::Pdf, limit: usize) -> Option<Vec<(String, Vec<usize>)>> {
    Type3Walk::new(file, limit).pages()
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
