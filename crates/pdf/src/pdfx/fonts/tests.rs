use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use super::{DEPTH_WARNING, FontScan, LIMIT_WARNING, unembedded_fonts};
use crate::check_pdfx4;
use crate::pdfx::tests::{place, tiny_pdf_with, x4};
use designcraft_doc::{Document, build::NewDocument};

fn stream(entries: &str, content: &str) -> String {
    format!("<<{entries}/Length {}>>\nstream\n{content}\nendstream", content.len())
}

fn fanout_pdf(levels: usize) -> Vec<u8> {
    let mut objects = vec![
        "<</Type/Catalog/Pages 2 0 R>>".to_string(),
        "<</Type/Pages/Kids[3 0 R]/Count 1>>".to_string(),
        "<</Type/Page/Parent 2 0 R/MediaBox[0 0 100 100]/Resources<</XObject<</Next 5 0 R>>>>/Contents 4 0 R>>".to_string(),
        stream("", "/Next Do"),
    ];
    for level in 0..levels {
        let resources = if level + 1 == levels {
            "/Font<</F1<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>>>".to_string()
        } else {
            format!("/XObject<</Next {} 0 R>>", level + 6)
        };
        let content = if level + 1 == levels { "BT /F1 12 Tf (bottom) Tj ET".to_string() } else { "/Next Do\n".repeat(10) };
        objects.push(stream(&format!("/Type/XObject/Subtype/Form/BBox[0 0 100 100]/Resources<<{resources}>>"), &content));
    }
    pdf_objects(&objects)
}

