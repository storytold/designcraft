//! MathType (MTEF) extraction from placed EPS, PDF, and SVG files, MTEF v5 binary parsing,
//! and translation to DesignCraft's LaTeX equation representation.

const MAX_MTEF_BYTES: usize = 1024 * 1024;
const MAX_LATEX_BYTES: usize = 64 * 1024;
const MAX_RECORDS: usize = 65_536;
const MAX_EMBELLS: usize = 16;
const MAX_NESTING: usize = super::MAX_NESTING;

/// MTEF v5 logical typeface indices (`fnTEXT = 1`, `fnFUNCTION = 2`).
const FN_TEXT: i16 = 1;
const FN_FUNCTION: i16 = 2;

/// Extract raw MTEF binary bytes from a placed graphic given its MIME type, file bytes, and PDF page (0-based).
pub fn extract_mtef(mime: &str, bytes: &[u8], pdf_page: usize) -> Option<Vec<u8>> {
    if mime == "application/postscript" || designcraft_images::is_eps(bytes) {
        return extract_mtef_from_eps(bytes);
    }
    if mime == "application/pdf" || bytes.starts_with(b"%PDF") {
        return extract_mtef_from_pdf(bytes, pdf_page);
    }
    if mime == "image/svg+xml" || bytes.windows(4).take(512).any(|w| w.eq_ignore_ascii_case(b"<svg")) {
        return extract_mtef_from_svg(bytes);
    }
    None
}

/// Whether a placed graphic of this MIME type carries MathType data (on its first page, for a PDF).
pub(crate) fn carries_mathtype(mime: &str, bytes: &[u8]) -> bool {
    extract_mtef(mime, bytes, 0).is_some()
}

/// Extract raw MTEF binary bytes from a placed EPS (plain or DOS EPS) file.
pub fn extract_mtef_from_eps(bytes: &[u8]) -> Option<Vec<u8>> {
    let ps = designcraft_images::eps_postscript_section(bytes);
    let needle = b"MathType!MTEF!";
    let pos = ps.windows(needle.len()).position(|w| w == needle)?;
    let end = ps.len().min(pos.saturating_add(MAX_MTEF_BYTES));
    decode_mathtype_text_bytes(&ps[pos..end])
}

/// Extract raw MTEF binary bytes from a placed PDF file for `page` (0-based).
pub fn extract_mtef_from_pdf(bytes: &[u8], page: usize) -> Option<Vec<u8>> {
    let payload = designcraft_pdf::extract_mtef_payload(bytes, page)?;
    if payload.starts_with(b"MathType!MTEF!") {
        return decode_mathtype_text_bytes(&payload);
    }
    Some(strip_ole_header(&payload).to_vec())
}

/// Extract raw MTEF binary bytes from a placed SVG file (via embedded `MathType!MTEF!` comment).
pub fn extract_mtef_from_svg(bytes: &[u8]) -> Option<Vec<u8>> {
    if bytes.len() > 8 * 1024 * 1024 {
        return None;
    }
    let needle = b"MathType!MTEF!";
    let pos = bytes.windows(needle.len()).position(|w| w == needle)?;
    let end = bytes.len().min(pos.saturating_add(MAX_MTEF_BYTES));
    decode_mathtype_text_bytes(&bytes[pos..end])
}

/// Decode a `MathType!MTEF!<ver>!<enc>!<c62><c63>` text-encoded stream into raw MTEF bytes.
pub fn decode_mathtype_text(input: &str) -> Option<Vec<u8>> {
    decode_mathtype_text_bytes(input.as_bytes())
}

/// Decode a `MathType!MTEF!<ver>!<enc>!<c62><c63>` byte stream without requiring UTF-8 in trailing data.
pub fn decode_mathtype_text_bytes(input: &[u8]) -> Option<Vec<u8>> {
    let (c62, c63, body) = parse_mathtype_header(input)?;
    let sextets = collect_mathtype_sextets(body, c62, c63)?;
    unpack_sextets(&sextets)
}

fn parse_mathtype_header(input: &[u8]) -> Option<(u8, u8, &[u8])> {
    let rest = input.strip_prefix(b"MathType!MTEF!")?;
    let sep1 = rest.iter().position(|&b| b == b'!')?;
    if sep1 == 0 {
        return None;
    }
    let after_ver = &rest[sep1 + 1..];
    let sep2 = after_ver.iter().position(|&b| b == b'!')?;
    let after_enc = &after_ver[sep2 + 1..];
    if after_enc.len() < 2 {
        return None;
    }
    Some((after_enc[0], after_enc[1], &after_enc[2..]))
}

fn collect_mathtype_sextets(body: &[u8], c62: u8, c63: u8) -> Option<Vec<u8>> {
    let mut sextets = Vec::new();
    for raw_line in body.split(|&b| b == b'\n' || b == b'\r') {
        let line = trim_ascii_bytes(raw_line);
        let line = trim_ascii_bytes(line.strip_prefix(b"%").unwrap_or(line));
        if line.starts_with(b"MathType!End!MTEF!") {
            break;
        }
        if push_sextet_line(line, c62, c63, &mut sextets)? {
            break;
        }
    }
    (!sextets.is_empty()).then_some(sextets)
}

/// Returns `Some(true)` if `!` terminated the stream, `Some(false)` to continue, or `None` on invalid byte/cap.
fn push_sextet_line(line: &[u8], c62: u8, c63: u8, sextets: &mut Vec<u8>) -> Option<bool> {
    for &b in line {
        if b == b'!' {
            return Some(true);
        }
        if b == b'.' || b.is_ascii_whitespace() {
            continue;
        }
        let val = decode_sextet_byte(b, c62, c63)?;
        sextets.push(val);
        if sextets.len() > MAX_MTEF_BYTES * 2 {
            return None;
        }
    }
    Some(false)
}

fn decode_sextet_byte(b: u8, c62: u8, c63: u8) -> Option<u8> {
    match b {
        b'a'..=b'z' => Some(b - b'a'),
        b'A'..=b'Z' => Some(b - b'A' + 26),
        b'0'..=b'9' => Some(b - b'0' + 52),
        _ if b == c62 => Some(62),
        _ if b == c63 => Some(63),
        _ => None,
    }
}

fn unpack_sextets(sextets: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity((sextets.len() * 3) / 4 + 3);
    let (chunks, rem) = sextets.as_chunks::<4>();
    for c in chunks {
        out.push(c[0] | ((c[1] & 0x03) << 6));
        out.push((c[1] >> 2) | ((c[2] & 0x0F) << 4));
        out.push((c[2] >> 4) | (c[3] << 2));
    }
    if rem.len() >= 2 {
        out.push(rem[0] | ((rem[1] & 0x03) << 6));
    }
    if rem.len() >= 3 {
        out.push((rem[1] >> 2) | ((rem[2] & 0x0F) << 4));
    }
    Some(out)
}

fn trim_ascii_bytes(mut s: &[u8]) -> &[u8] {
    while let Some((&first, rest)) = s.split_first() {
        if first.is_ascii_whitespace() {
            s = rest;
        } else {
            break;
        }
    }
    while let Some((&last, rest)) = s.split_last() {
        if last.is_ascii_whitespace() {
            s = rest;
        } else {
            break;
        }
    }
    s
}

fn strip_ole_header(bytes: &[u8]) -> &[u8] {
    if bytes.len() >= 30 && bytes[0] == 28 && bytes[1] == 0 && bytes[28] == 5 { &bytes[28..] } else { bytes }
}

/// Extract MTEF from a placed EPS, PDF, or SVG graphic and translate it to LaTeX.
pub fn graphic_to_latex(mime: &str, bytes: &[u8], pdf_page: usize) -> Option<String> {
    let mtef = extract_mtef(mime, bytes, pdf_page)?;
    mtef_to_latex(&mtef)
}

/// Parse an MTEF v5 binary stream and translate it into DesignCraft's LaTeX subset.
pub fn mtef_to_latex(bytes: &[u8]) -> Option<String> {
    let data = strip_ole_header(bytes);
    if data.len() > MAX_MTEF_BYTES {
        return None;
    }
    let mut r = Reader { data, pos: 0, records: 0 };
    // MTEF v5 header: version(1), platform(1), product(1), prod_ver(1), prod_subver(1), app_key(cstr), eqn_options(1)
    let version = r.u8()?;
    if version != 5 {
        return None;
    }
    let _platform = r.u8()?;
    let _product = r.u8()?;
    let _prod_ver = r.u8()?;
    let _prod_subver = r.u8()?;
    let _app_key = r.cstr()?;
    let _eqn_options = r.u8()?;

    let mut nodes = Vec::new();
    let mut saw_end = false;
    while !r.eof() {
        let Some(node) = r.read_record(0)? else {
            saw_end = true;
            break;
        };
        if !matches!(node, MtefNode::Skip) {
            nodes.push(node);
        }
    }
    if !saw_end {
        return None;
    }

    let mut out = String::new();
    emit_seq(&nodes, &mut out)?;
    let trimmed = out.trim();
    if trimmed.is_empty() { None } else { Some(trimmed.to_string()) }
}

#[derive(Debug)]
enum MtefNode {
    Skip,
    Line(Vec<MtefNode>),
    Char { mtcode: u16, char8: Option<u8>, char16: Option<u16>, typeface: i16, embells: Vec<u8> },
    Tmpl { selector: u8, variation: u16, slots: Vec<MtefNode> },
    Pile { lines: Vec<MtefNode> },
    Matrix,
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
    records: usize,
}

impl<'a> Reader<'a> {
    fn eof(&self) -> bool {
        self.pos >= self.data.len()
    }

    fn u8(&mut self) -> Option<u8> {
        let b = *self.data.get(self.pos)?;
        self.pos += 1;
        Some(b)
    }

    fn u16_le(&mut self) -> Option<u16> {
        let lo = self.u8()?;
        let hi = self.u8()?;
        Some(u16::from_le_bytes([lo, hi]))
    }

    /// Decode an MTEF v5 signed integer (`0..=254` encodes `b - 128`; `255` introduces a 16-bit LE signed integer).
    fn signed_int(&mut self) -> Option<i16> {
        let b = self.u8()?;
        if b == 255 { self.u16_le().map(|v| v as i16) } else { Some(i16::from(b) - 128) }
    }

    fn skip(&mut self, n: usize) -> Option<()> {
        let end = self.pos.checked_add(n)?;
        if end > self.data.len() {
            return None;
        }
        self.pos = end;
        Some(())
    }

