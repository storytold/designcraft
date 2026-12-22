//! The parts of a package: finding the ones a patcher rewrites, and putting the new ones in.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{Cursor, Read, Write};

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use super::NotKept;

/// The largest story part that is read to be patched.
const MAX_PART: u64 = 16 << 20;

/// The new bytes of the entries that changed, by entry name.
pub(super) type Parts = BTreeMap<String, Vec<u8>>;

fn zip_error(e: impl std::fmt::Display) -> NotKept {
    NotKept(format!("the original package can't be copied: {e}"))
}

/// The number of entries the package's end record states.
fn stated_entries(package: &[u8]) -> Option<usize> {
    let end = package.windows(4).rposition(|w| w == b"PK\x05\x06")?;
    let count = package.get(end + 10..end + 12)?;
    let count = u16::from_le_bytes(count.try_into().ok()?);
    (count != u16::MAX).then_some(usize::from(count))
}

/// A part name as the designmap and the archive may differently write it.
fn part_name(name: &str) -> String {
    let decoded = craft_idml::value::percent_decode(&name.replace('\\', "/"));
    let mut rest = decoded.as_str();
    while let Some(shorter) = rest.strip_prefix("./").or_else(|| rest.strip_prefix('/')) {
        rest = shorter;
    }
    rest.to_lowercase()
}

/// The archive entries the designmap includes as stories, found as import finds them: by exact
/// name, else however the name is written. Anything else in the package is no part of the
/// document.
fn included_stories(package: &[u8], archive: &mut ZipArchive<Cursor<&[u8]>>) -> Result<BTreeSet<usize>, NotKept> {
    let mut reader = craft_idml::Package::open(package).map_err(zip_error)?;
    let designmap = reader.xml("designmap.xml").map_err(zip_error)?.ok_or_else(|| zip_error("it has no designmap"))?;
    let entries = Entries::of(archive)?;
    let sources = designmap.elements().filter(|e| e.name == "idPkg:Story").filter_map(|e| e.attr("src"));
    Ok(sources.filter_map(|src| entries.find(src)).collect())
}

/// The archive's entries, found as import finds a part.
pub(super) struct Entries {
    exact: HashMap<String, usize>,
    loose: HashMap<String, usize>,
}

impl Entries {
    fn of(archive: &mut ZipArchive<Cursor<&[u8]>>) -> Result<Self, NotKept> {
        let (mut exact, mut loose) = (HashMap::new(), HashMap::new());
        for i in 0..archive.len() {
            let name = archive.by_index_raw(i).map_err(zip_error)?.name().map_err(zip_error)?.into_owned();
            loose.entry(part_name(&name)).or_insert(i);
            exact.entry(name).or_insert(i);
        }
        Ok(Entries { exact, loose })
    }

    fn find(&self, src: &str) -> Option<usize> {
        self.exact.get(src).or_else(|| self.loose.get(&part_name(src))).copied()
    }
}

/// The entry name, as the archive writes it, of each part in `sources`; a part with no entry is
/// left out, and one named twice is listed once.
pub(super) fn entry_names<'a>(package: &[u8], sources: impl Iterator<Item = &'a str>) -> Result<BTreeSet<String>, NotKept> {
    let mut archive = ZipArchive::new(Cursor::new(package)).map_err(zip_error)?;
    let entries = Entries::of(&mut archive)?;
    sources
        .filter_map(|src| entries.find(src))
        .map(|i| Ok(archive.by_index_raw(i).map_err(zip_error)?.name().map_err(zip_error)?.into_owned()))
        .collect()
}

/// The story parts named by `selfs`: `Self` → (entry name, bytes). Each has to be in one part.
pub(super) fn story_parts(package: &[u8], selfs: &BTreeSet<&str>) -> Result<BTreeMap<String, (String, Vec<u8>)>, NotKept> {
    let mut archive = ZipArchive::new(Cursor::new(package)).map_err(zip_error)?;
    let mut out = BTreeMap::new();
    let mut too_large = 0usize;
    for i in included_stories(package, &mut archive)? {
        let entry = archive.by_index(i).map_err(zip_error)?;
        let name = entry.name().map_err(zip_error)?.into_owned();
        let mut bytes = Vec::new();
        entry.take(MAX_PART + 1).read_to_end(&mut bytes).map_err(zip_error)?;
        if bytes.len() as u64 > MAX_PART {
            too_large += 1;
            continue;
        }
        let Ok(root) = craft_idml::parse_part(&bytes) else { continue };
        for child in &root.children {
            let craft_idml::Node::El(e) = child else { continue };
            if e.name != "Story" {
                continue;
            }
            if let Some(id) = craft_idml::model::Story::from_el(e).values.self_id()
                && selfs.contains(id)
                && out.insert(id.to_string(), (name.clone(), bytes.clone())).is_some()
            {
                return Err(NotKept(format!("story {id} is in more than one part of the original package")));
            }
        }
    }
    // A part this large is not read, so which story it holds is not known: don't say that the story
    // has no part, nor that its size is surely why.
    if let Some(missing) = selfs.iter().find(|name| !out.contains_key(**name)).filter(|_| too_large > 0) {
        return Err(NotKept(format!(
            "story {missing} was not found in the story parts read; it may be in one of {too_large} larger than the {} MiB read",
            MAX_PART >> 20
        )));
    }
    Ok(out)
}

/// `package` with the entries in `parts` replaced; every other entry is copied as it is stored,
/// in the same order.
pub(super) fn merge(package: &[u8], parts: &Parts) -> Result<Vec<u8>, NotKept> {
    let mut archive = ZipArchive::new(Cursor::new(package)).map_err(zip_error)?;
    if stated_entries(package) != Some(archive.len()) {
        return Err(zip_error("its entries can't all be told apart"));
    }
    let mut out = ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..archive.len() {
        let entry = archive.by_index_raw(i).map_err(zip_error)?;
        let name = entry.name().map_err(zip_error)?.into_owned();
        if i == 0 && (name != "mimetype" || entry.compression() != CompressionMethod::Stored) {
            return Err(zip_error("it doesn't start with a stored mimetype entry"));
        }
        match parts.get(&name) {
            Some(bytes) => {
                let mut options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
                if let Some(time) = entry.last_modified() {
                    options = options.last_modified_time(time);
                }
                drop(entry);
                out.start_file(name, options).map_err(zip_error)?;
                out.write_all(bytes).map_err(zip_error)?;
            }
            None => out.raw_copy_file(entry).map_err(zip_error)?,
        }
    }
    Ok(out.finish().map_err(zip_error)?.into_inner())
}
