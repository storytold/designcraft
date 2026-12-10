use std::collections::BTreeMap;
use std::io::{Cursor, Read};
use std::sync::Arc;

use designcraft_doc::build::NewDocument;
use designcraft_doc::{Document, ParaFormat, SpreadRef, Story, StoryId};
use designcraft_geom::Rect;
use zip::ZipArchive;

use super::text::{Align, text_edits};
use super::{NotKept, Overlaid, comparable, export_over_original};
use crate::{Imported, export_idml, import_idml_report, import_idml_report_with_fonts};

struct Opened {
    package: Vec<u8>,
    stories: BTreeMap<String, StoryId>,
    doc: Document,
}

fn read(bytes: &[u8]) -> Result<Imported, String> {
    import_idml_report(bytes, &|_| None).map_err(|e| e.to_string())
}

/// The document `opened` is made from: two stories, the first with a bold word in its second
/// paragraph.
fn base() -> Document {
    let mut d = Document::new(&NewDocument { pages: 2, ..Default::default() });
    let layer = d.layers[0].id;
    let text = "The first paragraph.\nSome bold words here and there.";
    let (_, one) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(40.0, 40.0, 400.0, 300.0), layer, text, ParaFormat::default()).unwrap();
    d.add_text_frame(SpreadRef::Doc(1), Rect::new(40.0, 40.0, 400.0, 300.0), layer, "Another story.", ParaFormat::default()).unwrap();
    let bold = find(text, "bold");
    Arc::make_mut(d.stories.get_mut(&one).unwrap()).format_chars(bold..bold + 4, |f| f.over.size = Some(30.0));
    d
}

/// A package with two stories, as it opens.
fn opened() -> Opened {
    Opened::of(&base())
}

fn find(text: &str, needle: &str) -> usize {
    text.find(needle).unwrap()
}

impl Opened {
    /// `d` written as a package and opened again.
    fn of(d: &Document) -> Opened {
        let package = export_idml(d);
        let imported = import_idml_report(&package, &|_| None).unwrap();
        Opened { stories: imported.story_ids.into_iter().collect(), doc: imported.document, package }
    }

    fn export(&self, doc: &Document) -> Result<Overlaid, NotKept> {
        export_over_original(doc, &self.doc, &self.package, &self.stories, &read)
    }

    fn story_with(&self, needle: &str) -> StoryId {
        *self.doc.stories.iter().find(|(_, s)| s.text.contains(needle)).unwrap().0
    }

    /// The document with `edit` made to the story holding `needle`.
    fn edited(&self, needle: &str, edit: impl FnOnce(&mut Story)) -> Document {
        let mut d = self.doc.clone();
        let id = self.story_with(needle);
        edit(Arc::make_mut(d.stories.get_mut(&id).unwrap()));
        d
    }
}

fn replace_word(story: &mut Story, word: &str, with: &str) {
    let want = story.text.replacen(word, with, 1);
    let at = find(&story.text, word);
    story.replace(at..at + word.len(), with);
    // `Story` moves a byte offset inside a character to its start: a wrong one edits elsewhere.
    assert_eq!(story.text, want);
}

/// Each entry's name and content, in order.
fn entries(package: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut archive = ZipArchive::new(Cursor::new(package)).unwrap();
    (0..archive.len())
        .map(|i| {
            let mut entry = archive.by_index(i).unwrap();
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            (entry.name().unwrap().into_owned(), bytes)
        })
        .collect()
}

fn differing(a: &[u8], b: &[u8]) -> Vec<String> {
    let (a, b) = (entries(a), entries(b));
    assert!(a.iter().map(|e| &e.0).eq(b.iter().map(|e| &e.0)), "entry names or order differ");
    a.into_iter().zip(b).filter(|(x, y)| x.1 != y.1).map(|(x, _)| x.0).collect()
}

/// An export over the original gives the document it was asked for.
fn assert_carries(out: &Overlaid, doc: &Document) {
    assert!(comparable(&read(&out.bytes).unwrap().document) == comparable(doc), "the package doesn't read back as the document");
}

#[test]
fn an_unchanged_document_gives_the_original_bytes() {
    let o = opened();
    // Edited and put back: only counters tell it apart from the opened document.
    let mut undone = o.edited("Another", |s| s.insert(0, "x"));
    let id = o.story_with("Another");
    Arc::make_mut(undone.stories.get_mut(&id).unwrap()).delete(0..1);
    undone.next_id += 5;
    for doc in [&o.doc, &undone] {
        let out = o.export(doc).unwrap();
        assert!(out.patched_stories == 0 && out.bytes == o.package);
    }
}

