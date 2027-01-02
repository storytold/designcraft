//! craft-epub writes `nav.xhtml` and states the package's language for all of it, so the
//! languages its text is actually in are put in afterwards.

use std::io::{Cursor, Read, Write};

use std::collections::BTreeSet;

use super::BTreeMap;
use super::markup::EpubError;

const NAV: &str = "OEBPS/nav.xhtml";

fn missing(what: &str) -> EpubError {
    EpubError(format!("EPUB navigation: {what} not found"))
}

fn lang_attrs(tag: &str) -> String {
    format!(" lang=\"{tag}\" xml:lang=\"{tag}\"")
}

/// `epub` with its navigation document in `content` instead of the `package` language, its heading
/// in `heading`, and each link in `links` (by `href`) in the language given there.
pub(crate) fn tag_languages(
    epub: Vec<u8>,
    package: &str,
    content: &str,
    heading: &str,
    links: &BTreeMap<String, String>,
) -> Result<Vec<u8>, EpubError> {
    if package == content && heading == content && links.values().all(|tag| tag == content) {
        return Ok(epub);
    }
    let fail = |e: zip::result::ZipError| EpubError(e.to_string());
    let io = |e: std::io::Error| EpubError(e.to_string());
    let mut source = zip::ZipArchive::new(Cursor::new(epub)).map_err(fail)?;
    if source.index_for_name(NAV).is_none() {
        return Err(missing("nav.xhtml"));
    }
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for index in 0..source.len() {
        if source.index_for_name(NAV) == Some(index) {
            let mut nav = String::new();
            source.by_index(index).map_err(fail)?.read_to_string(&mut nav).map_err(io)?;
            let options = zip::write::SimpleFileOptions::default().last_modified_time(zip::DateTime::default());
            out.start_file(NAV, options).map_err(fail)?;
            out.write_all(tagged(&nav, package, content, heading, links)?.as_bytes()).map_err(io)?;
        } else {
            out.raw_copy_file(source.by_index_raw(index).map_err(fail)?).map_err(fail)?;
        }
    }
    Ok(out.finish().map_err(fail)?.into_inner())
}

fn tagged(nav: &str, package: &str, content: &str, heading: &str, links: &BTreeMap<String, String>) -> Result<String, EpubError> {
    // craft-epub writes a tag it doesn't accept as `und`.
    let package = if craft_epub::valid_language_tag(package) { package } else { "und" };
    let root = || missing("the root element's language");
    let (prolog, rest) = nav.split_once("<html").ok_or_else(root)?;
    let (attrs, body) = rest.split_once('>').ok_or_else(root)?;
    let stated = format!(" xml:lang=\"{package}\" lang=\"{package}\"");
    if !attrs.contains(&stated) {
        return Err(root());
    }
    let attrs = attrs.replacen(&stated, &format!(" xml:lang=\"{content}\" lang=\"{content}\""), 1);
    if !body.contains("<h1>") {
        return Err(missing("the heading"));
    }
    let mut nav = format!("{prolog}<html{attrs}>{body}");
    if heading != content {
        nav = nav.replacen("<h1>", &format!("<h1{}>", lang_attrs(heading)), 1);
    }
    // Labels are escaped, so only links start with this.
    let mut parts = nav.split("<a href=\"");
    let mut out = parts.next().unwrap_or_default().to_owned();
    let mut seen = BTreeSet::new();
    for part in parts {
        out.push_str("<a href=\"");
        let link = part.split_once("\">").and_then(|(href, rest)| links.get(href).map(|tag| (href, tag, rest)));
        if let Some((href, ..)) = link {
            seen.insert(href);
        }
        match link.filter(|(_, tag, _)| *tag != content) {
            Some((href, tag, rest)) => {
                out.push_str(href);
                out.push('"');
                out.push_str(&lang_attrs(tag));
                out.push('>');
                out.push_str(rest);
            }
            None => out.push_str(part),
        }
    }
    match links.keys().find(|href| !seen.contains(href.as_str())) {
        Some(href) => Err(missing(&format!("the link to {href}"))),
        None => Ok(out),
    }
}
