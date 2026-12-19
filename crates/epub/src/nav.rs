//! craft-epub writes `nav.xhtml` and states the package's language for all of it, so the
//! languages its text is actually in are put in afterwards.

use std::io::{Cursor, Read, Write};

use super::BTreeMap;
use super::markup::EpubError;

const NAV: &str = "OEBPS/nav.xhtml";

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
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for index in 0..source.len() {
        if source.index_for_name(NAV) == Some(index) {
            let mut nav = String::new();
            source.by_index(index).map_err(fail)?.read_to_string(&mut nav).map_err(io)?;
            let options = zip::write::SimpleFileOptions::default().last_modified_time(zip::DateTime::default());
            out.start_file(NAV, options).map_err(fail)?;
            out.write_all(tagged(&nav, package, content, heading, links).as_bytes()).map_err(io)?;
        } else {
            out.raw_copy_file(source.by_index_raw(index).map_err(fail)?).map_err(fail)?;
        }
    }
    Ok(out.finish().map_err(fail)?.into_inner())
}

fn tagged(nav: &str, package: &str, content: &str, heading: &str, links: &BTreeMap<String, String>) -> String {
    // craft-epub writes a tag it doesn't accept as `und`.
    let package = if craft_epub::valid_language_tag(package) { package } else { "und" };
    let mut nav = nav.replacen(&format!("xml:lang=\"{package}\" lang=\"{package}\""), &format!("xml:lang=\"{content}\" lang=\"{content}\""), 1);
    if heading != content {
        nav = nav.replacen("<h1>", &format!("<h1{}>", lang_attrs(heading)), 1);
    }
    // Labels are escaped, so only links start with this.
    let mut parts = nav.split("<a href=\"");
    let mut out = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        out.push_str("<a href=\"");
        match part.split_once("\">").and_then(|(href, rest)| links.get(href).filter(|tag| *tag != content).map(|tag| (href, tag, rest))) {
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
    out
}