/// `package` without the part that says when it was made.
fn undated(package: &[u8]) -> Vec<u8> {
    let mut archive = ZipArchive::new(Cursor::new(package)).unwrap();
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..archive.len() {
        let entry = archive.by_index_raw(i).unwrap();
        if entry.name().unwrap() != "META-INF/metadata.xml" {
            out.raw_copy_file(entry).unwrap();
        }
    }
    out.finish().unwrap().into_inner()
}

/// Reading an undated package dates the document with the time of the read, which differs from one
/// read to the next.
#[test]
fn an_undated_package_is_kept_although_each_read_dates_it_anew() {
    let mut o = opened();
    o.package = undated(&o.package);
    o.doc = read(&o.package).unwrap().document;
    let doc = o.edited("Another", |s| s.insert(0, "Yet "));
    let later = std::cell::Cell::new(o.doc.created);
    let import = |bytes: &[u8]| {
        later.set(later.get() + 60);
        read(bytes).map(|mut d| {
            d.document.created = later.get();
            d
        })
    };
    for doc in [&o.doc, &doc] {
        assert!(export_over_original(doc, &o.doc, &o.package, &o.stories, &import).is_ok());
    }
}

#[test]
fn a_text_edit_changes_only_its_story_part() {
    let o = opened();
    for (word, with) in [("first", "very first"), (" paragraph", ""), ("bold", "bald"), ("there.", "there, żółw.")] {
        let doc = o.edited("bold", |s| replace_word(s, word, with));
        let out = o.export(&doc).unwrap();
        assert_eq!(differing(&o.package, &out.bytes).len(), 1, "{word}");
        assert_carries(&out, &doc);
        assert_eq!(&out.bytes[30..38], b"mimetype");
    }
}

#[test]
fn separate_edits_around_formatted_text_are_patched() {
    let o = opened();
    let doc = o.edited("bold", |s| {
        replace_word(s, "there", "where");
        replace_word(s, "first", "1st");
    });
    let mut doc = doc;
    let id = o.story_with("Another");
    replace_word(Arc::make_mut(doc.stories.get_mut(&id).unwrap()), "Another", "A second");
    let out = o.export(&doc).unwrap();
    assert_eq!(out.patched_stories, 2);
    assert_eq!(differing(&o.package, &out.bytes).len(), 2);
    assert_carries(&out, &doc);
}