    fn cstr(&mut self) -> Option<&'a [u8]> {
        let start = self.pos;
        while self.pos < self.data.len() {
            if self.data[self.pos] == 0 {
                let s = &self.data[start..self.pos];
                self.pos += 1;
                return Some(s);
            }
            self.pos += 1;
        }
        None
    }

    fn skip_nudge(&mut self, options: u8) -> Option<()> {
        if options & 0x08 != 0 {
            let dx = self.u8()?;
            let dy = self.u8()?;
            if dx == 0x80 && dy == 0x80 {
                self.skip(4)?;
            }
        }
        Some(())
    }

    fn skip_ruler(&mut self) -> Option<()> {
        let n_stops = self.u8()? as usize;
        self.skip(n_stops * 3)
    }

    fn skip_nibble_dims(&mut self, count: usize) -> Option<()> {
        // MTEF v5 EQN_PREFS encodes sizes and spaces as a continuous nibble stream
        // (high nibble first, then low nibble), with each value terminated by nibble 0xF.
        let mut cur = 0u8;
        let mut high_next = true;
        for _ in 0..count {
            loop {
                let nib = if high_next {
                    cur = self.u8()?;
                    high_next = false;
                    cur >> 4
                } else {
                    high_next = true;
                    cur & 0x0F
                };
                if nib == 0x0F {
                    break;
                }
            }
        }
        Some(())
    }

    /// Read one record. Returns `Some(None)` on `END` (0).
    fn read_record(&mut self, depth: usize) -> Option<Option<MtefNode>> {
        if depth > MAX_NESTING {
            return None;
        }
        self.records += 1;
        if self.records > MAX_RECORDS {
            return None;
        }
        let rec_type = self.u8()?;
        match rec_type {
            0 => Some(None),
            1 => self.read_line(depth).map(Some),
            2 => self.read_char().map(Some),
            3 => self.read_tmpl(depth).map(Some),
            4 => self.read_pile(depth).map(Some),
            5 => self.read_matrix(depth).map(Some),
            6 => self.read_embell_standalone().map(|_| Some(MtefNode::Skip)),
            7..=19 => self.skip_definition_record(rec_type).map(|()| Some(MtefNode::Skip)),
            t if t >= 100 => {
                let len = match self.u8()? {
                    255 => self.u16_le()? as usize,
                    n => n as usize,
                };
                self.skip(len)?;
                Some(Some(MtefNode::Skip))
            }
            _ => None,
        }
    }

    fn skip_definition_record(&mut self, rec_type: u8) -> Option<()> {
        match rec_type {
            7 => self.skip_ruler(),
            8 => self.skip(2), // FONT_STYLE_DEF
            9 => self.skip_size(),
            10..=14 => Some(()), // FULL, SUB, SUB2, SYM, SUBSYM
            15 => self.skip(1),  // COLOR
            16 => self.skip_color_def(),
            17 => {
                self.skip(1)?;
                self.cstr().map(|_| ())
            }
            18 => self.skip_eqn_prefs(),
            19 => self.cstr().map(|_| ()),
            _ => None,
        }
    }

    fn skip_size(&mut self) -> Option<()> {
        let lsize = self.u8()?;
        let bytes = match lsize {
            100 => 3,
            101 => 2,
            _ => 1,
        };
        self.skip(bytes)
    }

    fn skip_color_def(&mut self) -> Option<()> {
        let opts = self.u8()?;
        let vals = if opts & 0x01 != 0 { 8 } else { 6 };
        self.skip(vals)?;
        if opts & 0x04 != 0 {
            self.cstr()?;
        }
        Some(())
    }

    fn skip_eqn_prefs(&mut self) -> Option<()> {
        let _opts = self.u8()?;
        let n_sizes = self.u8()? as usize;
        self.skip_nibble_dims(n_sizes)?;
        let n_spaces = self.u8()? as usize;
        self.skip_nibble_dims(n_spaces)?;
        let n_styles = self.u8()? as usize;
        for _ in 0..n_styles {
            if self.u8()? != 0 {
                self.skip(1)?;
            }
        }
        Some(())
    }

    fn read_object_list(&mut self, depth: usize) -> Option<Vec<MtefNode>> {
        let mut items = Vec::new();
        while let Some(node) = self.read_record(depth + 1)? {
            if !matches!(node, MtefNode::Skip) {
                items.push(node);
            }
        }
        Some(items)
    }

    fn read_line(&mut self, depth: usize) -> Option<MtefNode> {
        let options = self.u8()?;
        self.skip_nudge(options)?;
        if options & 0x04 != 0 {
            self.skip(2)?; // line spacing
        }
        if options & 0x02 != 0 {
            if self.u8()? != 7 {
                return None;
            }
            self.skip_ruler()?;
        }
        if options & 0x01 != 0 {
            // mtefOPT_LINE_NULL: empty placeholder line with no END record.
            return Some(MtefNode::Line(Vec::new()));
        }
        let items = self.read_object_list(depth)?;
        Some(MtefNode::Line(items))
    }

    fn read_char(&mut self) -> Option<MtefNode> {
        let options = self.u8()?;
        self.skip_nudge(options)?;
        // MTEF v5 typeface is a +128-biased signed integer: positive values are logical styles
        // (e.g. fnTEXT=1 -> 129, fnFUNCTION=2 -> 130), negative values reference explicit fonts.
        let typeface = self.signed_int()?;
        let mtcode = if options & 0x20 == 0 { self.u16_le()? } else { 0 };
        let char8 = if options & 0x04 != 0 { Some(self.u8()?) } else { None };
        let char16 = if options & 0x10 != 0 { Some(self.u16_le()?) } else { None };
        let embells = if options & 0x01 != 0 { self.read_char_embells()? } else { Vec::new() };
        Some(MtefNode::Char { mtcode, char8, char16, typeface, embells })
    }

    fn read_char_embells(&mut self) -> Option<Vec<u8>> {
        let mut embells = Vec::new();
        loop {
            self.records += 1;
            if self.records > MAX_RECORDS {
                return None;
            }
            let rec = self.u8()?;
            if rec == 0 {
                return Some(embells);
            }
            if rec != 6 || embells.len() >= MAX_EMBELLS {
                return None;
            }
            let e_opts = self.u8()?;
            self.skip_nudge(e_opts)?;
            embells.push(self.u8()?);
        }
    }

    fn read_embell_standalone(&mut self) -> Option<u8> {
        let opts = self.u8()?;
        self.skip_nudge(opts)?;
        self.u8()
    }

    fn read_tmpl(&mut self, depth: usize) -> Option<MtefNode> {
        let options = self.u8()?;
        self.skip_nudge(options)?;
        let selector = self.u8()?;
        let v0 = self.u8()?;
        let variation = if v0 & 0x80 != 0 {
            let v1 = self.u8()?;
            ((v0 & 0x7F) as u16) | ((v1 as u16) << 8)
        } else {
            v0 as u16
        };
        let _tmpl_options = self.u8()?;
        let slots = self.read_object_list(depth)?;
        Some(MtefNode::Tmpl { selector, variation, slots })
    }

    fn read_pile(&mut self, depth: usize) -> Option<MtefNode> {
        let options = self.u8()?;
        self.skip_nudge(options)?;
        let _halign = self.u8()?;
        let _valign = self.u8()?;
        if options & 0x02 != 0 {
            if self.u8()? != 7 {
                return None;
            }
            self.skip_ruler()?;
        }
        let lines = self.read_object_list(depth)?;
        Some(MtefNode::Pile { lines })
    }

    fn read_matrix(&mut self, depth: usize) -> Option<MtefNode> {
        let options = self.u8()?;
        self.skip_nudge(options)?;
        let _valign = self.u8()?;
        let _h_just = self.u8()?;
        let _v_just = self.u8()?;
        let rows = self.u8()? as usize;
        let cols = self.u8()? as usize;
        let row_parts = (rows + 1).div_ceil(4);
        let col_parts = (cols + 1).div_ceil(4);
        self.skip(row_parts + col_parts)?;
        let cells = self.read_object_list(depth)?;
        if rows.checked_mul(cols) != Some(cells.len()) {
            return None;
        }
        Some(MtefNode::Matrix)
    }
}

fn push_bounded(out: &mut String, s: &str) -> Option<()> {
    if out.len().saturating_add(s.len()) > MAX_LATEX_BYTES {
        return None;
    }
    out.push_str(s);
    Some(())
}

fn emit_seq(nodes: &[MtefNode], out: &mut String) -> Option<()> {
    let mut i = 0;
    // The sides (subscript, superscript) the atom emitted last already carries.
    let mut scripted = (false, false);
    while i < nodes.len() {
        // Group consecutive fnTEXT (1) or fnFUNCTION (2) characters into \text{...} / \mathrm{...} / \sin etc.
        if let Some(consumed) = try_emit_upright_run(&nodes[i..], out)? {
            i += consumed;
            scripted = (false, false);
            continue;
        }
        // A script template that follows a scripted atom, or nothing, adds to what is there.
        // math.rs lets a repeated script replace the earlier one, which would be lost: only a
        // side still free is taken.
        if let Some(MtefNode::Tmpl { selector: sel @ (27..=29), variation, slots }) = nodes.get(i) {
            if variation & 0x01 != 0 {
                return None;
            }
            let (sub, sup) = script_slots(*sel, slots)?;
            if (scripted.0 && !sub.is_empty()) || (scripted.1 && !sup.is_empty()) {
                return None;
            }
            push_scripts(&sub, &sup, out)?;
            scripted = (scripted.0 || !sub.is_empty(), scripted.1 || !sup.is_empty());
            i += 1;
            continue;
        }
        // MTEF v5 ScrBoxClass (TM_SUB=27, TM_SUP=28, TM_SUBSUP=29) always stores 2 slots
        // (slot 0 = subscript, slot 1 = superscript, with LINE_NULL for an absent slot) and
        // attaches as a postfix script to the preceding atom.
        // Variation bit 0x01 (tvSU_PRECEDES) is a pre-script, which math.rs does not support.
        if let Some(MtefNode::Tmpl { selector: sel @ (27..=29), variation, slots }) = nodes.get(i + 1)
            && (slots.len() == 1 || slots.len() == 2)
        {
            if variation & 0x01 != 0 {
                return None;
            }
            let mut base = String::new();
            emit_node(&nodes[i], &mut base)?;
            push_bounded(out, "{")?;
            push_bounded(out, &base)?;
            push_bounded(out, "}")?;
            let (sub, sup) = script_slots(*sel, slots)?;
            push_scripts(&sub, &sup, out)?;
            scripted = (!sub.is_empty(), !sup.is_empty());
            i += 2;
            continue;
        }
        emit_node(&nodes[i], out)?;
        // A skipped record emits nothing, so the atom before it is still the last one.
        if !matches!(nodes.get(i), Some(MtefNode::Skip)) {
            scripted = (false, false);
        }
        i += 1;
    }
    Some(())
}

fn try_emit_upright_run(nodes: &[MtefNode], out: &mut String) -> Option<Option<usize>> {
    let Some(MtefNode::Char { typeface, embells, .. }) = nodes.first() else {
        return Some(None);
    };
    if !embells.is_empty() || (*typeface != FN_TEXT && *typeface != FN_FUNCTION) {
        return Some(None);
    }
    let kind = *typeface;
    let mut text = String::new();
    let mut count = 0;
    for node in nodes {
        let MtefNode::Char { mtcode, char8, char16, typeface: tf, embells: em } = node else {
            break;
        };
        if *tf != kind || !em.is_empty() {
            break;
        }
        let Some(ch) = plain_upright_char(*mtcode, *char8, *char16) else {
            break;
        };
        text.push(ch);
        count += 1;
    }
    if count == 0 {
        return Some(None);
    }
    // If the run is immediately followed by a script template, only consume 1 char if it's a single-atom
    // script attachment unless it's a known function name.
    if kind == FN_FUNCTION && matches!(text.as_str(), "sin" | "cos" | "tan" | "log" | "ln" | "exp" | "lim" | "max" | "min") {
        push_bounded(out, "\\")?;
        push_bounded(out, &text)?;
        push_bounded(out, " ")?;
    } else {
        push_bounded(out, if kind == FN_FUNCTION { r"\mathrm{" } else { r"\text{" })?;
        push_bounded(out, &text)?;
        push_bounded(out, "}")?;
    }
    Some(Some(count))
}

fn plain_upright_char(mtcode: u16, char8: Option<u8>, char16: Option<u16>) -> Option<char> {
    let code = if mtcode != 0 { mtcode } else { char8.map(u16::from).or(char16)? };
    let ch = char::from_u32(u32::from(code))?;
    if ch.is_control() || matches!(ch, '{' | '}' | '\\') || (0xE000..=0xF8FF).contains(&code) {
        return None;
    }
    if mtcode == 0 && !(0x20..=0x7E).contains(&code) {
        return None;
    }
    Some(ch)
}

fn is_slot(node: &MtefNode) -> bool {
    matches!(node, MtefNode::Line(_) | MtefNode::Pile { .. })
}

fn emit_script_slots(selector: u8, slots: &[MtefNode], out: &mut String) -> Option<()> {
    let (sub, sup) = script_slots(selector, slots)?;
    push_scripts(&sub, &sup, out)
}

/// `_{sub}` and `^{sup}`, each only when it has content.
fn push_scripts(sub: &str, sup: &str, out: &mut String) -> Option<()> {
    for (mark, script) in [("_{", sub), ("^{", sup)] {
        if !script.is_empty() {
            push_bounded(out, mark)?;
            push_bounded(out, script)?;
            push_bounded(out, "}")?;
        }
    }
    Some(())
}

/// The subscript and superscript of a script template as LaTeX, empty for an absent one.
fn script_slots(selector: u8, slots: &[MtefNode]) -> Option<(String, String)> {
    if !(1..=2).contains(&slots.len()) || !slots.iter().all(is_slot) {
        return None;
    }
    // A slot the selector has no use for must be empty, or its content would be lost.
    let unused = match (selector, slots.len()) {
        (27, _) => slots.get(1),
        (28, 2) => slots.first(),
        _ => None,
    };
    if let Some(node) = unused
        && !slot_str(node)?.is_empty()
    {
        return None;
    }
    // In 2-slot ScrBoxClass, slot 0 is always subscript and slot 1 is always superscript.
    // For 1-slot simplified fixtures, TM_SUP (28) uses slot 0 as superscript.
    let (sub_slot, sup_slot) = match (selector, slots.len()) {
        (27, _) => (slots.first(), None),
        (28, 1) => (None, slots.first()),
        (28, _) => (None, slots.get(1)),
        (29, _) => (slots.first(), slots.get(1)),
        _ => (None, None),
    };
    let sub = sub_slot.map_or_else(|| Some(String::new()), slot_str)?;
    let sup = sup_slot.map_or_else(|| Some(String::new()), slot_str)?;
    Some((sub, sup))
}

fn slot_str(node: &MtefNode) -> Option<String> {
    let mut s = String::new();
    emit_node(node, &mut s)?;
    Some(s)
}

fn emit_node(node: &MtefNode, out: &mut String) -> Option<()> {
    match node {
        MtefNode::Skip => Some(()),
        MtefNode::Line(items) => emit_seq(items, out),
        MtefNode::Char { mtcode, char8, char16, typeface, embells } => {
            let mut ch = emit_char(*mtcode, *char8, *char16, *typeface)?;
            for &e in embells {
                ch = apply_embell(&ch, e)?;
            }
            push_bounded(out, &ch)
        }
        MtefNode::Tmpl { selector, variation, slots } => emit_tmpl(*selector, *variation, slots, out),
        MtefNode::Pile { lines } => {
            if lines.len() == 1 {
                emit_node(&lines[0], out)
            } else if lines.is_empty() {
                Some(())
            } else {
                // Multi-line piles require alignment/row-break support not yet in math.rs; keep graphic.
                None
            }
        }
        MtefNode::Matrix => {
            // Matrix environments are not yet supported by math.rs; keep placed graphic as fallback.
            None
        }
    }
}

fn emit_tmpl(selector: u8, variation: u16, slots: &[MtefNode], out: &mut String) -> Option<()> {
    match selector {
        0..=5 => emit_fence(selector, variation, slots, out),
        10 => emit_root(slots, out),
        11 => emit_frac(slots, out),
        15..=17 => emit_big_op(selector, variation, slots, out),
        23 => emit_limit(slots, out),
        27..=29 => {
            if variation & 0x01 != 0 {
                return None;
            }
            emit_script_slots(selector, slots, out)
        }
        // Unsupported templates (bars, arrows, floor/ceil, tmINTOP=21, union/intersection, etc.) preserve the placed graphic.
        _ => None,
    }
}

/// The leading LINE/PILE slots of a template's object list and the characters that follow them
/// (its fence or operator symbols), if nothing but plain characters that [`emit_char`] maps
/// follows. The template emits its own symbols, so the caller drops these after checking that
/// they are the ones it emits.
fn split_slots(objects: &[MtefNode]) -> Option<(&[MtefNode], Vec<char>)> {
    let count = objects.iter().take_while(|o| is_slot(o)).count();
    let (slots, rest) = objects.split_at_checked(count)?;
    let symbol = |c: &MtefNode| match c {
        MtefNode::Char { mtcode, char8, char16, typeface, embells } if embells.is_empty() => {
            emit_char(*mtcode, *char8, *char16, *typeface).filter(|s| !s.is_empty())?;
            let code = if *mtcode != 0 { *mtcode } else { char8.map(u16::from).or(*char16)? };
            char::from_u32(u32::from(code))
        }
        _ => None,
    };
    Some((slots, rest.iter().map(symbol).collect::<Option<_>>()?))
}