fn pdf_objects(objects: &[String]) -> Vec<u8> {
    let mut bytes = b"%PDF-1.6\n".to_vec();
    let mut offsets = Vec::new();
    for (i, object) in objects.iter().enumerate() {
        offsets.push(bytes.len());
        bytes.extend_from_slice(format!("{} 0 obj\n{object}\nendobj\n", i + 1).as_bytes());
    }
    let xref = bytes.len();
    bytes.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f\r\n", objects.len() + 1).as_bytes());
    for offset in offsets {
        bytes.extend_from_slice(format!("{offset:010} 00000 n\r\n").as_bytes());
    }
    bytes.extend_from_slice(format!("trailer\n<</Size {}/Root 1 0 R>>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1).as_bytes());
    bytes
}

#[test]
fn nested_form_fanout_is_memoized_and_reports_bottom_font() {
    let bytes = fanout_pdf(16);
    let pdf = craft_pdf::syntax::Pdf::new(bytes.clone()).unwrap();
    let page = pdf.pages().first().unwrap();
    let mut scan = FontScan::default();
    let start = Instant::now();
    scan.content(page.page_stream().unwrap(), page.resources(), 0);
    assert!(start.elapsed() < Duration::from_millis(500));
    assert_eq!(scan.operations, 155);
    assert_eq!(scan.completed.len(), 16);
    assert!(!scan.limited);
    assert!(!scan.depth_limited);
    assert_eq!(scan.found.into_iter().collect::<Vec<_>>(), ["Helvetica"]);
    assert!(check_pdfx4(&bytes).iter().any(|w| w.contains("Helvetica isn't embedded")));
}

#[test]
fn placed_pdf_nested_form_fanout_reports_unembedded_font() {
    let mut doc = Document::new(&NewDocument::default());
    place(&mut doc, "fanout.pdf", fanout_pdf(14), (100.0, 100.0), (72.0, 72.0));
    let report = x4(&doc);
    assert!(report.warnings.iter().any(|w| w.contains("Helvetica isn't embedded")), "{:?}", report.warnings);
}

#[test]
fn form_memo_resolves_resource_names_in_each_parent_context() {
    let wrapper = |font: &str| {
        stream(
            &format!("/Type/XObject/Subtype/Form/BBox[0 0 100 100]/Resources<</Font<</F1<</Type/Font/Subtype/Type1/BaseFont/{font}>>>>>>"),
            "/Shared Do",
        )
    };
    let bytes = pdf_objects(&[
        "<</Type/Catalog/Pages 2 0 R>>".into(),
        "<</Type/Pages/Kids[3 0 R]/Count 1>>".into(),
        "<</Type/Page/Parent 2 0 R/MediaBox[0 0 100 100]/Resources<</XObject<</A 5 0 R/B 6 0 R/Shared 7 0 R>>>>/Contents 4 0 R>>".into(),
        stream("", "/A Do /B Do"),
        wrapper("Helvetica"),
        wrapper("Times-Roman"),
        stream("/Type/XObject/Subtype/Form/BBox[0 0 100 100]", "BT /F1 12 Tf (shared) Tj ET"),
    ]);
    let issues = unembedded_fonts(&bytes);
    assert_eq!(issues.len(), 2, "{issues:?}");
    assert!(issues.iter().any(|w| w.contains("Helvetica isn't embedded")));
    assert!(issues.iter().any(|w| w.contains("Times-Roman isn't embedded")));
}

#[test]
fn form_memo_replays_font_findings_on_each_page() {
    let page = "<</Type/Page/Parent 2 0 R/MediaBox[0 0 100 100]/Resources<</XObject<</Shared 6 0 R>>>>/Contents 5 0 R>>";
    let bytes = pdf_objects(&[
        "<</Type/Catalog/Pages 2 0 R>>".into(),
        "<</Type/Pages/Kids[3 0 R 4 0 R]/Count 2>>".into(),
        page.into(),
        page.into(),
        stream("", "/Shared Do"),
        stream(
            "/Type/XObject/Subtype/Form/BBox[0 0 100 100]/Resources<</Font<</F1<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>>>>>",
            "BT /F1 12 Tf (shared) Tj ET",
        ),
    ]);
    let issues = unembedded_fonts(&bytes);
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert!(issues[0].contains("(pages 1, 2)"), "{issues:?}");
}

#[test]
fn form_memo_keeps_inherited_font_and_resource_contexts_distinct() {
    let draw = "BT (inherited) Tj /F1 12 Tf (resource) Tj ET";
    let form = stream("/Type/XObject/Subtype/Form/BBox[0 0 100 100]", draw);
    let entries = "/Resources<</Font<</F1<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>/F2<</Type/Font/Subtype/Type1/BaseFont/Times-Roman>>>>/XObject<</X1 6 0 R>>>>";
    let bytes = tiny_pdf_with(entries, "/F1 12 Tf /X1 Do /F2 12 Tf /X1 Do", &form);
    let issues = unembedded_fonts(&bytes);
    assert_eq!(issues.len(), 2, "{issues:?}");
    assert!(issues.iter().any(|w| w.contains("Times-Roman isn't embedded")));
}

#[test]
fn font_scan_operation_budget_warns_instead_of_silently_truncating() {
    // Many saved states, then many operators that cost only parsing.
    for content in ["q Q\n".repeat(150_000), "n\n".repeat(2_100_000)] {
        let bytes = tiny_pdf_with("/Resources<<>>", &content, "<<>>");
        assert_eq!(unembedded_fonts(&bytes), [LIMIT_WARNING]);
    }
}

/// A document whose pages share one content stream, except the last, which has its own.
fn book_pdf(pages: usize, shared: &str, last: &str) -> Vec<u8> {
    let kids: String = (0..pages).map(|i| format!("{} 0 R ", i + 5)).collect();
    let mut objects = vec![
        "<</Type/Catalog/Pages 2 0 R>>".to_string(),
        format!("<</Type/Pages/Kids[{kids}]/Count {pages}>>"),
        stream("", shared),
        stream("", last),
    ];
    for i in 0..pages {
        let content = if i + 1 == pages { 4 } else { 3 };
        objects.push(format!(
            "<</Type/Page/Parent 2 0 R/MediaBox[0 0 100 100]/Resources<</Font<</F1<</Type/Font/Subtype/Type1/BaseFont/Embedded/FontDescriptor<</FontFile2 3 0 R>>>>/F2<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>>>>>/Contents {content} 0 R>>"
        ));
    }
    pdf_objects(&objects)
}

#[test]
fn a_long_book_is_scanned_to_its_last_page() {
    let line = "q 1 0 0 1 0 0 cm 0 0 0 1 k BT 0 Tr /F1 12 Tf 1 0 0 1 0 0 Tm [(x)] TJ ET Q\n";
    let issues = unembedded_fonts(&book_pdf(400, &line.repeat(45), "BT /F2 12 Tf (last) Tj ET"));
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert!(issues[0].contains("Helvetica isn't embedded (page 400)"), "{issues:?}");
}

#[test]
fn a_long_scan_of_bulky_content_is_cut_off() {
    // Few enough operators to fit, but every page makes the same large stream be read again.
    let bulky = format!("{}{}", "n\n".repeat(5_000), " ".repeat(4 << 20));
    assert_eq!(unembedded_fonts(&book_pdf(40, &bulky, "n")), [LIMIT_WARNING]);
}

#[test]
fn content_read_before_the_long_scan_does_not_use_up_its_budget() {
    // More than the long-scan budget of content, all read before the operator mark is passed.
    let bulky = format!("n{}", " ".repeat(4 << 20));
    let last = format!("{}BT /F2 12 Tf (last) Tj ET", "n\n".repeat(100_001));
    let issues = unembedded_fonts(&book_pdf(20, &bulky, &last));
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert!(issues[0].contains("Helvetica isn't embedded (page 20)"), "{issues:?}");
}

#[test]
fn font_scan_depth_limit_warns_instead_of_silently_truncating() {
    // The font is two levels below the deepest form followed, and every level draws the next
    // ten times: memo replays of the cut-short subtree still give one warning.
    assert_eq!(unembedded_fonts(&fanout_pdf(18)), [DEPTH_WARNING]);
}

#[test]
fn font_scan_cycles_are_not_reported_as_incomplete() {
    let font = "/Font<</F1<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>>>";
    let bytes = pdf_objects(&[
        "<</Type/Catalog/Pages 2 0 R>>".to_string(),
        "<</Type/Pages/Kids[3 0 R]/Count 1>>".to_string(),
        "<</Type/Page/Parent 2 0 R/MediaBox[0 0 100 100]/Resources<</XObject<</A 5 0 R>>>>/Contents 4 0 R>>".to_string(),
        stream("", "/A Do"),
        stream(&format!("/Type/XObject/Subtype/Form/BBox[0 0 100 100]/Resources<<{font}/XObject<</B 6 0 R>>>>"), "BT /F1 12 Tf (a) Tj ET /B Do"),
        stream("/Type/XObject/Subtype/Form/BBox[0 0 100 100]/Resources<</XObject<</A 5 0 R/B 6 0 R>>>>", "/A Do /B Do"),
    ]);
    let warnings = unembedded_fonts(&bytes);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("Helvetica isn't embedded"), "{warnings:?}");
}

#[test]
fn type3_message_names_the_font_and_its_first_page() {
    let font =
        "/Type/Font/Subtype/Type3/Name/ABCDEF+Foo-Bold/FontBBox[0 0 1 1]/FontMatrix[1 0 0 1 0 0]/CharProcs<<>>/FirstChar 0/LastChar 0/Widths[1]";
    let plain = "<</Type/Page/Parent 2 0 R/MediaBox[0 0 100 100]/Resources<<>>/Contents 7 0 R>>";
    let direct = format!("<</Type/Page/Parent 2 0 R/MediaBox[0 0 100 100]/Resources<</Font<</F1<<{font}>>>>>>/Contents 7 0 R>>");
    // The last page reaches the same font through a form.
    let via_form = "<</Type/Page/Parent 2 0 R/MediaBox[0 0 100 100]/Resources<</XObject<</X 8 0 R>>>>/Contents 7 0 R>>";
    let bytes = pdf_objects(&[
        "<</Type/Catalog/Pages 2 0 R>>".into(),
        "<</Type/Pages/Kids[3 0 R 4 0 R 5 0 R 6 0 R]/Count 4>>".into(),
        plain.into(),
        plain.into(),
        direct,
        via_form.into(),
        stream("", "BT ET"),
        stream(&format!("/Type/XObject/Subtype/Form/BBox[0 0 1 1]/Resources<</Font<</F1<<{font}>>>>>>"), "BT ET"),
    ]);
    let issues: Vec<String> = check_pdfx4(&bytes).into_iter().filter(|i| i.contains("Type 3")).collect();
    assert_eq!(issues.len(), 1, "{issues:?}");
    let issue = &issues[0];
    assert!(issue.contains("Foo-Bold") && !issue.contains("ABCDEF"), "{issue}");
    assert!(issue.contains("page 3") && !issue.contains("page 1") && !issue.contains("page 2"), "{issue}");
    assert!(issue.contains("2 pages"), "{issue}");
}

const PLAIN_TYPE3: &str = "Type 3 fonts aren't allowed";

fn type3_font(name: &str, glyph: u32) -> String {
    format!(
        "/Type/Font/Subtype/Type3/Name/{name}/FontBBox[0 0 1 1]/FontMatrix[1 0 0 1 0 0]/CharProcs<</a {glyph} 0 R>>\
         /Encoding<</Type/Encoding/Differences[97/a]>>/FirstChar 97/LastChar 97/Widths[1]"
    )
}

fn type3_issues(bytes: &[u8]) -> Vec<String> {
    check_pdfx4(bytes).into_iter().filter(|i| i.contains("Type 3")).collect()
}

#[test]
fn type3_glyph_drawn_by_a_page_is_named_end_to_end() {
    let page = format!(
        "<</Type/Page/Parent 2 0 R/MediaBox[0 0 100 100]/Resources<</Font<</F0<<{}>>>>>>/Contents 4 0 R>>",
        type3_font("ABCDEF+Glyphs-Italic", 5)
    );
    let bytes = pdf_objects(&[
        "<</Type/Catalog/Pages 2 0 R>>".into(),
        "<</Type/Pages/Kids[3 0 R]/Count 1>>".into(),
        page,
        stream("", "BT /F0 10 Tf (a) Tj ET"),
        stream("", "1 0 d0 0 0 1 1 re f"),
    ]);
    let issues = type3_issues(&bytes);
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert!(issues[0].contains("Glyphs-Italic") && issues[0].contains("page 1") && !issues[0].contains("pages"), "{issues:?}");
}

#[test]
fn type3_form_shared_by_many_pages_is_listed_once_with_every_page() {
    let pages = 40;
    let kids: Vec<String> = (0..pages).map(|i| format!("{} 0 R", i + 3)).collect();
    let mut objects = vec!["<</Type/Catalog/Pages 2 0 R>>".to_string(), format!("<</Type/Pages/Kids[{}]/Count {pages}>>", kids.join(" "))];
    let contents = pages + 3;
    let page = format!("<</Type/Page/Parent 2 0 R/MediaBox[0 0 100 100]/Resources<</XObject<</X {} 0 R>>>>/Contents {contents} 0 R>>", contents + 1);
    objects.extend((0..pages).map(|_| page.clone()));
    objects.push(stream("", "/X Do"));
    objects.push(stream(
        &format!("/Type/XObject/Subtype/Form/BBox[0 0 1 1]/Resources<</Font<</F1<<{}>>>>>>", type3_font("Shared-Bold", contents + 2)),
        "BT ET",
    ));
    let issues = type3_issues(&pdf_objects(&objects));
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert!(issues[0].contains("Shared-Bold") && issues[0].contains("page 1") && issues[0].contains(&format!("{pages} pages")), "{issues:?}");
}

#[test]
fn type3_walk_ends_on_a_form_cycle() {
    // Form 5 draws form 6, which draws form 5 and holds the font.
    let bytes = pdf_objects(&[
        "<</Type/Catalog/Pages 2 0 R>>".into(),
        "<</Type/Pages/Kids[3 0 R]/Count 1>>".into(),
        "<</Type/Page/Parent 2 0 R/MediaBox[0 0 100 100]/Resources<</XObject<</A 5 0 R>>>>/Contents 4 0 R>>".into(),
        stream("", "/A Do"),
        stream("/Type/XObject/Subtype/Form/BBox[0 0 1 1]/Resources<</XObject<</B 6 0 R>>>>", "/B Do"),
        stream(
            &format!("/Type/XObject/Subtype/Form/BBox[0 0 1 1]/Resources<</XObject<</A 5 0 R>>/Font<</F1<<{}>>>>>>", type3_font("Cycle-Regular", 4)),
            "/A Do",
        ),
    ]);
    let issues = type3_issues(&bytes);
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert!(issues[0].contains("Cycle-Regular") && issues[0].contains("page 1"), "{issues:?}");
}

#[test]
fn type3_walk_over_its_limit_keeps_the_plain_message() {
    let fonts: String = (0..200_001).map(|i| format!("/F{i}<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>")).collect();
    let page =
        format!("<</Type/Page/Parent 2 0 R/MediaBox[0 0 100 100]/Resources<</Font<<{fonts}/T<<{}>>>>>>/Contents 4 0 R>>", type3_font("Late-Font", 5));
    let bytes = pdf_objects(&[
        "<</Type/Catalog/Pages 2 0 R>>".into(),
        "<</Type/Pages/Kids[3 0 R]/Count 1>>".into(),
        page,
        stream("", "BT ET"),
        stream("", ""),
    ]);
    assert_eq!(type3_issues(&bytes), vec![PLAIN_TYPE3.to_string()]);
    let file = craft_pdf::syntax::Pdf::new(bytes).unwrap();
    assert!(super::type3_fonts_within(&file, 10).is_none());
    assert!(super::type3_fonts_within(&file, 1_000_000).is_some_and(|f| f.len() == 1));
}

#[test]
fn type3_in_an_unreadable_file_keeps_the_plain_message() {
    let junk = b"%PDF-1.6\n% /Subtype/Type3 is only a comment here\n1 0 obj\n<</Type/Catalog/Pages 2 0 R\nstream\n/Subtype/Type3\n";
    assert_eq!(type3_issues(junk), vec![PLAIN_TYPE3.to_string()]);
}

#[test]
fn type3_shared_form_chain_is_walked_once_not_per_page() {
    // 50 pages draw the same chain of 12 forms; the Type 3 font is in the last. Without each form's
    // result kept, every page walks the whole chain and the work is several times the limit.
    let (pages, depth) = (50_u32, 12_u32);
    let kids: Vec<String> = (0..pages).map(|i| format!("{} 0 R", i + 3)).collect();
    let mut objects = vec!["<</Type/Catalog/Pages 2 0 R>>".to_string(), format!("<</Type/Pages/Kids[{}]/Count {pages}>>", kids.join(" "))];
    let contents = pages + 3;
    let first_form = contents + 1;
    let page = format!("<</Type/Page/Parent 2 0 R/MediaBox[0 0 100 100]/Resources<</XObject<</X {first_form} 0 R>>>>/Contents {contents} 0 R>>");
    objects.extend((0..pages).map(|_| page.clone()));
    objects.push(stream("", "/X Do"));
    for level in 0..depth {
        let resources = if level + 1 == depth {
            format!("/Font<</F1<<{}>>>>", type3_font("Chain-Bold", first_form + depth))
        } else {
            format!("/XObject<</X {} 0 R>>", first_form + level + 1)
        };
        objects.push(stream(&format!("/Type/XObject/Subtype/Form/BBox[0 0 1 1]/Resources<<{resources}>>"), "BT ET"));
    }
    objects.push(stream("", "1 0 d0 0 0 1 1 re f"));
    let bytes = pdf_objects(&objects);
    let file = craft_pdf::syntax::Pdf::new(bytes).unwrap();
    let found = super::type3_fonts_within(&file, 400).expect("a shared chain is walked once");
    assert_eq!(found.len(), 1);
    assert_eq!((found[0].0.as_str(), found[0].1.len()), ("Chain-Bold", pages as usize));
}

/// One page per entry of `pages` (each its own resource entries), then `objects`, numbered from `3 + pages.len()`.
fn type3_doc(pages: &[&str], objects: &[String]) -> Vec<u8> {
    let kids: Vec<String> = (0..pages.len()).map(|i| format!("{} 0 R", i + 3)).collect();
    let mut all = vec!["<</Type/Catalog/Pages 2 0 R>>".to_string(), format!("<</Type/Pages/Kids[{}]/Count {}>>", kids.join(" "), pages.len())];
    all.extend(pages.iter().map(|r| format!("<</Type/Page/Parent 2 0 R/MediaBox[0 0 100 100]/Resources<<{r}>>>>")));
    all.extend_from_slice(objects);
    pdf_objects(&all)
}

fn form(resources: &str) -> String {
    stream(&format!("/Type/XObject/Subtype/Form/BBox[0 0 1 1]/Resources<<{resources}>>"), "")
}

fn type3_dict(entries: &str) -> String {
    format!("<</Type/Font/Subtype/Type3/FontBBox[0 0 1 1]/FontMatrix[1 0 0 1 0 0]/CharProcs<<>>/FirstChar 0/LastChar 0/Widths[1]{entries}>>")
}

#[test]
fn type3_every_page_is_found_whichever_side_of_a_form_cycle_it_enters() {
    // Form 5 holds the font and lists form 6, which lists form 5. The reader refuses the reference
    // back, so form 6 read on the way from form 5 seems to hold nothing.
    let font = type3_dict("/Name/Cycle-Regular");
    let bytes = type3_doc(
        &["/XObject<</A 5 0 R>>", "/XObject<</B 6 0 R>>"],
        &[form(&format!("/XObject<</B 6 0 R>>/Font<</F{font}>>")), form("/XObject<</A 5 0 R>>")],
    );
    let issues = type3_issues(&bytes);
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert!(issues[0].contains("page 1") && issues[0].contains("2 pages"), "{issues:?}");
}

#[test]
fn type3_names_from_the_file_are_shown_cleaned_and_short() {
    let long = "x".repeat(100_000);
    let font = type3_dict(&format!("/Name/Bad#0AName#1B{long}"));
    let issues = type3_issues(&type3_doc(&[&format!("/Font<</F{font}>>")], &[]));
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert!(issues[0].contains("BadName") && !issues[0].chars().any(char::is_control), "{issues:?}");
    assert!(issues[0].len() < 300, "{}", issues[0].len());
}

#[test]
fn type3_fonts_without_a_usable_name_stay_apart() {
    // A bare subset tag is no name, and two fonts with none are still two fonts.
    let bytes = type3_doc(&["/Font<</F 4 0 R/G 5 0 R>>"], &[type3_dict("/Name/ABCDEF+"), type3_dict("")]);
    let issues = type3_issues(&bytes);
    assert_eq!(issues.len(), 2, "{issues:?}");
    assert_ne!(issues[0], issues[1]);
    assert!(issues.iter().all(|i| i.contains("unnamed") && !i.contains("''")), "{issues:?}");
}

#[test]
fn type3_font_descriptor_name_beats_the_resource_name() {
    let font = type3_dict("/Name/F7/FontDescriptor<</Type/FontDescriptor/FontName/ABCDEF+Real-Name>>");
    let issues = type3_issues(&type3_doc(&[&format!("/Font<</F{font}>>")], &[]));
    assert!(issues.len() == 1 && issues[0].contains("'Real-Name'"), "{issues:?}");
}

#[test]
fn type3_fonts_of_one_page_are_listed_in_name_order_and_the_rest_counted() {
    // Resource keys run against the names, and one more font than is listed.
    let fonts: String = (0..11).map(|i| format!("/F{i}{}", type3_dict(&format!("/Name/N{:02}", 10 - i)))).collect();
    let issues = type3_issues(&type3_doc(&[&format!("/Font<<{fonts}>>")], &[]));
    assert_eq!(issues.len(), 11, "{issues:?}");
    let listed: Vec<&str> = issues.iter().take(10).filter_map(|i| i.split('\'').nth(1)).collect();
    assert!(listed.len() == 10 && listed.is_sorted(), "{listed:?}");
    assert!(issues[10].starts_with("1 more Type 3 font isn't"), "{issues:?}");
}

#[test]
fn type3_indirect_font_is_named_the_same_whoever_lists_it() {
    // Form 5's resources, object 6, are also the descriptor of the font they list. Read on the way
    // through them, the reader refuses the reference back; page 2 lists the font itself.
    let bytes = type3_doc(
        &["/XObject<</X 5 0 R>>", "/Font<</F 7 0 R>>"],
        &[
            stream("/Type/XObject/Subtype/Form/BBox[0 0 1 1]/Resources 6 0 R", "BT ET"),
            "<</Font<</F 7 0 R>>/FontName/Real>>".into(),
            type3_dict("/FontDescriptor 6 0 R"),
        ],
    );
    let issues = type3_issues(&bytes);
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert!(issues[0].contains("'Real'") && issues[0].contains("2 pages"), "{issues:?}");
}

#[test]
fn type3_walk_counts_what_it_reads_again_and_again() {
    // 40 pages inherit one resource dictionary, so a page or a font can make the walk read the same
    // long thing over and over. Each case is built with it short and long, and walked within the
    // same limit: only the long one runs out.
    const PAGES: usize = 40;
    // The number of the first object a case adds, after the catalog, page tree, pages and content.
    let first = PAGES + 4;
    let pdf = |resources: &str, extra: &[String]| {
        let kids: Vec<String> = (0..PAGES).map(|i| format!("{} 0 R", i + 3)).collect();
        let mut objects = vec![
            "<</Type/Catalog/Pages 2 0 R>>".to_string(),
            format!("<</Type/Pages/Kids[{}]/Count {PAGES}/Resources<<{resources}>>>>", kids.join(" ")),
        ];
        objects.extend((0..PAGES).map(|_| format!("<</Type/Page/Parent 2 0 R/MediaBox[0 0 100 100]/Contents {} 0 R>>", PAGES + 3)));
        objects.push(stream("", "BT ET"));
        objects.extend_from_slice(extra);
        pdf_objects(&objects)
    };
    let name = |n: usize| format!("/{}", "#41".repeat(n));
    let padding = |n: usize| format!("/Pad[{}]", "1 ".repeat(n / 2));
    let font = |entries: &str| format!("/Font<</F<</Type/Font{entries}>>>>");
    // 40 XObjects, each a form with `entries`.
    let forms = |entries: &str, extra: String| {
        let listed: String = (0..PAGES).map(|i| format!("/X{i} {} 0 R", first + 1 + i)).collect();
        let mut objects = vec![extra];
        objects.extend((0..PAGES).map(|_| stream(&format!("/Type/XObject/BBox[0 0 1 1]{entries}"), "")));
        (format!("/XObject<<{listed}>>"), objects)
    };
    let cases: [(&str, &dyn Fn(usize) -> Vec<u8>); 10] = [
        ("direct font's name", &|n| pdf(&font(&format!("/Subtype/Type3/Name{}", name(n))), &[])),
        ("indirect name", &|n| pdf(&font(&format!("/Subtype/Type3/Name {first} 0 R")), &[name(n)])),
        ("indirect base font", &|n| pdf(&font(&format!("/Subtype/Type3/BaseFont {first} 0 R")), &[name(n)])),
        ("descriptor's font name", &|n| pdf(&font(&format!("/Subtype/Type3/FontDescriptor<</FontName {first} 0 R>>")), &[name(n)])),
        ("font subtype", &|n| pdf(&font(&format!("/Subtype {first} 0 R")), &[name(n)])),
        ("resource key", &|n| pdf(&format!("/Font<<{}<</Type/Font/Subtype/Type1>>>>", name(n)), &[])),
        ("font dictionary", &|n| pdf(&font(&format!("/Subtype/Type3{}", padding(n))), &[])),
        ("font descriptor", &|n| pdf(&font(&format!("/Subtype/Type3/FontDescriptor {first} 0 R")), &[format!("<<{}>>", padding(n))])),
        ("XObject subtype", &|n| {
            let (resources, objects) = forms(&format!("/Subtype {first} 0 R"), name(n));
            pdf(&resources, &objects)
        }),
        ("form resources", &|n| {
            let (resources, objects) = forms(&format!("/Subtype/Form/Resources {first} 0 R"), format!("<<{}>>", padding(n)));
            pdf(&resources, &objects)
        }),
    ];
    for (what, build) in cases {
        let walked = |n| {
            let file = craft_pdf::syntax::Pdf::new(build(n)).unwrap();
            assert_eq!(file.pages().len(), PAGES, "{what}");
            super::type3_fonts_within(&file, 5_000).is_some()
        };
        assert!(walked(2), "{what}: short");
        assert!(!walked(100_000), "{what}: long");
    }
}

#[test]
fn type3_walk_looks_up_a_referenced_object_once() {
    // Finding a referenced object can take long however little comes back: it may sit behind a long
    // comment, or not be of the kind asked for. So how many refer to it must not decide how often it
    // is looked up. Each case has `n` referrers, and `own` lookups for each of them.
    let listed = |n: usize, first: usize| (0..n).map(|i| format!("/R{i} {} 0 R", first + i)).collect::<String>();
    // A name where a dictionary is wanted, and an array where a name or dictionary is.
    let wrong = ["/Name".to_string(), "[1]".to_string()];
    let entries = |name: usize, array: usize| {
        [
            format!("/Subtype {array} 0 R"),
            format!("/Subtype/Type3/Name {array} 0 R"),
            format!("/Subtype/Type3/BaseFont {array} 0 R"),
            format!("/Subtype/Type3/FontDescriptor {name} 0 R"),
            format!("/Subtype/Type3/FontDescriptor {array} 0 R"),
            format!("/Subtype/Type3/FontDescriptor<</FontName {array} 0 R>>"),
        ]
    };
    // `n` pages inherit fonts written out in one resource dictionary.
    let direct = |n: usize| {
        let first = 3 + n;
        let fonts: String = entries(first + 1, first + 2).iter().enumerate().map(|(i, e)| format!("/F{i}<</Type/Font{e}>>")).collect();
        let page = format!("/Font {first} 0 R");
        type3_doc(&vec![page.as_str(); n], &[format!("<<{fonts}>>"), wrong[0].clone(), wrong[1].clone()])
    };
    // One page lists `n` font objects with those same entries.
    let indirect = |n: usize| {
        let entries = entries(4, 5);
        let mut objects = wrong.to_vec();
        objects.extend((0..n).map(|i| format!("<</Type/Font{}>>", entries[i % entries.len()])));
        type3_doc(&[&format!("/Font<<{}>>", listed(n, 6))], &objects)
    };
    // One page lists `n` XObjects with the same references: forms, and ones that aren't.
    let forms = |entries: &str, n: usize| {
        let mut objects = wrong.to_vec();
        objects.extend(["<</Font 7 0 R/XObject 7 0 R>>".to_string(), "<<>>".to_string()]);
        objects.extend((0..n).map(|_| stream(&format!("/Type/XObject/BBox[0 0 1 1]{entries}"), "")));
        type3_doc(&[&format!("/XObject<<{}>>", listed(n, 8))], &objects)
    };
    let cases: [(&str, usize, &dyn Fn(usize) -> Vec<u8>); 6] = [
        ("direct fonts", 0, &direct),
        ("indirect fonts", 1, &indirect),
        ("form subtype", 1, &|n| forms("/Subtype 5 0 R", n)),
        ("form resources", 1, &|n| forms("/Subtype/Form/Resources 6 0 R", n)),
        ("form resources of another kind", 1, &|n| forms("/Subtype/Form/Resources 5 0 R", n)),
        ("form fonts and XObjects", 1, &|n| forms("/Subtype/Form/Resources<</Font 5 0 R/XObject 5 0 R>>", n)),
    ];
    for (what, own, build) in cases {
        let reads = |n| {
            let file = craft_pdf::syntax::Pdf::new(build(n)).unwrap();
            let mut walk = super::Type3Walk::new(&file, 1_000_000);
            assert!(walk.pages().is_some(), "{what}");
            walk.reads
        };
        let (few, many) = (reads(6), reads(36));
        assert!(few > 0, "{what}");
        assert_eq!(many - few, own * 30, "{what}: {few} then {many}");
    }
}

/// The most a unit of work may leave behind in the walk.
const KEPT_PER_UNIT: usize = 640;

impl super::Type3Walk<'_> {
    /// The bytes held by everything the walk keeps: entries, the lists and the names in them, each
    /// shared one counted once. Every field is named here, so a new one has to be counted too.
    fn retained(&self) -> usize {
        let Self { file: _, work: _, limit: _, reads: _, names, descriptors, resources, font_lists, x_object_lists, fonts, forms, reached } = self;
        let mut strings: HashMap<*const u8, usize> = HashMap::new();
        let mut lists: HashMap<*const u8, usize> = HashMap::new();
        let mut keep = |name: &Rc<str>| {
            strings.insert(name.as_ptr(), name.len());
        };
        let scopes = resources.values().map(|(_, s)| s).chain(forms.values().flatten());
        for list in scopes.clone().map(|s| &s.fonts).chain(font_lists.values().map(|(_, l)| l)) {
            list.iter().for_each(&mut keep);
            lists.insert(list.as_ptr().cast(), size_of_val(&**list));
        }
        for list in scopes.map(|s| &s.x_objects).chain(x_object_lists.values().map(|(_, l)| l)) {
            lists.insert(list.as_ptr().cast(), size_of_val(&**list));
        }
        names.values().filter_map(|n| n.shown.as_ref()).for_each(&mut keep);
        descriptors.values().filter_map(|(_, d)| d.as_ref()).for_each(&mut keep);
        fonts.values().flatten().for_each(&mut keep);
        reached.values().flat_map(|set| set.iter()).for_each(&mut keep);
        let entries = size_of_val_each(names)
            + size_of_val_each(descriptors)
            + size_of_val_each(resources)
            + size_of_val_each(font_lists)
            + size_of_val_each(x_object_lists)
            + size_of_val_each(fonts)
            + size_of_val_each(forms)
            + reached.iter().map(|(roots, set)| size_of_val(&**roots) + set.len() * size_of::<Rc<str>>()).sum::<usize>();
        entries + strings.values().sum::<usize>() + lists.values().sum::<usize>()
    }
}