/// The invariant: whatever the change, the export either reads back as the changed document or is
/// refused. None of these can be patched into a story part.
#[test]
fn no_other_change_is_dropped() {
    type Change = (&'static str, fn(&mut Document));
    let changes: [Change; 11] = [
        ("pages or page items", |d| {
            let spread = Arc::make_mut(&mut d.spreads[0]);
            let item = Arc::make_mut(&mut spread.items[0]);
            item.xf = designcraft_geom::Affine::translate((5.0, 0.0)) * item.xf;
        }),
        ("pages or page items", |d| Arc::make_mut(&mut d.spreads[1]).pages[0].width += 10.0),
        ("pages or page items", |d| Arc::make_mut(&mut d.spreads[0]).items.clear()),
        ("styles", |d| Arc::make_mut(&mut d.styles).paragraph[0].chars.size = Some(41.0)),
        ("swatches", |d| {
            d.swatches.pop();
        }),
        ("layers", |d| d.layers[0].visible = !d.layers[0].visible),
        ("document setup", |d| d.settings.bleed[0] += 3.0),
        ("character formatting", |d| {
            let story = Arc::make_mut(d.stories.values_mut().next().unwrap());
            story.format_chars(0..3, |f| f.over.size = Some(22.0));
        }),
        ("paragraph formatting", |d| {
            let story = Arc::make_mut(d.stories.values_mut().next().unwrap());
            story.paras[0].para.space_before = Some(9.0);
        }),
        ("text of a story", |d| {
            // An inserted text variable is a marker character in the story.
            let story = Arc::make_mut(d.stories.values_mut().next().unwrap());
            story.insert(0, &designcraft_doc::vars::var_char(0).unwrap().to_string());
        }),
        ("an added or removed story", |d| {
            let layer = d.layers[0].id;
            d.add_text_frame(SpreadRef::Doc(0), Rect::new(10.0, 400.0, 100.0, 450.0), layer, "new", ParaFormat::default()).unwrap();
        }),
    ];
    let o = opened();
    for (named, change) in changes {
        // Alone, and beside a text edit that could be patched by itself.
        for base in [o.doc.clone(), o.edited("Another", |s| s.insert(0, "Yet "))] {
            let mut doc = base;
            change(&mut doc);
            assert!(comparable(&doc) != comparable(&o.doc), "{named}: nothing changed");
            match o.export(&doc) {
                Ok(out) => panic!("{named}: kept the original with {} stories patched", out.patched_stories),
                Err(e) => assert!(e.0.contains(named), "{named}: {e}"),
            }
        }
    }
}

#[test]
fn a_story_edit_the_patcher_cannot_express_is_refused() {
    let o = opened();
    // Typed text in a format nothing next to it has.
    let doc = o.edited("Another", |s| {
        s.insert(0, "Big ");
        s.format_chars(0..3, |f| f.over.size = Some(50.0));
    });
    assert!(o.export(&doc).is_err());
}

#[test]
fn a_package_that_cannot_be_read_again_is_refused() {
    let o = opened();
    let doc = o.edited("Another", |s| s.insert(0, "Yet "));
    assert!(export_over_original(&doc, &o.doc, b"not a package", &o.stories, &read).is_err());
}

#[test]
fn text_edits_turn_one_text_into_the_other() {
    let apply = |old: &str, edits: &[crate::overlay::TextEdit]| {
        let mut chars: Vec<char> = old.chars().collect();
        for e in edits.iter().rev() {
            chars.splice(e.range.clone(), e.text.chars());
        }
        chars.into_iter().collect::<String>()
    };
    let texts = ["", "a", "aaaa", "abcabba", "cbabac", "the quick brown fox", "The quick, brown fox!", "żółć\nżół", "x\n\ny"];
    for old in texts {
        for new in texts.into_iter().filter(|new| *new != old) {
            for align in [Align::Front, Align::Back, Align::Pieces] {
                let edits = text_edits(old, new, align);
                assert_eq!(apply(old, &edits), new, "{old:?} -> {new:?}");
                assert!(edits.windows(2).all(|w| w[0].range.end < w[1].range.start), "{old:?} -> {new:?}: edits touch");
            }
        }
    }
}

/// `package` with one more entry, which the designmap says nothing about.
fn with_entry(package: &[u8], name: &str, bytes: &[u8]) -> Vec<u8> {
    let mut archive = ZipArchive::new(Cursor::new(package)).unwrap();
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..archive.len() {
        out.raw_copy_file(archive.by_index_raw(i).unwrap()).unwrap();
    }
    out.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
    std::io::Write::write_all(&mut out, bytes).unwrap();
    out.finish().unwrap().into_inner()
}

/// Only what the designmap includes is part of the document, whatever else lies beside it.
#[test]
fn story_parts_the_designmap_does_not_include_are_left_alone() {
    let o = opened();
    let (name, part) =
        entries(&o.package).into_iter().find(|(n, b)| n.starts_with("Stories/") && String::from_utf8_lossy(b).contains("Another")).unwrap();
    let orphan = String::from_utf8(part).unwrap().replace("Another", "Orphaned");
    let package = with_entry(&o.package, "Stories/Story_orphan.xml", orphan.as_bytes());
    let doc = o.edited("Another", |s| s.insert(0, "Yet "));
    let out = export_over_original(&doc, &o.doc, &package, &o.stories, &read).unwrap();
    assert_eq!(differing(&package, &out.bytes), [name]);
    assert_carries(&out, &doc);
}

/// A See reference is no part of any story's XML: it opens as a marker at the start of the first
/// story with text, wherever it was typed.
#[test]
fn text_edits_after_generated_index_markers_are_patched() {
    let mut d = base();
    let last = *d.stories.keys().last().unwrap();
    let see =
        designcraft_doc::IndexRef { topics: vec!["Spacing".into()], sort: vec![], range: designcraft_doc::index::IndexRange::See("Type".into()) };
    Arc::make_mut(d.stories.get_mut(&last).unwrap()).insert_index_ref(3, see);
    let o = Opened::of(&d);
    let first = o.doc.stories.values().next().unwrap();
    assert!(first.text.starts_with(designcraft_doc::INDEX_MARK), "the marker opens in the first story");
    for (needle, word, with) in [("bold", "first", "very first"), ("bold", "there.", "there, żółw."), ("Another", "Another", "A second")] {
        let doc = o.edited(needle, |s| replace_word(s, word, with));
        let out = o.export(&doc).unwrap_or_else(|e| panic!("{word}: {e}"));
        assert_eq!(out.patched_stories, 1, "{word}");
        assert_carries(&out, &doc);
    }
}

/// The marker is a private use character, which a package may hold as ordinary text: it is in the
/// part, unlike the generated markers, so it takes part in the edits.
#[test]
fn text_edits_in_a_story_that_itself_starts_with_the_marker_character_are_patched() {
    let o = opened();
    let (name, part) =
        entries(&o.package).into_iter().find(|(n, b)| n.starts_with("Stories/") && String::from_utf8_lossy(b).contains("Another")).unwrap();
    let marked = String::from_utf8(part).unwrap().replace("Another", &format!("{}Another", designcraft_doc::INDEX_MARK));
    let mut stories = BTreeMap::new();
    let package = {
        let mut parts = super::parts::Parts::new();
        parts.insert(name, marked.into_bytes());
        super::parts::merge(&o.package, &parts).unwrap()
    };
    let imported = import_idml_report(&package, &|_| None).unwrap();
    stories.extend(imported.story_ids);
    let o = Opened { package, stories, doc: imported.document };
    let doc = o.edited("Another", |s| {
        let want = format!("{} More.", s.text);
        s.insert(s.text.len(), " More.");
        assert_eq!(s.text, want);
    });
    let out = o.export(&doc).unwrap();
    assert_carries(&out, &doc);
}

/// The package has nowhere to put text in front of a generated marker.
#[test]
fn typing_in_front_of_generated_index_markers_is_refused() {
    let mut d = base();
    let last = *d.stories.keys().last().unwrap();
    let see =
        designcraft_doc::IndexRef { topics: vec!["Spacing".into()], sort: vec![], range: designcraft_doc::index::IndexRange::See("Type".into()) };
    Arc::make_mut(d.stories.get_mut(&last).unwrap()).insert_index_ref(3, see);
    let o = Opened::of(&d);
    let e = o.export(&o.edited("bold", |s| s.insert(0, "Yet "))).unwrap_err();
    assert!(e.0.contains("cross-references"), "{e}");
}

/// `count` stories whose text is `aa`, the second character in size 30, as they open.
fn aa_stories(count: usize) -> Opened {
    let mut d = Document::new(&NewDocument::default());
    let layer = d.layers[0].id;
    for _ in 0..count {
        let (_, id) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(40.0, 40.0, 400.0, 300.0), layer, "aa", ParaFormat::default()).unwrap();
        Arc::make_mut(d.stories.get_mut(&id).unwrap()).format_chars(1..2, |f| f.over.size = Some(30.0));
    }
    Opened::of(&d)
}