/// The opening and closing characters of a fence template.
fn fence_symbols(selector: u8) -> Option<(&'static [char], &'static [char])> {
    Some(match selector {
        0 => (&['\u{2329}', '\u{27E8}', '\u{3008}'], &['\u{232A}', '\u{27E9}', '\u{3009}']),
        1 => (&['('], &[')']),
        2 => (&['{'], &['}']),
        3 => (&['['], &[']']),
        4 => (&['|', '\u{2223}'], &['|', '\u{2223}']),
        5 => (&['\u{2016}', '\u{2225}'], &['\u{2016}', '\u{2225}']),
        _ => return None,
    })
}

fn emit_fence(selector: u8, variation: u16, objects: &[MtefNode], out: &mut String) -> Option<()> {
    // ParBoxClass: main slot, then the optional left and right fence characters.
    let (slots, symbols) = split_slots(objects)?;
    let (opening, closing) = fence_symbols(selector)?;
    let (open, close) = fence_delims(selector, variation)?;
    // A stored character must be on a side the delimiters show.
    let (left, right) = (open != ".", close != ".");
    let symbols_match = match symbols.as_slice() {
        [] => true,
        // One character is enough only when one side is shown.
        [c] => left != right && ((left && opening.contains(c)) || (right && closing.contains(c))),
        [l, r] => left && right && opening.contains(l) && closing.contains(r),
        _ => false,
    };
    if slots.len() != 1 || !symbols_match {
        return None;
    }
    let body = opt_slot_str(slots.first())?;
    push_bounded(out, r"\left")?;
    push_bounded(out, open)?;
    push_bounded(out, &body)?;
    push_bounded(out, r"\right")?;
    push_bounded(out, close)
}

fn emit_root(slots: &[MtefNode], out: &mut String) -> Option<()> {
    if !(1..=2).contains(&slots.len()) {
        return None;
    }
    let body = opt_slot_str(slots.first())?;
    let idx = opt_slot_str(slots.get(1))?;
    if idx.trim().is_empty() {
        push_bounded(out, r"\sqrt{")?;
        push_bounded(out, &body)?;
        push_bounded(out, "}")
    } else if idx.contains(']') {
        // math.rs ends the index at the first `]`: the rest would be read as the radicand.
        None
    } else {
        push_bounded(out, r"\sqrt[")?;
        push_bounded(out, &idx)?;
        push_bounded(out, "]{")?;
        push_bounded(out, &body)?;
        push_bounded(out, "}")
    }
}

fn emit_frac(slots: &[MtefNode], out: &mut String) -> Option<()> {
    if slots.len() != 2 {
        return None;
    }
    let num = slot_str(slots.first()?)?;
    let den = slot_str(slots.get(1)?)?;
    push_bounded(out, r"\frac{")?;
    push_bounded(out, &num)?;
    push_bounded(out, "}{")?;
    push_bounded(out, &den)?;
    push_bounded(out, "}")
}

fn emit_big_op(selector: u8, variation: u16, objects: &[MtefNode], out: &mut String) -> Option<()> {
    // BigOpBoxClass slot order: slot 0 = main body, slot 1 = upper limit, slot 2 = lower limit,
    // then the operator character.
    let (slots, symbols) = split_slots(objects)?;
    let operators: &[char] = match selector {
        // Variation bit 2 selects the contour integral, so only its sign may be stored.
        15 if variation & 0x04 != 0 => &['\u{222E}'],
        15 => &['\u{222B}'],
        16 => &['\u{2211}'],
        17 => &['\u{220F}'],
        _ => return None,
    };
    if !(1..=3).contains(&slots.len()) || symbols.len() > 1 || !symbols.iter().all(|c| operators.contains(c)) {
        return None;
    }
    let op = match selector {
        15 => {
            // MTEF v5 tmINTEG count bits (0..=3): 0/1 = single, 2 = double (\iint), 3 = triple (\iiint).
            // math.rs only supports \int and \oint, so reject double/triple integrals.
            if (variation & 0x03) >= 2 {
                return None;
            }
            if variation & 0x04 != 0 { r"\oint " } else { r"\int " }
        }
        16 => r"\sum ",
        17 => r"\prod ",
        _ => return None,
    };
    let body = opt_slot_str(slots.first())?;
    let upper = opt_slot_str(slots.get(1))?;
    let lower = opt_slot_str(slots.get(2))?;
    push_bounded(out, op.trim_end())?;
    if !lower.trim().is_empty() {
        push_bounded(out, "_{")?;
        push_bounded(out, &lower)?;
        push_bounded(out, "}")?;
    }
    if !upper.trim().is_empty() {
        push_bounded(out, "^{")?;
        push_bounded(out, &upper)?;
        push_bounded(out, "}")?;
    }
    if !body.trim().is_empty() {
        push_bounded(out, " ")?;
        push_bounded(out, &body)?;
    } else {
        push_bounded(out, " ")?;
    }
    Some(())
}

fn emit_limit(objects: &[MtefNode], out: &mut String) -> Option<()> {
    let (slots, symbols) = split_slots(objects)?;
    if !(1..=3).contains(&slots.len()) || !symbols.is_empty() {
        return None;
    }
    let main = opt_slot_str(slots.first())?;
    let sub = opt_slot_str(slots.get(1))?;
    let sup = opt_slot_str(slots.get(2))?;
    if main.trim().is_empty() {
        push_bounded(out, r"\lim")?;
    } else {
        push_bounded(out, main.trim_end())?;
    }
    if !sub.trim().is_empty() {
        push_bounded(out, "_{")?;
        push_bounded(out, &sub)?;
        push_bounded(out, "}")?;
    }
    if !sup.trim().is_empty() {
        push_bounded(out, "^{")?;
        push_bounded(out, &sup)?;
        push_bounded(out, "}")?;
    }
    push_bounded(out, " ")
}

fn opt_slot_str(slot: Option<&MtefNode>) -> Option<String> {
    match slot {
        Some(s) => slot_str(s),
        None => Some(String::new()),
    }
}

fn fence_delims(selector: u8, variation: u16) -> Option<(&'static str, &'static str)> {
    let (left, right) = match selector {
        0 => (r"\langle ", r"\rangle "),
        1 => ("(", ")"),
        2 => (r"\{", r"\}"),
        3 => ("[", "]"),
        4 => ("|", "|"),
        5 => (r"\|", r"\|"),
        _ => return None,
    };
    // MTEF fence variation bits: bit 0 = left fence present, bit 1 = right fence present (when non-zero).
    if variation != 0 {
        let has_l = variation & 0x01 != 0;
        let has_r = variation & 0x02 != 0;
        if has_l && !has_r {
            return Some((left, "."));
        }
        if !has_l && has_r {
            return Some((".", right));
        }
    }
    Some((left, right))
}

fn apply_embell(base: &str, embell: u8) -> Option<String> {
    // Only prime (5) and double prime (6) are supported by DesignCraft's math renderer;
    // other decorations (dots, hat, tilde, vec, overbar, arcs) reject so the graphic is preserved.
    match embell {
        5 => Some(format!("{base}'")),
        6 => Some(format!("{base}''")),
        _ => None,
    }
}

fn emit_char(mtcode: u16, char8: Option<u8>, char16: Option<u16>, typeface: i16) -> Option<String> {
    if mtcode == 0 {
        if typeface <= 0 {
            return None;
        }
        let ascii = char8.map(u16::from).or(char16)?;
        if !(0x20..=0x7E).contains(&ascii) {
            return None;
        }
        let ch = char::from_u32(u32::from(ascii))?;
        return Some(emit_unicode_char(ch));
    }
    // MTCode Private Use Area (U+E000..=U+F8FF): map known spacing codes, reject unmapped PUA tofu.
    if (0xE000..=0xF8FF).contains(&mtcode) {
        return match mtcode {
            0xEB01 | 0xEB02 => Some(r"\,".into()),
            0xEB03 | 0xEB04 => Some(r"\:".into()),
            0xEB05 => Some(r"\;".into()),
            0xEB06..=0xEB08 => Some(r"\quad ".into()),
            _ => None,
        };
    }
    let ch = char::from_u32(u32::from(mtcode))?;
    if ch == '\0' || ch.is_control() {
        return Some(String::new());
    }
    Some(emit_unicode_char(ch))
}