fn size_of_val_each<K, V>(map: &HashMap<K, V>) -> usize {
    map.len() * size_of::<(K, V)>()
}

#[test]
fn type3_walk_keeps_no_more_than_it_was_charged_for() {
    // `n` pages' worth of references to long things: what is kept must go with the work spent, not
    // with how long the things referred to are.
    const N: usize = 30;
    let build = |long: usize| {
        let first = 4;
        let name = format!("/{}", "n".repeat(600 * long));
        let dictionary = format!("<</FontName {first} 0 R/Pad[{}]>>", "1 ".repeat(100 * long));
        // Distinct objects that only refer on to the long ones, so each is looked up and kept.
        let (aliases, fonts, forms) = (first + 2, first + 2 + 2 * N, first + 2 + 3 * N);
        let mut objects = vec![name, dictionary];
        objects.extend((0..N).map(|_| format!("{first} 0 R")));
        objects.extend((0..N).map(|_| format!("{} 0 R", first + 1)));
        objects.extend((0..N).map(|i| format!("<</Type/Font/Subtype/Type3/Name {} 0 R>>", aliases + i)));
        objects.extend((0..N).map(|i| {
            let font = format!("<</Type/Font/Subtype/Type3/FontDescriptor {} 0 R>>", aliases + N + i);
            stream(&format!("/Type/XObject/Subtype/Form/BBox[0 0 1 1]/Resources<</Font<</F{font}>>>>"), "")
        }));
        let listed = |kind: &str, at: usize| (0..N).map(|i| format!("/{kind}{i} {} 0 R", at + i)).collect::<String>();
        type3_doc(&[&format!("/Font<<{}>>/XObject<<{}>>", listed("F", fonts), listed("X", forms))], &objects)
    };
    let kept = |long: usize| {
        let file = craft_pdf::syntax::Pdf::new(build(long)).unwrap();
        let mut walk = super::Type3Walk::new(&file, 1_000_000);
        let found = walk.pages().expect("within the limit");
        assert!(!found.is_empty());
        let kept = walk.retained();
        assert!(kept <= walk.work * KEPT_PER_UNIT, "{kept} bytes for {} units", walk.work);
        kept
    };
    assert_eq!(kept(1), kept(100));
}