/// `o` with an `a` typed in each story, in turn at its start and at its end: the same text, in the
/// format that only one reading of the edit gives.
fn typed_at_either_end(o: &Opened) -> Document {
    let mut d = o.doc.clone();
    for (i, story) in d.stories.values_mut().enumerate() {
        let at = if i % 2 == 0 { 0 } else { 2 };
        Arc::make_mut(story).insert(at, "a");
        assert_eq!(story.text, "aaa");
    }
    d
}

/// Where typed text goes among equal characters decides the format it takes, so a story may need
/// the edit read from the front and another the same edit read from the back.
#[test]
fn each_story_gets_the_reading_of_its_edit_that_gives_its_formats() {
    let o = aa_stories(2);
    let both = typed_at_either_end(&o);
    // Each alone is patched, in its own reading.
    for (id, story) in &both.stories {
        let mut one = o.doc.clone();
        one.stories.insert(*id, story.clone());
        assert_carries(&o.export(&one).unwrap(), &one);
    }
    let out = o.export(&both).unwrap();
    assert_eq!(out.patched_stories, 2);
    assert_carries(&out, &both);
}

/// Choosing each story's reading reads the whole package, so it mustn't do that for each story:
/// the work would grow with the square of the number of stories.
#[test]
fn more_changed_stories_do_not_mean_more_reads_of_the_package() {
    let reads = |count: usize| {
        let o = aa_stories(count);
        let doc = typed_at_either_end(&o);
        let calls = std::cell::Cell::new(0);
        let import = |bytes: &[u8]| {
            calls.set(calls.get() + 1);
            read(bytes)
        };
        let out = export_over_original(&doc, &o.doc, &o.package, &o.stories, &import).unwrap();
        assert_eq!(out.patched_stories, count);
        assert_carries(&out, &doc);
        calls.get()
    };
    let (few, many) = (reads(2), reads(10));
    assert!(many <= few, "{few} reads for 2 stories, {many} for 10");
}