fn emit_unicode_char(ch: char) -> String {
    match ch {
        'α' => r"\alpha ".into(),
        'β' => r"\beta ".into(),
        'γ' => r"\gamma ".into(),
        'δ' => r"\delta ".into(),
        'ε' => r"\epsilon ".into(),
        'ϵ' => r"\varepsilon ".into(),
        'ζ' => r"\zeta ".into(),
        'η' => r"\eta ".into(),
        'θ' => r"\theta ".into(),
        'ϑ' => r"\vartheta ".into(),
        'ι' => r"\iota ".into(),
        'κ' => r"\kappa ".into(),
        'λ' => r"\lambda ".into(),
        'μ' => r"\mu ".into(),
        'ν' => r"\nu ".into(),
        'ξ' => r"\xi ".into(),
        'π' => r"\pi ".into(),
        'ϖ' => r"\varpi ".into(),
        'ρ' => r"\rho ".into(),
        'ϱ' => r"\varrho ".into(),
        'σ' => r"\sigma ".into(),
        'ς' => r"\varsigma ".into(),
        'τ' => r"\tau ".into(),
        'φ' => r"\phi ".into(),
        'ϕ' => r"\varphi ".into(),
        'χ' => r"\chi ".into(),
        'ψ' => r"\psi ".into(),
        'ω' => r"\omega ".into(),
        'Γ' => r"\Gamma ".into(),
        'Δ' => r"\Delta ".into(),
        'Θ' => r"\Theta ".into(),
        'Λ' => r"\Lambda ".into(),
        'Π' => r"\Pi ".into(),
        'Σ' => r"\Sigma ".into(),
        'Φ' => r"\Phi ".into(),
        'Ψ' => r"\Psi ".into(),
        'Ω' => r"\Omega ".into(),
        '×' => r"\times ".into(),
        '·' | '⋅' => r"\cdot ".into(),
        '±' => r"\pm ".into(),
        '∓' => r"\mp ".into(),
        '÷' => r"\div ".into(),
        '≤' => r"\le ".into(),
        '≥' => r"\ge ".into(),
        '≠' => r"\neq ".into(),
        '≈' => r"\approx ".into(),
        '≡' => r"\equiv ".into(),
        '→' => r"\to ".into(),
        '←' => r"\leftarrow ".into(),
        '⇒' => r"\Rightarrow ".into(),
        '∈' => r"\in ".into(),
        '∞' => r"\infty ".into(),
        '∂' => r"\partial ".into(),
        '∇' => r"\nabla ".into(),
        '…' => r"\ldots ".into(),
        '⋯' => r"\cdots ".into(),
        '′' => "'".into(),
        '°' => r"\degree ".into(),
        '∑' => r"\sum ".into(),
        '∏' => r"\prod ".into(),
        '∫' => r"\int ".into(),
        '∮' => r"\oint ".into(),
        '−' => "-".into(),
        '∗' => "*".into(),
        '{' => r"\{".into(),
        '}' => r"\}".into(),
        '%' => r"\%".into(),
        '$' => r"\$".into(),
        '#' => r"\#".into(),
        '&' => r"\&".into(),
        '_' => r"\_".into(),
        '\\' => r"\text{\}".into(),
        '^' => r"\text{^}".into(),
        '~' => r"\text{~}".into(),
        c => c.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::Session;

    /// Encode raw MTEF bytes into `MathType!MTEF!2!1!+-` text format.
    fn encode_mathtype_text(bytes: &[u8]) -> String {
        const ALPHABET: &[u8; 64] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789+-";
        let mut s = String::from("%MathType!MTEF!2!1!+-\n%");
        let mut col = 0;
        let mut push_sextet = |val: u8| {
            s.push(ALPHABET[(val & 0x3F) as usize] as char);
            col += 1;
            if col >= 50 {
                s.push_str(".\n%");
                col = 0;
            }
        };
        let (chunks, rem) = bytes.as_chunks::<3>();
        for c in chunks {
            push_sextet(c[0] & 0x3F);
            push_sextet(((c[0] >> 6) & 0x03) | ((c[1] & 0x0F) << 2));
            push_sextet(((c[1] >> 4) & 0x0F) | ((c[2] & 0x03) << 4));
            push_sextet((c[2] >> 2) & 0x3F);
        }
        if rem.len() == 1 {
            push_sextet(rem[0] & 0x3F);
            push_sextet((rem[0] >> 6) & 0x03);
        } else if rem.len() == 2 {
            push_sextet(rem[0] & 0x3F);
            push_sextet(((rem[0] >> 6) & 0x03) | ((rem[1] & 0x0F) << 2));
            push_sextet((rem[1] >> 4) & 0x0F);
        }
        s.push_str("!\n%MathType!End!MTEF!\n");
        s
    }

    fn mtef_header() -> Vec<u8> {
        let mut v = vec![5, 1, 1, 7, 0];
        v.extend_from_slice(b"DSMT7\0");
        v.push(0); // eqn_options
        v
    }

    fn mtef_char_tf(ch: char, typeface: i16) -> Vec<u8> {
        let code = ch as u16;
        let [lo, hi] = code.to_le_bytes();
        let mut v = vec![2, 0];
        if (-128..=126).contains(&typeface) {
            v.push((typeface + 128) as u8);
        } else {
            v.push(255);
            v.extend_from_slice(&typeface.to_le_bytes());
        }
        v.extend_from_slice(&[lo, hi]);
        v
    }

    fn mtef_char(ch: char) -> Vec<u8> {
        mtef_char_tf(ch, 3)
    }

    fn mtef_line(body: &[u8]) -> Vec<u8> {
        let mut v = vec![1, 0]; // LINE, opts=0
        v.extend_from_slice(body);
        v.push(0); // END
        v
    }

    fn mtef_tmpl(selector: u8, variation: u8, slots: &[Vec<u8>]) -> Vec<u8> {
        let mut v = vec![3, 0, selector, variation, 0];
        for s in slots {
            v.extend_from_slice(s);
        }
        v.push(0); // END
        v
    }

    fn sample_fraction_mtef() -> Vec<u8> {
        // \frac{a}{b} + \sqrt{x}
        let mut line_body = Vec::new();
        let num = mtef_line(&mtef_char('a'));
        let den = mtef_line(&mtef_char('b'));
        line_body.extend(mtef_tmpl(11, 0, &[num, den]));
        line_body.extend(mtef_char('+'));
        let rad = mtef_line(&mtef_char('x'));
        line_body.extend(mtef_tmpl(10, 0, &[rad])); // selector 10 = root
        let mut doc = mtef_header();
        doc.extend(mtef_line(&line_body));
        doc.push(0);
        doc
    }

    #[test]
    fn mathtype_text_roundtrip_and_mtef_to_latex() {
        let mtef = sample_fraction_mtef();
        let encoded = encode_mathtype_text(&mtef);
        let start = encoded.find("MathType!MTEF!").unwrap();
        let decoded = decode_mathtype_text(&encoded[start..]).unwrap();
        assert_eq!(decoded, mtef);
        let latex = mtef_to_latex(&decoded).unwrap();
        assert_eq!(latex, r"\frac{a}{b}+\sqrt{x}");
        // Verify DesignCraft's math renderer can typeset the translated LaTeX.
        let (svg, (w, h)) = crate::math::to_svg(&latex, 12.0);
        assert!(!svg.is_empty() && w > 0.0 && h > 0.0);
    }

    #[test]
    fn mtef_handles_scripts_fences_and_big_ops_and_rejects_unsupported() {
        let mut body = Vec::new();
        // x_{1}^{2} (selector 29 = TM_SUBSUP)
        body.extend(mtef_char('x'));
        body.extend(mtef_tmpl(29, 0, &[mtef_line(&mtef_char('1')), mtef_line(&mtef_char('2'))]));
        body.extend(mtef_char('='));
        // \sum_{i}^{n} \alpha (selector 16 = TM_SUM; slot 0 = body, slot 1 = upper, slot 2 = lower)
        let mut alpha_line = Vec::new();
        alpha_line.extend(mtef_char('α'));
        body.extend(mtef_tmpl(16, 0, &[mtef_line(&alpha_line), mtef_line(&mtef_char('n')), mtef_line(&mtef_char('i'))]));
        // \left(a\right) (selector 1 = paren)
        body.extend(mtef_tmpl(1, 0, &[mtef_line(&mtef_char('a'))]));

        let mut doc = mtef_header();
        doc.extend(mtef_line(&body));
        doc.push(0);
        let latex = mtef_to_latex(&doc).unwrap();
        assert!(latex.contains("{x}_{1}^{2}"), "{latex}");
        assert!(latex.contains(r"\sum_{i}^{n} \alpha"), "{latex}");
        assert!(latex.contains(r"\left(a\right)"), "{latex}");

        // 2x2 matrix is rejected cleanly (returns None) so placed graphic is preserved as fallback.
        let mut mat = vec![5, 0, 0, 0, 0, 2, 2, 0, 0];
        for c in ['1', '2', '3', '4'] {
            mat.extend(mtef_line(&mtef_char(c)));
        }
        mat.push(0);
        let mut mat_doc = mtef_header();
        mat_doc.extend(mtef_line(&mat));
        mat_doc.push(0);
        assert!(mtef_to_latex(&mat_doc).is_none());
    }

    #[test]
    fn mtef_rejects_malformed_and_deeply_nested_streams() {
        assert!(mtef_to_latex(&[]).is_none());
        assert!(mtef_to_latex(&[3, 1, 1, 3, 0]).is_none()); // unsupported MTEF v3
        // Deeply nested LINE records past MAX_NESTING must return None, not overflow the stack.
        let mut deep = mtef_header();
        for _ in 0..(MAX_NESTING + 16) {
            deep.extend_from_slice(&[1, 0]);
        }
        deep.extend(std::iter::repeat_n(0, MAX_NESTING + 17));
        assert!(mtef_to_latex(&deep).is_none());
    }

    #[test]
    fn extracts_mtef_from_plain_and_dos_eps() {
        let mtef = sample_fraction_mtef();
        let comment = encode_mathtype_text(&mtef);
        let ps = format!("%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: 0 0 60 24\n{comment}%%EOF\n");
        assert_eq!(graphic_to_latex("application/postscript", ps.as_bytes(), 0).as_deref(), Some(r"\frac{a}{b}+\sqrt{x}"));

        // DOS EPS binary header (30 bytes) wrapping the same PostScript section.
        let ps_bytes = ps.as_bytes();
        let mut dos_eps = vec![0xC5, 0xD0, 0xD3, 0xC6];
        dos_eps.extend_from_slice(&30u32.to_le_bytes()); // ps offset
        dos_eps.extend_from_slice(&(ps_bytes.len() as u32).to_le_bytes()); // ps len
        dos_eps.extend_from_slice(&0u32.to_le_bytes()); // wmf offset
        dos_eps.extend_from_slice(&0u32.to_le_bytes()); // wmf len
        dos_eps.extend_from_slice(&0u32.to_le_bytes()); // tiff offset
        dos_eps.extend_from_slice(&0u32.to_le_bytes()); // tiff len
        dos_eps.extend_from_slice(&0xFFFFu16.to_le_bytes()); // checksum
        dos_eps.extend_from_slice(ps_bytes);
        assert_eq!(graphic_to_latex("application/postscript", &dos_eps, 0).as_deref(), Some(r"\frac{a}{b}+\sqrt{x}"));
    }

    #[test]
    fn extracts_mtef_from_svg_comment() {
        let mtef = sample_fraction_mtef();
        let comment = encode_mathtype_text(&mtef).replace('%', "");
        let svg_comment =
            format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><!-- {comment} --><rect width="40" height="20"/></svg>"#);
        assert_eq!(graphic_to_latex("image/svg+xml", svg_comment.as_bytes(), 0).as_deref(), Some(r"\frac{a}{b}+\sqrt{x}"));
    }

    #[test]
    fn extracts_mtef_from_pdf() {
        let mtef = sample_fraction_mtef();
        let comment = encode_mathtype_text(&mtef);
        let pdf = format!(
            "%PDF-1.4\n1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n2 0 obj\n<< /Type /Pages /Count 1 /Kids [3 0 R] >>\nendobj\n3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 60 24] /Contents 4 0 R >>\nendobj\n4 0 obj\n<< /Length {} >>\nstream\n{comment}\nendstream\nendobj\nxref\n0 5\n0000000000 65535 f \ntrailer\n<< /Size 5 /Root 1 0 R >>\nstartxref\n0\n%%EOF\n",
            comment.len()
        );
        assert_eq!(graphic_to_latex("application/pdf", pdf.as_bytes(), 0).as_deref(), Some(r"\frac{a}{b}+\sqrt{x}"));
    }

    #[test]
    fn converting_a_graphic_keeps_its_text_wrap() {
        use designcraft_geom::{Affine, Rect, shapes};
        let comment = encode_mathtype_text(&sample_fraction_mtef());
        let eps = format!("%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: 0 0 60 24\n{comment}%%EOF\n");
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("file.place", &json!({"name": "eq.eps", "base64": b64(eps.as_bytes()), "x": 72, "y": 72})).unwrap();
        let id = designcraft_doc::ItemId(r["id"].as_u64().unwrap());
        s.execute("object.textWrap", &json!({"ids": [id.0], "content": true, "mode": "boundingBox", "offset": 6})).unwrap();
        // A scaled graphic with a custom boundary, which is in the graphic's own space.
        s.edit(|d, _| {
            let designcraft_doc::Content::Graphic(g) = &mut d.item_mut(id).unwrap().content else { panic!("graphic") };
            g.xf *= Affine::scale(0.5);
            g.wrap.path = Some(Box::new(shapes::rectangle(Rect::new(0.0, 0.0, 60.0, 24.0))));
            Ok(serde_json::Value::Null)
        })
        .unwrap();
        let wrap = |s: &Session| {
            let g = s.doc().unwrap().doc.item(id).unwrap().graphic().unwrap().clone();
            let boundary = g.wrap.path.as_ref().unwrap().transformed(g.xf).bounds().unwrap();
            (g.wrap.mode, g.wrap.offsets, boundary)
        };
        let before = wrap(&s);
        assert_eq!(before.0, designcraft_doc::WrapMode::BoundingBox, "control");
        let conv = s.execute("math.convert", &json!({"ids": [id.0]})).unwrap();
        assert_eq!(conv["converted"], json!([id.0]));
        let after = wrap(&s);
        assert_eq!((after.0, after.1), (before.0, before.1));
        for (a, b) in [(after.2.x0, before.2.x0), (after.2.y0, before.2.y0), (after.2.x1, before.2.x1), (after.2.y1, before.2.y1)] {
            assert!((a - b).abs() < 1e-6, "{:?} -> {:?}", before.2, after.2);
        }
    }

    #[test]
    fn place_and_convert_mathtype_graphics_with_fallback() {
        let mtef = sample_fraction_mtef();
        let comment = encode_mathtype_text(&mtef);
        let eps = format!("%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: 0 0 60 24\n{comment}%%EOF\n");
        let plain_svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><rect width="40" height="20"/></svg>"#;

        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();

        // 1. Placed MTEF EPS is recognized by math::equation and converted by math.convert.
        let r_eps = s
            .execute(
                "file.place",
                &json!({
                    "name": "eq.eps",
                    "base64": b64(eps.as_bytes()),
                    "x": 72,
                    "y": 72
                }),
            )
            .unwrap();
        let eps_id = designcraft_doc::ItemId(r_eps["id"].as_u64().unwrap());
        let (latex, _) = crate::math::equation(&s.doc().unwrap().doc, eps_id).expect("MTEF EPS recognized");
        assert_eq!(latex, r"\frac{a}{b}+\sqrt{x}");

        let conv = s.execute("math.convert", &json!({"ids": [eps_id.0]})).unwrap();
        assert_eq!(conv["converted"], json!([eps_id.0]));
        let item = s.doc().unwrap().doc.item(eps_id).unwrap();
        assert_eq!(item.name, "Math");
        assert_eq!(item.alt_text, r"\frac{a}{b}+\sqrt{x}");

        // 2. Non-MTEF SVG stays a placed graphic (fallback).
        let r_plain = s
            .execute(
                "file.place",
                &json!({
                    "name": "plain.svg",
                    "base64": b64(plain_svg.as_bytes()),
                    "x": 72,
                    "y": 140
                }),
            )
            .unwrap();
        let plain_id = designcraft_doc::ItemId(r_plain["id"].as_u64().unwrap());
        assert_eq!(crate::math::equation(&s.doc().unwrap().doc, plain_id), None);
        let conv_plain = s.execute("math.convert", &json!({"ids": [plain_id.0]})).unwrap();
        assert_eq!(conv_plain["converted"], json!([]));
        assert_eq!(conv_plain["skipped"], json!([plain_id.0]));
        assert_ne!(s.doc().unwrap().doc.item(plain_id).unwrap().name, "Math");

        // 3. file.place with equation: true opens MTEF EPS directly as an editable equation,
        // and falls back to placing a graphic when there is no MTEF.
        let r_direct = s
            .execute(
                "file.place",
                &json!({
                    "name": "eq2.eps",
                    "base64": b64(eps.as_bytes()),
                    "x": 200,
                    "y": 72,
                    "equation": true
                }),
            )
            .unwrap();
        assert_eq!(r_direct["equation"], json!(true));
        assert_eq!(r_direct["latex"], json!(r"\frac{a}{b}+\sqrt{x}"));

        let r_fallback = s
            .execute(
                "file.place",
                &json!({
                    "name": "plain2.svg",
                    "base64": b64(plain_svg.as_bytes()),
                    "x": 200,
                    "y": 140,
                    "equation": true
                }),
            )
            .unwrap();
        assert!(r_fallback.get("equation").is_none());
        let fb_id = designcraft_doc::ItemId(r_fallback["id"].as_u64().unwrap());
        assert_ne!(s.doc().unwrap().doc.item(fb_id).unwrap().name, "Math");
    }

    #[test]
    fn trailing_spaces_typefaces_and_special_chars() {
        // 1. \langle a \rangle x (trailing space prevents \ranglex)
        let mut angle_x = mtef_header();
        let mut line = mtef_tmpl(0, 0, &[mtef_line(&mtef_char('a'))]);
        line.extend(mtef_char('x'));
        angle_x.extend(mtef_line(&line));
        angle_x.push(0);
        assert_eq!(mtef_to_latex(&angle_x).as_deref(), Some(r"\left\langle a\right\rangle x"));

        // 2. \lim with empty lower slot followed by x -> \lim x
        let mut lim_x = mtef_header();
        let mut line = mtef_tmpl(23, 0, &[vec![1, 1], vec![1, 1]]);
        line.extend(mtef_char('x'));
        lim_x.extend(mtef_line(&line));
        lim_x.push(0);
        assert_eq!(mtef_to_latex(&lim_x).as_deref(), Some(r"\lim x"));

        // 3. \int with empty body followed by x -> \int x
        let mut int_x = mtef_header();
        let mut line = mtef_tmpl(15, 0, &[vec![1, 1]]);
        line.extend(mtef_char('x'));
        int_x.extend(mtef_line(&line));
        int_x.push(0);
        assert_eq!(mtef_to_latex(&int_x).as_deref(), Some(r"\int x"));

        // 4. fnFUNCTION ("sin") + x and fnTEXT ("if")
        let mut fn_doc = mtef_header();
        let mut line = Vec::new();
        for ch in ['s', 'i', 'n'] {
            line.extend(mtef_char_tf(ch, FN_FUNCTION));
        }
        line.extend(mtef_char('x'));
        for ch in ['i', 'f'] {
            line.extend(mtef_char_tf(ch, FN_TEXT));
        }
        fn_doc.extend(mtef_line(&line));
        fn_doc.push(0);
        assert_eq!(mtef_to_latex(&fn_doc).as_deref(), Some(r"\sin x\text{if}"));

        // 5. Special chars \, ^, ~
        let mut esc = mtef_header();
        let mut line = mtef_char('\\');
        line.extend(mtef_char('^'));
        line.extend(mtef_char('~'));
        esc.extend(mtef_line(&line));
        esc.push(0);
        assert_eq!(mtef_to_latex(&esc).as_deref(), Some(r"\text{\}\text{^}\text{~}"));

        // 6. tmLIM with upper limit slot preserved, pre-script rejected, distinct Greek variants
        let mut lim_up = mtef_header();
        lim_up.extend(mtef_line(&mtef_tmpl(23, 0, &[vec![1, 1], mtef_line(&mtef_char('a')), mtef_line(&mtef_char('b'))])));
        lim_up.push(0);
        assert_eq!(mtef_to_latex(&lim_up).as_deref(), Some(r"\lim_{a}^{b}"));

        let mut pre_sub = mtef_header();
        let mut line = mtef_char('x');
        line.extend(mtef_tmpl(27, 1, &[mtef_line(&mtef_char('1')), vec![1, 1]]));
        pre_sub.extend(mtef_line(&line));
        pre_sub.push(0);
        assert!(mtef_to_latex(&pre_sub).is_none());

        let mut greek = mtef_header();
        let mut line = mtef_char('ϵ');
        line.extend(mtef_char('ϕ'));
        greek.extend(mtef_line(&line));
        greek.push(0);
        assert_eq!(mtef_to_latex(&greek).as_deref(), Some(r"\varepsilon \varphi"));
    }

    #[test]
    fn byte_for_byte_mtef_v5_spec_fixture() {
        // Hand-built MTEF v5 stream with:
        // - EQN_PREFS (18): opts=0, 2 sizes as continuous nibbles [1, 2, F, 3, F, 0(pad)] = [0x12, 0xF3, 0xF0], 0 spaces, 0 styles
        // - SIZE (9): lsize=100, logical=0, dsize=0x0080 -> [9, 100, 0, 128, 0]
        // - LINE: x^(2) using 2-slot ScrBoxClass (28) with LINE_NULL [1, 1] for absent sub + LINE('2') for sup
        // - + \lim_{n} using tmLIM (23)
        let bytes: Vec<u8> = vec![
            5, 1, 1, 7, 0, b'D', b'S', b'M', b'T', 0, 0, // MTEF v5 header
            18, 0, 2, 0x12, 0xF3, 0xF0, 0, 0, // EQN_PREFS continuous nibble stream
            9, 100, 0, 128, 0, // SIZE lsize=100 (3 bytes)
            1, 0, // LINE
            2, 0, 131, b'x', 0, // CHAR 'x' (fnVARIABLE = 3 -> 131)
            3, 0, 28, 0, 0, // TMPL tmSUP (28)
            1, 1, // LINE_NULL (sub absent, no END)
            1, 0, 2, 0, 136, b'2', 0, 0, // LINE '2' (fnNUMBER = 8 -> 136) END
            0, // END TMPL
            2, 0, 134, b'+', 0, // CHAR '+' (fnSYMBOL = 6 -> 134)
            3, 0, 23, 0, 0, // TMPL tmLIM (23)
            1, 1, // main LINE_NULL (defaults to \lim)
            1, 0, 2, 0, 131, b'n', 0, 0, // lower LINE 'n' END
            0, // END TMPL
            0, // END LINE
            0, // END MTEF
        ];
        assert_eq!(mtef_to_latex(&bytes).as_deref(), Some(r"{x}^{2}+\lim_{n}"));

        // Trailing non-UTF-8 bytes after %MathType!End!MTEF! in EPS must not break extraction.
        let mut eps = format!("%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: 0 0 40 20\n{}", encode_mathtype_text(&bytes)).into_bytes();
        eps.extend_from_slice(&[0xFF, 0xFE, b'\n']);
        eps.extend_from_slice(b"%%EOF\n");
        assert_eq!(graphic_to_latex("application/postscript", &eps, 0).as_deref(), Some(r"{x}^{2}+\lim_{n}"));

        // Double integral (variation=2 on selector 15) and unmapped PUA (0xE123) must reject cleanly.
        let mut dbl_int = mtef_header();
        dbl_int.extend(mtef_line(&mtef_tmpl(15, 2, &[mtef_line(&mtef_char('x'))])));
        dbl_int.push(0);
        assert!(mtef_to_latex(&dbl_int).is_none());

        let mut pua = mtef_header();
        pua.extend(mtef_line(&[2, 0, 131, 0x23, 0xE1]));
        pua.push(0);
        assert!(mtef_to_latex(&pua).is_none());
    }

    #[test]
    fn coderabbit_regressions_end_typeface_frac_explicit_font_and_greek() {
        // 1. Missing top-level END record must return None.
        let mut truncated = sample_fraction_mtef();
        assert_eq!(truncated.pop(), Some(0));
        assert!(mtef_to_latex(&truncated).is_none());

        // 2. +128-biased signed int typeface (fnTEXT=129, fnFUNCTION=130) and 255-extended 16-bit signed int.
        let mut upright = mtef_header();
        let mut line = Vec::new();
        for ch in ['c', 'o', 's'] {
            line.extend(mtef_char_tf(ch, FN_FUNCTION));
        }
        line.extend(mtef_char_tf('x', 200)); // extended 16-bit signed int (> 126)
        for ch in ['a', ' ', 'b'] {
            line.extend(mtef_char_tf(ch, FN_TEXT));
        }
        upright.extend(mtef_line(&line));
        upright.push(0);
        assert_eq!(mtef_to_latex(&upright).as_deref(), Some(r"\cos x\text{a b}"));

        // 3. Fraction with 0, 1, or 3 slots must return None, while explicit LINE_NULL placeholders still succeed.
        for slots in
            [vec![], vec![mtef_line(&mtef_char('a'))], vec![mtef_line(&mtef_char('a')), mtef_line(&mtef_char('b')), mtef_line(&mtef_char('c'))]]
        {
            let mut bad_frac = mtef_header();
            bad_frac.extend(mtef_line(&mtef_tmpl(11, 0, &slots)));
            bad_frac.push(0);
            assert!(mtef_to_latex(&bad_frac).is_none());
        }
        let mut null_num_frac = mtef_header();
        null_num_frac.extend(mtef_line(&mtef_tmpl(11, 0, &[vec![1, 1], mtef_line(&mtef_char('b'))])));
        null_num_frac.push(0);
        assert_eq!(mtef_to_latex(&null_num_frac).as_deref(), Some(r"\frac{}{b}"));

        // 4. Absent MTCode (options=0x24) with unresolved explicit font (typeface=-1 -> 127) must return None;
        //    with logical typeface (fnVARIABLE=3 -> 131) or present MTCode it succeeds.
        let mut explicit_no_mtcode = mtef_header();
        explicit_no_mtcode.extend(mtef_line(&[2, 0x24, 127, b'a']));
        explicit_no_mtcode.push(0);
        assert!(mtef_to_latex(&explicit_no_mtcode).is_none());

        let mut logical_no_mtcode = mtef_header();
        logical_no_mtcode.extend(mtef_line(&[2, 0x24, 131, b'a']));
        logical_no_mtcode.push(0);
        assert_eq!(mtef_to_latex(&logical_no_mtcode).as_deref(), Some("a"));

        let mut explicit_with_mtcode = mtef_header();
        explicit_with_mtcode.extend(mtef_line(&mtef_char_tf('a', -1)));
        explicit_with_mtcode.push(0);
        assert_eq!(mtef_to_latex(&explicit_with_mtcode).as_deref(), Some("a"));

        // 5. Distinct Greek variants must preserve their rendered identity through math::parse.
        let pairs =
            [('ε', 'ϵ', "ε", "ϵ"), ('θ', 'ϑ', "θ", "ϑ"), ('π', 'ϖ', "π", "ϖ"), ('ρ', 'ϱ', "ρ", "ϱ"), ('σ', 'ς', "σ", "ς"), ('φ', 'ϕ', "φ", "ϕ")];
        for (std_ch, var_ch, std_sym, var_sym) in pairs {
            let mut doc = mtef_header();
            let mut line = mtef_char(std_ch);
            line.extend(mtef_char(var_ch));
            doc.extend(mtef_line(&line));
            doc.push(0);
            let latex = mtef_to_latex(&doc).unwrap();
            let parsed = crate::math::parse(&latex);
            let crate::math::Node::Group(nodes) = &parsed else {
                panic!("expected group for {latex}");
            };
            let syms: Vec<&str> = nodes
                .iter()
                .filter_map(|n| match n {
                    crate::math::Node::Sym(s, _) => Some(s.as_str()),
                    _ => None,
                })
                .collect();
            assert_eq!(syms, vec![std_sym, var_sym], "latex={latex}");
        }
    }

    #[test]
    fn mtef_prefix_and_single_byte_mutation_never_panics() {
        let base = sample_fraction_mtef();
        for end in 0..=base.len() {
            let _ = mtef_to_latex(&base[..end]);
        }
        for i in 0..base.len() {
            for val in [base[i] ^ 0xFF, 0x00, 0x80] {
                let mut mutated = base.clone();
                mutated[i] = val;
                let _ = mtef_to_latex(&mutated);
            }
        }
    }

    fn b64(bytes: &[u8]) -> String {
        const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
        for chunk in bytes.chunks(3) {
            let b0 = chunk[0] as usize;
            let b1 = *chunk.get(1).unwrap_or(&0) as usize;
            let b2 = *chunk.get(2).unwrap_or(&0) as usize;
            out.push(T[b0 >> 2] as char);
            out.push(T[((b0 & 3) << 4) | (b1 >> 4)] as char);
            out.push(if chunk.len() > 1 { T[((b1 & 0xF) << 2) | (b2 >> 6)] as char } else { '=' });
            out.push(if chunk.len() > 2 { T[b2 & 0x3F] as char } else { '=' });
        }
        out
    }

    /// A one-page PDF whose content is an MTEF comment, with `catalog` added to its catalog.
    fn mathtype_pdf(catalog: &str) -> Vec<u8> {
        mathtype_pdf_with(catalog, "")
    }

    fn mathtype_pdf_with(catalog: &str, page: &str) -> Vec<u8> {
        mathtype_pdf_tree(catalog, "", page)
    }

    /// [`mathtype_pdf_with`], with `pages` added to the page tree node the page inherits from.
    fn mathtype_pdf_tree(catalog: &str, pages: &str, page: &str) -> Vec<u8> {
        let comment = encode_mathtype_text(&sample_fraction_mtef());
        let objects = [
            format!("<< /Type /Catalog /Pages 2 0 R {catalog} >>"),
            format!("<< /Type /Pages /Count 1 /Kids [3 0 R] {pages} >>"),
            format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 60 24] {page} /Contents 4 0 R >>"),
            format!("<< /Length {} >>\nstream\n{comment}\nendstream", comment.len() + 1),
            "<< /Type /OCG /Name (Math) >>".to_string(),
        ];
        let mut pdf = String::from("%PDF-1.5\n");
        let mut offsets = Vec::new();
        for (i, body) in objects.iter().enumerate() {
            offsets.push(pdf.len());
            pdf.push_str(&format!("{} 0 obj\n{body}\nendobj\n", i + 1));
        }
        let xref = pdf.len();
        pdf.push_str(&format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1));
        for off in offsets {
            pdf.push_str(&format!("{off:010} 00000 n \n"));
        }
        pdf.push_str(&format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1));
        pdf.into_bytes()
    }

    fn place_pdf(s: &mut crate::Session, bytes: &[u8], extra: serde_json::Value) -> serde_json::Value {
        let mut p = serde_json::json!({"name": "eq.pdf", "base64": b64(bytes), "x": 72, "y": 72});
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        s.execute("file.place", &p).unwrap()
    }

    const OFF_LAYER: &str = "/OCProperties << /OCGs [5 0 R] /D << /OFF [5 0 R] >> >>";
    const ON_LAYER: &str = "/OCProperties << /OCGs [5 0 R] /D << >> >>";

    #[test]
    fn a_pdf_with_layers_never_becomes_an_equation() {
        let mut s = crate::Session::new();
        s.execute("file.new", &serde_json::json!({})).unwrap();
        // Control: without layers the same file opens as an equation.
        assert_eq!(place_pdf(&mut s, &mathtype_pdf(""), serde_json::json!({"equation": true}))["equation"], true);
        for layers in [OFF_LAYER, ON_LAYER] {
            let direct = place_pdf(&mut s, &mathtype_pdf(layers), serde_json::json!({"equation": true}));
            assert!(direct.get("equation").is_none(), "place: {layers}");
            let id = designcraft_doc::ItemId(direct["id"].as_u64().unwrap());
            assert_eq!(crate::math::equation(&s.doc().unwrap().doc, id), None, "dialog: {layers}");
            let conv = s.execute("math.convert", &serde_json::json!({"ids": [id.0]})).unwrap();
            assert_eq!(conv["converted"], serde_json::json!([]), "convert: {layers}");
        }
    }

    #[test]
    fn a_placement_with_a_layer_choice_or_clipping_crop_is_not_converted() {
        let mut s = crate::Session::new();
        s.execute("file.new", &serde_json::json!({})).unwrap();
        let placed = |s: &mut crate::Session, extra| {
            let r = place_pdf(s, &mathtype_pdf(""), extra);
            designcraft_doc::ItemId(r["id"].as_u64().unwrap())
        };
        let converts = |s: &crate::Session, id| crate::math::equation(&s.doc().unwrap().doc, id).is_some();

        let hidden = placed(&mut s, serde_json::json!({}));
        assert!(converts(&s, hidden));
        s.edit(|d, _| {
            d.item_mut(hidden).unwrap().pdf_hidden_layers = vec!["Math".into()];
            Ok(serde_json::Value::Null)
        })
        .unwrap();
        assert!(!converts(&s, hidden), "Object Layer Options");

        let imported = placed(&mut s, serde_json::json!({}));
        s.edit(|d, _| {
            let layer = [("Name".to_string(), "Math".to_string()), ("CurrentVisibility".to_string(), "false".to_string())];
            let designcraft_doc::Content::Graphic(g) = &mut d.item_mut(imported).unwrap().content else { panic!("graphic") };
            g.layer_options = Some(Box::new(designcraft_doc::GraphicLayerOptions { layers: vec![layer.into()], ..Default::default() }));
            Ok(serde_json::Value::Null)
        })
        .unwrap();
        assert!(!converts(&s, imported), "imported layer options");

        let trimmed = placed(&mut s, serde_json::json!({"pdfCrop": "trim"}));
        assert!(!converts(&s, trimmed), "clipping crop");
    }

    #[test]
    fn placing_with_another_pdf_box_keeps_the_graphic() {
        let mut s = crate::Session::new();
        s.execute("file.new", &serde_json::json!({})).unwrap();
        let pdf = mathtype_pdf("");
        let default = place_pdf(&mut s, &pdf, serde_json::json!({"equation": true, "pdfCrop": "crop"}));
        assert_eq!(default["equation"], true);
        for crop in ["art", "trim", "bleed", "media", "contentVisible", "contentAll"] {
            let r = place_pdf(&mut s, &pdf, serde_json::json!({"equation": true, "pdfCrop": crop}));
            assert!(r.get("equation").is_none(), "{crop}");
        }
    }

    #[test]
    fn templates_with_the_wrong_slot_count_keep_the_graphic() {
        let slot = || MtefNode::Line(vec![MtefNode::Char { mtcode: u16::from(b'x'), char8: None, char16: None, typeface: 3, embells: vec![] }]);
        let emit = |selector: u8, n: usize| {
            let slots = (0..n).map(|_| slot()).collect();
            let mut out = String::new();
            emit_node(&MtefNode::Tmpl { selector, variation: 0, slots }, &mut out)
        };
        for (selector, ok, bad) in [(1u8, 1usize..=1, [0usize, 2]), (10, 1..=2, [0, 3]), (16, 1..=3, [0, 4])] {
            for n in ok {
                assert_eq!(emit(selector, n), Some(()), "selector {selector}, {n} slots");
            }
            for n in bad {
                assert_eq!(emit(selector, n), None, "selector {selector}, {n} slots");
            }
        }
    }

    #[test]
    fn fences_and_big_ops_may_end_in_their_symbol_characters() {
        // MathType writes the fence or operator characters (typeface 22, fnEXPAND) after the slots.
        let latex = |selector: u8, slots: &[Vec<u8>]| {
            let mut v = mtef_header();
            v.extend(mtef_line(&mtef_tmpl(selector, 0, slots)));
            v.push(0);
            mtef_to_latex(&v)
        };
        let line = |ch: char| mtef_line(&mtef_char(ch));
        let sym = |ch: char| mtef_char_tf(ch, 22);

        let fence = latex(1, &[line('a'), sym('('), sym(')')]).unwrap();
        assert_eq!(fence.trim(), r"\left(a\right)");
        assert!(latex(1, &[sym('('), sym(')')]).is_none(), "no slot");
        assert!(latex(1, &[line('a'), line('b'), sym('('), sym(')')]).is_none(), "two slots");
        assert!(latex(1, &[line('a'), sym('('), sym(')'), sym(')')]).is_none(), "three characters");
        assert!(latex(1, &[sym('('), line('a'), sym(')')]).is_none(), "character before the slot");

        let sum = latex(16, &[line('x'), line('n'), line('i'), sym('\u{2211}')]).unwrap();
        assert_eq!(sum.trim(), r"\sum_{i}^{n} x");
        let body_only = latex(16, &[line('x'), sym('\u{2211}')]).unwrap();
        assert_eq!(body_only.trim(), r"\sum x");
        assert!(latex(16, &[sym('\u{2211}')]).is_none(), "no slot");
        assert!(latex(16, &[line('x'), line('n'), line('i'), line('j'), sym('\u{2211}')]).is_none(), "four slots");
        assert!(latex(16, &[line('x'), sym('\u{2211}'), sym('\u{2211}')]).is_none(), "two characters");
    }

    #[test]
    fn unsupported_trailing_symbols_keep_the_graphic() {
        let symbol = |mtcode: u16, embells: Vec<u8>| MtefNode::Char { mtcode, char8: None, char16: None, typeface: 22, embells };
        let emit = |selector: u8, variation: u16, last: MtefNode| {
            let slot = MtefNode::Line(vec![MtefNode::Char { mtcode: u16::from(b'x'), char8: None, char16: None, typeface: 3, embells: vec![] }]);
            emit_node(&MtefNode::Tmpl { selector, variation, slots: vec![slot, last] }, &mut String::new())
        };
        // Variation 2 shows only the right parenthesis, so one stored character is enough.
        for (selector, variation, ok) in [(1u8, 2u16, u16::from(b')')), (16, 0, 0x2211)] {
            assert_eq!(emit(selector, variation, symbol(ok, vec![])), Some(()), "control, selector {selector}");
            assert_eq!(emit(selector, variation, symbol(0xF000, vec![])), None, "unmapped PUA, selector {selector}");
            assert_eq!(emit(selector, variation, symbol(0, vec![])), None, "no character, selector {selector}");
            assert_eq!(emit(selector, variation, symbol(ok, vec![9])), None, "embellished, selector {selector}");
        }
    }

    #[test]
    fn script_and_limit_templates_with_unsupported_slots_keep_the_graphic() {
        let emit = |selector: u8, slots: Vec<Vec<u8>>| {
            let mut v = mtef_header();
            v.extend(mtef_line(&mtef_tmpl(selector, 0, &slots)));
            v.push(0);
            mtef_to_latex(&v).is_some()
        };
        let a = || mtef_line(&mtef_char('a'));
        // LINE with mtefOPT_LINE_NULL: an absent slot.
        let empty = || vec![1, 1];
        for (selector, slots, converts) in [
            (29u8, vec![a(), a()], true),
            (29, vec![a(), a(), a()], false),
            (29, vec![], false),
            (29, vec![a(), mtef_char('b')], false),
            (27, vec![a()], true),
            (27, vec![a(), empty()], true),
            (27, vec![a(), a()], false),
            (28, vec![a()], true),
            (28, vec![empty(), a()], true),
            (28, vec![a(), a()], false),
            (23, vec![a()], true),
            (23, vec![a(), a()], true),
            (23, vec![a(), a(), a()], true),
            (23, vec![], false),
            (23, vec![a(), a(), a(), a()], false),
            (23, vec![a(), a(), a(), mtef_char('b')], false),
        ] {
            let n = slots.len();
            assert_eq!(emit(selector, slots), converts, "selector {selector}, {n} objects");
        }
        // A script attached to the preceding atom shares the check.
        let mut v = mtef_header();
        let mut body = mtef_char('x');
        body.extend(mtef_tmpl(27, 0, &[a(), a()]));
        v.extend(mtef_line(&body));
        v.push(0);
        assert_eq!(mtef_to_latex(&v), None, "attached subscript with a superscript slot");
    }

    #[test]
    fn a_second_script_template_never_replaces_an_earlier_script() {
        let a = |c: char| mtef_line(&mtef_char(c));
        let empty = || vec![1, 1];
        let latex = |templates: Vec<Vec<u8>>| {
            let mut body = mtef_char('x');
            for t in templates {
                body.extend(t);
            }
            let mut v = mtef_header();
            v.extend(mtef_line(&body));
            v.push(0);
            mtef_to_latex(&v)
        };
        let sub = |c| mtef_tmpl(27, 0, &[a(c), empty()]);
        let sup = |c| mtef_tmpl(28, 0, &[empty(), a(c)]);
        let both = |c, d| mtef_tmpl(29, 0, &[a(c), a(d)]);
        assert_eq!(latex(vec![sub('a'), sup('b')]).as_deref(), Some("{x}_{a}^{b}"), "a subscript, then a superscript");
        assert_eq!(latex(vec![sup('b'), sub('a')]).as_deref(), Some("{x}^{b}_{a}"), "a superscript, then a subscript");
        assert_eq!(latex(vec![sub('a'), sub('b')]), None, "two subscripts");
        assert_eq!(latex(vec![sup('a'), sup('b')]), None, "two superscripts");
        assert_eq!(latex(vec![both('a', 'b'), sup('c')]), None, "a superscript after both");
        assert_eq!(latex(vec![sub('a'), sup('b'), sub('c')]), None, "a third template");
        // What math.rs would make of the repeated script: the earlier one gone.
        let (twice, _) = crate::math::to_svg("{x}_{a}_{b}", 12.0);
        let (once, _) = crate::math::to_svg("{x}_{b}", 12.0);
        assert_eq!(twice, once, "control: math.rs keeps only the last subscript");
    }

    #[test]
    fn a_root_index_with_a_closing_bracket_keeps_the_graphic() {
        let latex = |index: Vec<u8>| {
            let mut v = mtef_header();
            v.extend(mtef_line(&mtef_tmpl(10, 0, &[mtef_line(&mtef_char('x')), mtef_line(&index)])));
            v.push(0);
            mtef_to_latex(&v)
        };
        assert_eq!(latex(mtef_char('3')).as_deref(), Some(r"\sqrt[3]{x}"));
        assert_eq!(latex(mtef_char(']')), None, "a bracket character");
        assert_eq!(latex(mtef_tmpl(3, 0, &[mtef_line(&mtef_char('n'))])), None, "a bracket fence");
    }

    #[test]
    fn a_trailing_symbol_of_another_template_keeps_the_graphic() {
        let emit = |selector: u8, symbols: &str| {
            let mut slots = vec![mtef_line(&mtef_char('x'))];
            slots.extend(symbols.chars().map(|c| mtef_char_tf(c, 22)));
            let mut v = mtef_header();
            v.extend(mtef_line(&mtef_tmpl(selector, 0, &slots)));
            v.push(0);
            mtef_to_latex(&v).is_some()
        };
        for (selector, symbols, converts) in [
            (16u8, "\u{2211}", true),
            (16, "\u{220F}", false),
            (16, "a", false),
            (17, "\u{220F}", true),
            (17, "\u{2211}", false),
            (15, "\u{222B}", true),
            (15, "\u{222E}", false),
            (15, "\u{2211}", false),
            (1, "()", true),
            (1, "(", false),
            (1, "[]", false),
            (1, ")(", false),
            (0, "\u{2329}\u{232A}", true),
            (0, "\u{27E8}\u{27E9}", true),
            (0, "\u{3008}\u{3009}", true),
            (2, "{}", true),
            (3, "[]", true),
            (4, "|\u{2223}", true),
            (5, "\u{2016}\u{2225}", true),
        ] {
            assert_eq!(emit(selector, symbols), converts, "selector {selector}, {symbols:?}");
        }
    }

    #[test]
    fn a_stored_symbol_must_match_the_sides_the_variation_shows() {
        let emit = |selector: u8, variation: u8, symbols: &str| {
            let mut slots = vec![mtef_line(&mtef_char('x'))];
            slots.extend(symbols.chars().map(|c| mtef_char_tf(c, 22)));
            let mut v = mtef_header();
            v.extend(mtef_line(&mtef_tmpl(selector, variation, &slots)));
            v.push(0);
            mtef_to_latex(&v).is_some()
        };
        for (selector, variation, symbols, converts) in [
            // Fences: bit 0 shows the left one, bit 1 the right one.
            (1u8, 1u8, "(", true),
            (1, 1, ")", false),
            (1, 1, "()", false),
            (1, 2, ")", true),
            (1, 2, "(", false),
            (1, 2, "()", false),
            (1, 0, "()", true),
            // With both sides shown, one stored character says too little.
            (1, 0, "(", false),
            (1, 3, "()", true),
            (1, 3, "(", false),
            // A bar is both an opener and a closer.
            (4, 1, "|", true),
            (4, 2, "|", true),
            // Integrals: bit 2 selects the contour sign.
            (15, 0, "\u{222B}", true),
            (15, 0, "\u{222E}", false),
            (15, 4, "\u{222E}", true),
            (15, 4, "\u{222B}", false),
        ] {
            assert_eq!(emit(selector, variation, symbols), converts, "selector {selector}, variation {variation}, {symbols:?}");
        }
    }

    #[test]
    fn math_insert_keeps_a_graphic_that_cant_be_converted() {
        use designcraft_doc::PdfCrop;
        let setup = |pdf: Vec<u8>| {
            let mut s = crate::Session::new();
            s.execute("file.new", &serde_json::json!({})).unwrap();
            let r = place_pdf(&mut s, &pdf, serde_json::json!({}));
            (s, designcraft_doc::ItemId(r["id"].as_u64().unwrap()))
        };
        let insert = |s: &mut crate::Session, id: designcraft_doc::ItemId| s.execute("math.insert", &serde_json::json!({"id": id.0, "latex": "x"}));
        let (mut s, id) = setup(mathtype_pdf(""));
        assert!(insert(&mut s, id).is_ok(), "control");
        for (name, pdf) in [
            ("page /Rotate 90", mathtype_pdf_with("", "/Rotate 90")),
            ("inherited /Rotate 90", mathtype_pdf_tree("", "/Rotate 90", "")),
            ("CropBox inside MediaBox", mathtype_pdf_with("", "/CropBox [0 0 30 24]")),
            ("pdf_crop = Media", mathtype_pdf("")),
            ("hidden PDF layer", mathtype_pdf("")),
        ] {
            let (mut s, id) = setup(pdf);
            s.edit(|d, _| {
                if name == "pdf_crop = Media" {
                    let aid = d.item(id).unwrap().graphic().unwrap().asset;
                    std::sync::Arc::make_mut(d.assets.get_mut(&aid).unwrap()).pdf_crop = PdfCrop::Media;
                } else if name == "hidden PDF layer" {
                    d.item_mut(id).unwrap().pdf_hidden_layers = vec!["Math".into()];
                }
                Ok(serde_json::Value::Null)
            })
            .unwrap();
            let before = s.doc().unwrap().doc.item(id).unwrap().clone();
            let err = insert(&mut s, id).expect_err(name).to_string();
            assert!(err.contains("the graphic can't be converted to an equation"), "{name}: {err}");
            assert_eq!(s.doc().unwrap().doc.item(id).unwrap(), &before, "{name}");
        }
    }

    #[test]
    fn a_placement_with_any_other_pdf_box_is_not_converted() {
        use designcraft_doc::PdfCrop;
        for crop in [PdfCrop::Media, PdfCrop::ContentVisible, PdfCrop::ContentAll] {
            let mut s = crate::Session::new();
            s.execute("file.new", &serde_json::json!({})).unwrap();
            let r = place_pdf(&mut s, &mathtype_pdf(""), serde_json::json!({}));
            let id = designcraft_doc::ItemId(r["id"].as_u64().unwrap());
            assert!(crate::math::equation(&s.doc().unwrap().doc, id).is_some(), "control {crop:?}");
            s.edit(|d, _| {
                let aid = d.item(id).unwrap().graphic().unwrap().asset;
                std::sync::Arc::make_mut(d.assets.get_mut(&aid).unwrap()).pdf_crop = crop;
                Ok(serde_json::Value::Null)
            })
            .unwrap();
            assert_eq!(crate::math::equation(&s.doc().unwrap().doc, id), None, "dialog {crop:?}");
            let conv = s.execute("math.convert", &serde_json::json!({"ids": [id.0]})).unwrap();
            assert_eq!(conv["converted"], serde_json::json!([]), "convert {crop:?}");
        }
    }

    #[test]
    fn a_graphic_turned_inside_its_frame_keeps_the_graphic() {
        use designcraft_geom::Affine;
        let mut s = crate::Session::new();
        s.execute("file.new", &serde_json::json!({})).unwrap();
        // Control: a turned frame keeps its transform through conversion, so it still converts.
        let r = place_pdf(&mut s, &mathtype_pdf(""), serde_json::json!({}));
        let id = designcraft_doc::ItemId(r["id"].as_u64().unwrap());
        s.execute("transform.rotate", &serde_json::json!({"ids": [id.0], "angle": 30})).unwrap();
        assert!(crate::math::equation(&s.doc().unwrap().doc, id).is_some(), "turned frame");

        let turns = [("rotated", Affine::rotate(0.5)), ("flipped", Affine::scale_non_uniform(-1.0, 1.0)), ("sheared", Affine::skew(0.3, 0.0))];
        for (name, turn) in turns {
            let r = place_pdf(&mut s, &mathtype_pdf(""), serde_json::json!({}));
            let id = designcraft_doc::ItemId(r["id"].as_u64().unwrap());
            s.edit(|d, _| {
                let designcraft_doc::Content::Graphic(g) = &mut d.item_mut(id).unwrap().content else { panic!("graphic") };
                g.xf *= turn;
                Ok(serde_json::Value::Null)
            })
            .unwrap();
            let before = s.doc().unwrap().doc.item(id).unwrap().clone();
            assert_eq!(crate::math::equation(&s.doc().unwrap().doc, id), None, "dialog {name}");
            let conv = s.execute("math.convert", &serde_json::json!({"ids": [id.0]})).unwrap();
            assert_eq!(conv["converted"], serde_json::json!([]), "convert {name}");
            assert!(s.execute("math.insert", &serde_json::json!({"id": id.0, "latex": "x"})).is_err(), "insert {name}");
            assert_eq!(s.doc().unwrap().doc.item(id).unwrap(), &before, "{name}");
        }
    }

    #[test]
    fn a_frame_that_shows_only_part_of_a_graphic_keeps_the_graphic() {
        use designcraft_geom::corners::{Corner, CornerOptions, CornerShape};
        use designcraft_geom::{Rect, shapes};
        type Change = fn(&mut designcraft_doc::Item, Rect);
        let changes: [(&str, bool, Change); 6] = [
            ("larger frame", true, |it, r| it.path = shapes::rectangle(r.inflate(5.0, 5.0))),
            ("narrower frame", false, |it, r| it.path = shapes::rectangle(Rect::new(r.x0, r.y0, r.x1 - 1.0, r.y1))),
            ("shorter frame", false, |it, r| it.path = shapes::rectangle(Rect::new(r.x0, r.y0 + 1.0, r.x1, r.y1))),
            ("frame beside the graphic", false, |it, r| it.path = shapes::rectangle(r + designcraft_geom::Vec2::new(r.width() * 2.0, 0.0))),
            ("oval frame", false, |it, r| it.path = shapes::ellipse(r)),
            ("rounded corners", false, |it, _| it.corners = CornerOptions { corners: [Corner { shape: CornerShape::Rounded, size: 8.0 }; 4] }),
        ];
        for (name, converts, change) in changes {
            let mut s = crate::Session::new();
            s.execute("file.new", &serde_json::json!({})).unwrap();
            let r = place_pdf(&mut s, &mathtype_pdf(""), serde_json::json!({}));
            let id = designcraft_doc::ItemId(r["id"].as_u64().unwrap());
            s.edit(|d, _| {
                let it = d.item_mut(id).unwrap();
                let full = it.inner_bounds();
                change(it, full);
                Ok(serde_json::Value::Null)
            })
            .unwrap();
            let before = s.doc().unwrap().doc.item(id).unwrap().clone();
            assert_eq!(crate::math::equation(&s.doc().unwrap().doc, id).is_some(), converts, "dialog: {name}");
            let conv = s.execute("math.convert", &serde_json::json!({"ids": [id.0]})).unwrap();
            assert_eq!(conv["converted"] == serde_json::json!([id.0]), converts, "convert: {name}");
            if converts {
                continue;
            }
            assert_eq!(conv["skipped"], serde_json::json!([id.0]), "convert: {name}");
            assert!(s.execute("math.insert", &serde_json::json!({"id": id.0, "latex": "x"})).is_err(), "insert: {name}");
            assert_eq!(s.doc().unwrap().doc.item(id).unwrap(), &before, "{name}");
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_directly_placed_equation_keeps_an_embedded_source() {
        let pdf = mathtype_pdf("");
        let dir = std::env::temp_dir().join(format!("dc-mtef-direct-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("eq.pdf");
        std::fs::write(&path, &pdf).unwrap();
        let path = path.to_string_lossy();
        let cases = [
            (serde_json::json!({"name": "eq.pdf", "base64": b64(&pdf)}), true),
            (serde_json::json!({"path": path, "embed": true}), true),
            (serde_json::json!({"path": path}), false),
        ];
        for (mut params, kept) in cases {
            params.as_object_mut().unwrap().extend(serde_json::json!({"equation": true, "x": 72, "y": 72}).as_object().unwrap().clone());
            let mut s = crate::Session::new();
            s.execute("file.new", &serde_json::json!({})).unwrap();
            let r = s.execute("file.place", &params).unwrap();
            assert_eq!(r["equation"], true);
            let id = designcraft_doc::ItemId(r["id"].as_u64().unwrap());
            let mut d = (*s.doc().unwrap().doc).clone();
            d.compact_assets();
            let source = d.item(id).unwrap().graphic().unwrap().source_asset;
            assert_eq!(source.is_some(), kept, "{params}");
            let bytes = source.and_then(|a| d.assets.get(&a)).and_then(|a| a.data.embedded_bytes());
            assert_eq!(bytes.map(|b| b.as_slice()), kept.then_some(pdf.as_slice()), "{params}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_page_cropped_inside_its_media_box_keeps_the_graphic() {
        let mut s = crate::Session::new();
        s.execute("file.new", &serde_json::json!({})).unwrap();
        for (page, converts) in [
            ("/CropBox [0 0 60 24]", true),
            ("/CropBox [-9 -9 99 99]", true),
            ("/CropBox [0 0 30 24]", false),
            ("/UserUnit 1000 /CropBox [0 0 59.995 24]", false),
        ] {
            let r = place_pdf(&mut s, &mathtype_pdf_with("", page), serde_json::json!({"equation": true}));
            assert_eq!(r.get("equation").is_some(), converts, "place: {page}");
            if converts {
                continue;
            }
            let id = designcraft_doc::ItemId(r["id"].as_u64().unwrap());
            assert_eq!(crate::math::equation(&s.doc().unwrap().doc, id), None, "dialog: {page}");
            let conv = s.execute("math.convert", &serde_json::json!({"ids": [id.0]})).unwrap();
            assert_eq!(conv["converted"], serde_json::json!([]), "convert: {page}");
        }
    }

    #[test]
    fn a_rotated_page_keeps_the_graphic() {
        let mut s = crate::Session::new();
        s.execute("file.new", &serde_json::json!({})).unwrap();
        for (pages, page, converts) in [
            ("", "/Rotate 0", true),
            ("", "/Rotate 360", true),
            ("/Rotate 90", "/Rotate 0", true),
            ("", "/Rotate 90", false),
            ("/Rotate 90", "", false),
        ] {
            let r = place_pdf(&mut s, &mathtype_pdf_tree("", pages, page), serde_json::json!({"equation": true}));
            assert_eq!(r.get("equation").is_some(), converts, "place: {pages} {page}");
            if converts {
                continue;
            }
            let id = designcraft_doc::ItemId(r["id"].as_u64().unwrap());
            assert_eq!(crate::math::equation(&s.doc().unwrap().doc, id), None, "dialog: {pages} {page}");
            let conv = s.execute("math.convert", &serde_json::json!({"ids": [id.0]})).unwrap();
            assert_eq!(conv["converted"], serde_json::json!([]), "convert: {pages} {page}");
        }
    }

    #[test]
    fn a_locked_graphic_is_neither_converted_nor_replaced() {
        for lock_layer in [false, true] {
            let mut s = crate::Session::new();
            s.execute("file.new", &serde_json::json!({})).unwrap();
            let r = place_pdf(&mut s, &mathtype_pdf(""), serde_json::json!({}));
            let id = designcraft_doc::ItemId(r["id"].as_u64().unwrap());
            s.edit(|d, _| {
                if lock_layer {
                    let layer = d.item(id).unwrap().layer;
                    d.layers.iter_mut().find(|l| l.id == layer).unwrap().locked = true;
                } else {
                    d.item_mut(id).unwrap().locked = true;
                }
                Ok(serde_json::Value::Null)
            })
            .unwrap();
            let before = s.doc().unwrap().doc.item(id).unwrap().clone();
            let conv = s.execute("math.convert", &serde_json::json!({"ids": [id.0]})).unwrap();
            assert_eq!(conv["converted"], serde_json::json!([]), "convert, layer={lock_layer}");
            let insert = s.execute("math.insert", &serde_json::json!({"id": id.0, "latex": "x"}));
            assert!(insert.is_err(), "insert, layer={lock_layer}");
            assert_eq!(s.doc().unwrap().doc.item(id).unwrap(), &before);
        }
    }

    #[test]
    fn a_converted_graphic_keeps_its_source_file() {
        for command in ["math.convert", "math.insert"] {
            let pdf = mathtype_pdf("");
            let mut s = crate::Session::new();
            s.execute("file.new", &serde_json::json!({})).unwrap();
            let r = place_pdf(&mut s, &pdf, serde_json::json!({}));
            let id = designcraft_doc::ItemId(r["id"].as_u64().unwrap());
            let params = if command == "math.convert" { serde_json::json!({"ids": [id.0]}) } else { serde_json::json!({"id": id.0, "latex": "x"}) };
            s.execute(command, &params).unwrap();
            // Editing the equation again must not drop it either, nor after its alt text is cleared.
            s.execute("math.insert", &serde_json::json!({"id": id.0, "latex": "y"})).unwrap();
            s.edit(|d, _| {
                d.item_mut(id).unwrap().alt_text.clear();
                Ok(serde_json::Value::Null)
            })
            .unwrap();
            s.execute("math.insert", &serde_json::json!({"id": id.0, "latex": "z"})).unwrap();
            let keeps = |d: &designcraft_doc::Document| {
                let mut d = d.clone();
                d.compact_assets();
                d.assets.values().any(|a| a.data.load().is_ok_and(|b| b.as_slice() == pdf.as_slice()))
            };
            assert!(keeps(&s.doc().unwrap().doc), "{command}: compaction");
            let bytes = crate::cmd::file_bytes(&s.doc().unwrap().doc).unwrap();
            assert!(keeps(&crate::cmd::file_from(&bytes).unwrap()), "{command}: save and reopen");
            // A copy in another document takes the file with it.
            s.execute("selection.set", &serde_json::json!({"ids": [id.0]})).unwrap();
            s.execute("edit.copy", &serde_json::json!({})).unwrap();
            s.execute("file.new", &serde_json::json!({})).unwrap();
            s.execute("edit.paste", &serde_json::json!({})).unwrap();
            assert!(keeps(&s.doc().unwrap().doc), "{command}: paste into another document");
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn converting_a_linked_graphic_leaves_no_link_behind() {
        let dir = std::env::temp_dir().join(format!("dc-mtef-linked-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("eq.pdf");
        std::fs::write(&path, mathtype_pdf("")).unwrap();
        let mut s = crate::Session::new();
        s.execute("file.new", &serde_json::json!({})).unwrap();
        let r = s.execute("file.place", &serde_json::json!({"path": path.to_string_lossy(), "link": true, "x": 72, "y": 72})).unwrap();
        crate::cmd::native_links::wait(&mut s);
        let id = designcraft_doc::ItemId(r["id"].as_u64().unwrap());
        let before = s.execute("links.list", &serde_json::json!({})).unwrap();
        assert_eq!(before[0]["storage"], "linked", "control: {before}");
        let conv = s.execute("math.convert", &serde_json::json!({"ids": [id.0]})).unwrap();
        let after = s.execute("links.list", &serde_json::json!({})).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(conv["converted"], serde_json::json!([id.0]));
        assert!(after.as_array().unwrap().iter().all(|l| l["storage"] == "embedded"), "{after}");
        assert_eq!(s.doc().unwrap().doc.item(id).unwrap().graphic().unwrap().source_asset, None);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_linked_file_outside_the_read_roots_is_not_recognized_from_cached_bytes() {
        use crate::file_access::{AutomationRoots, confine};
        let base = std::env::temp_dir().join(format!("dc-mtef-roots-{}", std::process::id()));
        let (inside, other) = (base.join("in"), base.join("other"));
        std::fs::create_dir_all(&inside).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        let path = inside.join("eq.pdf");
        std::fs::write(&path, mathtype_pdf("")).unwrap();
        let allows = AutomationRoots::new(&[&inside], &[]).unwrap().unwrap();
        let excludes = AutomationRoots::new(&[&other], &[]).unwrap().unwrap();
        for embed in [false, true] {
            let mut s = crate::Session::new();
            s.execute("file.new", &serde_json::json!({})).unwrap();
            let params = serde_json::json!({"path": path.to_string_lossy(), "link": !embed, "embed": embed, "x": 72, "y": 72});
            let r = s.execute("file.place", &params).unwrap();
            crate::cmd::native_links::wait(&mut s);
            let id = designcraft_doc::ItemId(r["id"].as_u64().unwrap());
            let d = s.doc().unwrap().doc.clone();
            let asset = &d.assets[&d.item(id).unwrap().graphic().unwrap().asset];
            assert_eq!(asset.data.linked_source().is_some(), !embed);
            // No roots; this also leaves a linked file's bytes resident.
            assert!(crate::math::equation(&d, id).is_some(), "no roots, embed={embed}");
            assert!(asset.data.resident().is_some(), "embed={embed}");
            assert!(confine(Some(&allows), || crate::math::equation(&d, id)).is_some(), "folder allowed, embed={embed}");
            let before = d.item(id).unwrap().clone();
            confine(Some(&excludes), || {
                assert_eq!(crate::math::equation(&s.doc().unwrap().doc, id).is_some(), embed, "folder excluded, embed={embed}");
                if embed {
                    return;
                }
                let conv = s.execute("math.convert", &serde_json::json!({"ids": [id.0]})).unwrap();
                assert_eq!(conv["converted"], serde_json::json!([]));
                assert_eq!(conv["skipped"], serde_json::json!([id.0]));
                assert!(s.execute("math.insert", &serde_json::json!({"id": id.0, "latex": "x"})).is_err());
                assert_eq!(s.doc().unwrap().doc.item(id).unwrap(), &before);
            });
        }
        std::fs::remove_dir_all(&base).unwrap();
    }

    fn mathtype_svg() -> String {
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"40\" height=\"20\"><!-- {} --><rect width=\"40\" height=\"20\"/></svg>",
            encode_mathtype_text(&sample_fraction_mtef()).replace('%', "")
        )
    }

    /// Place [`mathtype_svg`] under the name `math.insert` gives its own graphics.
    fn place_math_svg(s: &mut crate::Session) -> designcraft_doc::ItemId {
        let params = serde_json::json!({"name": "math.svg", "base64": b64(mathtype_svg().as_bytes()), "x": 72, "y": 72});
        let r = s.execute("file.place", &params).unwrap();
        designcraft_doc::ItemId(r["id"].as_u64().unwrap())
    }

    #[test]
    fn a_placed_mathtype_file_named_math_svg_is_converted_like_any_placed_file() {
        for alt in ["", "a picture"] {
            let mut s = crate::Session::new();
            s.execute("file.new", &serde_json::json!({})).unwrap();
            let id = place_math_svg(&mut s);
            s.edit(|d, _| {
                d.item_mut(id).unwrap().alt_text = alt.into();
                Ok(serde_json::Value::Null)
            })
            .unwrap();
            let (latex, _) = crate::math::equation(&s.doc().unwrap().doc, id).unwrap();
            assert_eq!(latex, r"\frac{a}{b}+\sqrt{x}", "dialog, alt={alt:?}");
            let conv = s.execute("math.convert", &serde_json::json!({"ids": [id.0]})).unwrap();
            assert_eq!(conv["converted"], serde_json::json!([id.0]), "alt={alt:?}");
            let mut d = (*s.doc().unwrap().doc).clone();
            d.compact_assets();
            assert_eq!(d.item(id).unwrap().alt_text, latex, "alt={alt:?}");
            let source = d.item(id).unwrap().graphic().unwrap().source_asset;
            let bytes = source.and_then(|a| d.assets.get(&a)).and_then(|a| a.data.embedded_bytes());
            assert_eq!(bytes.map(|b| b.as_slice()), Some(mathtype_svg().as_bytes()), "alt={alt:?}");
        }
    }

    #[test]
    fn a_placed_mathtype_file_named_math_svg_keeps_the_placed_file_checks() {
        use designcraft_geom::{Affine, Rect, shapes};
        for change in ["clipping path", "turned graphic", "narrower frame"] {
            let mut s = crate::Session::new();
            s.execute("file.new", &serde_json::json!({})).unwrap();
            let id = place_math_svg(&mut s);
            s.edit(|d, _| {
                let it = d.item_mut(id).unwrap();
                let (path, r) = (it.path.clone(), it.inner_bounds());
                if change == "narrower frame" {
                    it.path = shapes::rectangle(Rect::new(r.x0, r.y0, r.x1 - 1.0, r.y1));
                }
                let designcraft_doc::Content::Graphic(g) = &mut it.content else { panic!("graphic") };
                if change == "turned graphic" {
                    g.xf *= Affine::rotate(0.5);
                }
                if change == "clipping path" {
                    let clip = serde_json::from_value(serde_json::json!({"kind": "userModifiedPath", "path": path})).unwrap();
                    g.clip = Some(std::sync::Arc::new(clip));
                }
                Ok(serde_json::Value::Null)
            })
            .unwrap();
            let before = s.doc().unwrap().doc.item(id).unwrap().clone();
            assert!(s.execute("math.insert", &serde_json::json!({"id": id.0, "latex": "x"})).is_err(), "{change}");
            assert_eq!(s.doc().unwrap().doc.item(id).unwrap(), &before, "{change}");
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_linked_file_named_math_svg_is_not_a_generated_equation() {
        let dir = std::env::temp_dir().join(format!("dc-mtef-mathsvg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("math.svg");
        std::fs::write(&path, mathtype_svg()).unwrap();
        let mut s = crate::Session::new();
        s.execute("file.new", &serde_json::json!({})).unwrap();
        let r = s.execute("file.place", &serde_json::json!({"path": path.to_string_lossy(), "link": true, "x": 72, "y": 72})).unwrap();
        crate::cmd::native_links::wait(&mut s);
        let id = designcraft_doc::ItemId(r["id"].as_u64().unwrap());
        let d = s.doc().unwrap().doc.clone();
        let asset = &d.assets[&d.item(id).unwrap().graphic().unwrap().asset];
        assert!(asset.data.linked_source().is_some(), "control: linked");
        assert!(!crate::math::is_generated_svg(asset));
        let conv = s.execute("math.convert", &serde_json::json!({"ids": [id.0]})).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(conv["converted"], serde_json::json!([id.0]));
        assert_eq!(s.doc().unwrap().doc.item(id).unwrap().graphic().unwrap().source_asset, None);
    }
    #[test]
    fn a_graphic_with_a_clipping_path_keeps_the_graphic() {
        let eps = format!("%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: 0 0 60 24\n{}%%EOF\n", encode_mathtype_text(&sample_fraction_mtef()));
        let pdf = mathtype_pdf("");
        let svg = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"40\" height=\"20\"><!-- {} --><rect width=\"40\" height=\"20\"/></svg>",
            encode_mathtype_text(&sample_fraction_mtef()).replace('%', "")
        );
        for (name, bytes) in [("eq.pdf", pdf.as_slice()), ("eq.eps", eps.as_bytes()), ("eq.svg", svg.as_bytes())] {
            let mut s = crate::Session::new();
            s.execute("file.new", &serde_json::json!({})).unwrap();
            let r = s.execute("file.place", &serde_json::json!({"name": name, "base64": b64(bytes), "x": 72, "y": 72})).unwrap();
            let id = designcraft_doc::ItemId(r["id"].as_u64().unwrap());
            assert!(crate::math::equation(&s.doc().unwrap().doc, id).is_some(), "control {name}");
            s.edit(|d, _| {
                let clip: designcraft_doc::ClippingPath =
                    serde_json::from_value(serde_json::json!({"kind": "userModifiedPath", "path": d.item(id).unwrap().path.clone()})).unwrap();
                let designcraft_doc::Content::Graphic(g) = &mut d.item_mut(id).unwrap().content else { panic!("graphic") };
                g.clip = Some(std::sync::Arc::new(clip));
                Ok(serde_json::Value::Null)
            })
            .unwrap();
            assert_eq!(crate::math::equation(&s.doc().unwrap().doc, id), None, "dialog {name}");
            let conv = s.execute("math.convert", &serde_json::json!({"ids": [id.0]})).unwrap();
            assert_eq!(conv["converted"], serde_json::json!([]), "convert {name}");
            let insert = s.execute("math.insert", &serde_json::json!({"id": id.0, "latex": "x"}));
            assert!(insert.is_err(), "insert {name}");
        }
    }

    /// Where the graphic of item `id` starts on the spread.
    fn graphic_origin(s: &crate::Session, id: designcraft_doc::ItemId) -> designcraft_geom::Point {
        let d = &s.doc().unwrap().doc;
        let it = d.item(id).unwrap();
        let g = it.graphic().unwrap();
        let full = g.xf.transform_rect_bbox(designcraft_geom::Rect::new(0.0, 0.0, g.size.0, g.size.1));
        it.xf * designcraft_geom::Point::new(full.x0, full.y0)
    }

    #[test]
    fn a_graphic_inside_a_larger_frame_becomes_an_equation_where_it_was() {
        for command in ["math.convert", "math.insert"] {
            let mut s = crate::Session::new();
            s.execute("file.new", &serde_json::json!({})).unwrap();
            let id = place_math_svg(&mut s);
            s.edit(|d, _| {
                let it = d.item_mut(id).unwrap();
                let r = it.inner_bounds();
                it.path = designcraft_geom::shapes::rectangle(designcraft_geom::Rect::new(r.x0 - 20.0, r.y0 - 10.0, r.x1 + 20.0, r.y1 + 10.0));
                Ok(serde_json::Value::Null)
            })
            .unwrap();
            let before = graphic_origin(&s, id);
            let frame = s.doc().unwrap().doc.item(id).unwrap().inner_bounds();
            assert!((frame.x0 - before.x).abs() > 19.0, "control: the frame starts left of its graphic");
            let params = if command == "math.convert" { serde_json::json!({"ids": [id.0]}) } else { serde_json::json!({"id": id.0, "latex": "x"}) };
            s.execute(command, &params).unwrap();
            let it = s.doc().unwrap().doc.item(id).unwrap().clone();
            assert!(!it.alt_text.is_empty(), "control: {command} made an equation");
            let after = graphic_origin(&s, id);
            assert!((before.x - after.x).abs() < 1e-6 && (before.y - after.y).abs() < 1e-6, "{command}: {before:?} -> {after:?}");
        }
    }

    #[test]
    fn an_equation_keeps_the_transparency_of_the_graphic_it_replaces() {
        for command in ["math.convert", "math.insert"] {
            let mut s = crate::Session::new();
            s.execute("file.new", &serde_json::json!({})).unwrap();
            let id = place_math_svg(&mut s);
            let set = designcraft_doc::Transparency { opacity: 0.5, blend: designcraft_color::BlendMode::Multiply, ..Default::default() };
            s.edit(|d, _| {
                let designcraft_doc::Content::Graphic(g) = &mut d.item_mut(id).unwrap().content else { panic!("graphic") };
                *g.transparency = set.clone();
                Ok(serde_json::Value::Null)
            })
            .unwrap();
            let params = if command == "math.convert" { serde_json::json!({"ids": [id.0]}) } else { serde_json::json!({"id": id.0, "latex": "x"}) };
            s.execute(command, &params).unwrap();
            let it = s.doc().unwrap().doc.item(id).unwrap().clone();
            assert!(!it.alt_text.is_empty(), "control: {command} made an equation");
            assert_eq!(*it.graphic().unwrap().transparency, set, "{command}");
            // Editing the equation keeps it as well.
            s.execute("math.insert", &serde_json::json!({"id": id.0, "latex": "y"})).unwrap();
            assert_eq!(*s.doc().unwrap().doc.item(id).unwrap().graphic().unwrap().transparency, set, "{command}, edited");
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_readable_path_does_not_vouch_for_bytes_cached_from_an_excluded_one() {
        use crate::file_access::{AutomationRoots, confine};
        let base = std::env::temp_dir().join(format!("dc-mtef-relocated-{}", std::process::id()));
        let (inside, outside) = (base.join("in"), base.join("out"));
        std::fs::create_dir_all(&inside).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        let path = outside.join("eq.pdf");
        std::fs::write(&path, mathtype_pdf("")).unwrap();
        let mut s = crate::Session::new();
        s.execute("file.new", &serde_json::json!({})).unwrap();
        let r = s.execute("file.place", &serde_json::json!({"path": path.to_string_lossy(), "link": true, "x": 72, "y": 72})).unwrap();
        crate::cmd::native_links::wait(&mut s);
        let id = designcraft_doc::ItemId(r["id"].as_u64().unwrap());
        // The link also names a path beside a document inside the roots.
        s.edit(|d, _| {
            let aid = d.item(id).unwrap().graphic().unwrap().asset;
            let asset = std::sync::Arc::make_mut(d.assets.get_mut(&aid).unwrap());
            let mut source = asset.data.linked_source().unwrap().clone();
            source.relative = Some("eq.pdf".into());
            source.document = Some(inside.join("doc.designcraft"));
            asset.data = asset.data.with_source(source);
            Ok(serde_json::Value::Null)
        })
        .unwrap();
        let d = s.doc().unwrap().doc.clone();
        let asset = &d.assets[&d.item(id).unwrap().graphic().unwrap().asset];
        // No roots; this also leaves the bytes resident, read from the path outside.
        assert!(crate::math::equation(&d, id).is_some(), "no roots");
        assert!(asset.data.resident().is_some(), "control: bytes cached");
        let roots = AutomationRoots::new(&[&inside], &[]).unwrap().unwrap();
        let before = d.item(id).unwrap().clone();
        confine(Some(&roots), || {
            assert_eq!(crate::math::equation(&d, id), None, "no file at the path inside");
            let conv = s.execute("math.convert", &serde_json::json!({"ids": [id.0]})).unwrap();
            assert_eq!(conv["converted"], serde_json::json!([]));
            assert!(s.execute("math.insert", &serde_json::json!({"id": id.0, "latex": "x"})).is_err());
            assert_eq!(s.doc().unwrap().doc.item(id).unwrap(), &before);
            // A file this session may read that holds the bytes is theirs to read.
            std::fs::copy(&path, inside.join("eq.pdf")).unwrap();
            assert!(crate::math::equation(&d, id).is_some(), "the file inside holds the bytes");
        });
        std::fs::remove_dir_all(&base).unwrap();
    }
}