/// `package` with the entry `name` followed by `padding` spaces, which XML allows after the root.
fn with_padded_entry(package: &[u8], name: &str, padding: usize) -> Vec<u8> {
    let mut archive = ZipArchive::new(Cursor::new(package)).unwrap();
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..archive.len() {
        let entry = archive.by_index_raw(i).unwrap();
        if entry.name().unwrap() != name {
            out.raw_copy_file(entry).unwrap();
            continue;
        }
        drop(entry);
        let mut bytes = Vec::new();
        archive.by_index(i).unwrap().read_to_end(&mut bytes).unwrap();
        bytes.resize(bytes.len() + padding, b' ');
        out.start_file(name, zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated)).unwrap();
        std::io::Write::write_all(&mut out, &bytes).unwrap();
    }
    out.finish().unwrap().into_inner()
}

/// The reader takes parts far larger than the patcher reads: the refusal says that is why. Only
/// the parts of changed stories have to be read.
#[test]
fn only_a_changed_story_in_a_part_too_large_to_patch_is_refused_for_its_size() {
    let o = opened();
    let (name, _) =
        entries(&o.package).into_iter().find(|(n, b)| n.starts_with("Stories/") && String::from_utf8_lossy(b).contains("Another")).unwrap();
    let package = with_padded_entry(&o.package, &name, 17 << 20);
    let doc = o.edited("Another", |s| s.insert(0, "Yet "));
    let e = export_over_original(&doc, &o.doc, &package, &o.stories, &read).unwrap_err();
    assert!(e.0.contains("MiB"), "{e}");

    let other = o.edited("bold", |s| replace_word(s, "first", "very first"));
    let out = export_over_original(&other, &o.doc, &package, &o.stories, &read).unwrap();
    assert_eq!(differing(&package, &out.bytes).len(), 1);
    assert_carries(&out, &other);

    // A story that is in no part: which story a skipped part holds is not known, so the size is
    // only offered as a possible reason.
    let mut stories = o.stories.clone();
    let id = o.story_with("bold");
    stories.retain(|_, held| *held != id);
    stories.insert("nowhere".into(), id);
    let e = export_over_original(&other, &o.doc, &package, &stories, &read).unwrap_err();
    assert!(e.0.contains("nowhere") && e.0.contains("may be"), "{e}");
}

/// The patcher reads a story part without fonts, while the import that opens and reads back the
/// package finds the glyph's character: a paragraph with a glyph bullet is still patched.
#[test]
fn a_story_with_a_glyph_bullet_is_patched_and_reads_back() {
    let package = with_glyph_bullet(&export_idml(&base()), "Another story.");
    let read = |bytes: &[u8]| import_idml_report_with_fonts(bytes, &|_| None, &Default::default(), &|_, _, _| Some('4')).map_err(|e| e.to_string());
    let imported = read(&package).unwrap();
    let o = Opened { stories: imported.story_ids.into_iter().collect(), doc: imported.document, package };
    let id = o.story_with("Another");
    assert_eq!(o.doc.stories[&id].paras[0].para.bullet_char.as_deref(), Some("4"));
    let doc = o.edited("Another", |s| s.insert(0, "Yet "));
    let out = export_over_original(&doc, &o.doc, &o.package, &o.stories, &read).unwrap();
    assert_eq!(out.patched_stories, 1);
    assert!(comparable(&read(&out.bytes).unwrap().document) == comparable(&doc));
}

/// `package` with a `GlyphWithFont` bullet set on the paragraph range of the story holding `text`.
fn with_glyph_bullet(package: &[u8], text: &str) -> Vec<u8> {
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let mut archive = ZipArchive::new(Cursor::new(package)).unwrap();
    let mut changed = 0;
    for (i, (name, content)) in entries(package).into_iter().enumerate() {
        let part = String::from_utf8_lossy(&content);
        if !name.starts_with("Stories/") || !part.contains(text) {
            out.raw_copy_file(archive.by_index_raw(i).unwrap()).unwrap();
            continue;
        }
        let start = part.find("<ParagraphStyleRange").unwrap();
        let end = start + part[start..].find('>').unwrap() + 1;
        let bullet = r#"<Properties><BulletChar BulletCharacterType="GlyphWithFont" BulletCharacterValue="23"/><BulletsFont type="string">Webdings</BulletsFont><BulletsFontStyle type="string">Regular</BulletsFontStyle></Properties>"#;
        assert!(!part[end..].trim_start().starts_with("<Properties"), "{part}");
        out.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        std::io::Write::write_all(&mut out, format!("{}{bullet}{}", &part[..end], &part[end..]).as_bytes()).unwrap();
        changed += 1;
    }
    assert_eq!(changed, 1);
    out.finish().unwrap().into_inner()
}
