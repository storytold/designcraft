use super::booklet::{booklet_plan, print_booklet};
use super::formats::{epub_split_param, export_epub, export_html, export_pptx, export_text, has_story_target};
use super::images::{export_jpeg, export_png};
use super::pdf::export_pdf;
use super::settings::{Unknown, from_params};
use super::{CommandSpec, Result, Session, Value, bad, cmd, has_doc, json, str_param};
use designcraft_doc::{OutputKind, OutputParams};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(noundo "file.exportPdf", "Export PDF…", ["File"], None,
        "{path?, preflight?: off (default)|warn|block (check the document first with its preflight profile: warn adds a warning that counts the errors and warnings, block writes nothing when there are errors), pages?: \"1-3,5\" | [1,3] (1-based positions: \"1\" is the first page, which ui.render and app.export take as page 0; default all), pageNumbering?: absolute|section (how a string `pages` names pages: absolute, the default, by position; section, as the page box names them: page names such as ii, Prefix:N for page N of the section with that prefix, a prefix alone for its whole section, +n for the n-th page whatever its name; names match without case and Prefix:N- ends with that section), flatten?: high|medium|low|ppi|{gradientPpi: ppi} (Transparency Flattener: spreads with transparency are rasterised; with standard x1a, the resolution complex transparent regions are rasterized at: high 300, medium 150, low 72, default 300; the object's other settings are accepted but not applied, with a warning), spreads?: bool, fullScreen?: bool, bookmarksPanel?: bool, pageLayout?: single|continuous|twoUp|twoUpCover|twoUpContinuous, view?: fitPage|fitWidth|actual, advanceSeconds?: number (interactive PDF), layers?: visiblePrintable|visible|all (whose objects are drawn: the layers shown and set to print, the default; those shown; every layer, hidden ones too. A hidden object is never drawn), nonPrinting?: false (draw objects set as nonprinting too), guides?: false | true | {rulers?, baselineGrid?} (draw the ruler guides, margins and columns, and the baseline grid, over the pages as on screen; guides on a hidden layer stay hidden), bleed?: bool (the document bleed) | number | [top, bottom, inside, outside] (the export's own bleed in pt, 0–432), slug?: bool (the document's slug area prints and the media box takes it in) | number | [top, bottom, inside, outside] (a slug area of the export's own in pt, 0–432), marks?: bool (true: crop, bleed and pageInfo) | {crop?, bleed?, registration?, colorBars? (CMYK patches; left out of RGB output), pageInfo?, type?: \"default\"|\"japanese\" (double crop marks and center marks), weight?: pt up to 6, default 0.25, offset?: 0–720 pt from the page, default 6 (raised to clear the bleed)}, standard?: \"none\"|\"x4\"|\"x1a\"|\"a2b\" (x1a: PDF/X-1a:2003, the PDF/X-4 file flattened in its inks by craft-prepress: no transparency, only CMYK, gray and spot color), fonts?: subset|complete (embed the glyphs used, the default, or every glyph of the fonts that allow it), compressImages?: bool (legacy: colour and grey classes whose compression is auto are JPEG, at their quality when they name one, else 90; never a CMYK raster), compression?: {color?, gray?: {downsample?: none|bicubic|average|subsample, ppi?: 9–2400 (target), abovePpi?: 9–2400 (images above it are downsampled; default 1.5× ppi), compression?: auto|zip|jpeg (auto: a JPEG stays JPEG, other images lossless), quality?: maximum|high|medium|low|minimum (JPEG 95|80|60|40|20)}, mono?: {downsample?, ppi?, abovePpi?, compression?: zip (monochrome images are always written lossless, including a black-and-white JPEG the class downsamples)}, compressText?: bool (default true)} (Compression, craft-pdf's settings model; default no downsampling, auto; jpeg2000, none and the CCITT and run-length codecs are refused; the effective resolution is pixels over the widest width the image is drawn at; a JPEG is re-encoded only when downsampled or converted into the Output destination; a CMYK raster (a placed CMYK TIFF, Photoshop file or JPEG, or an image converted into the destination) is written as CMYK JPEG when it is opaque and the colour class's compression is jpeg, or auto with a JPEG source, else lossless, and a CMYK JPEG neither downsampled nor converted into another profile is passed through, or written lossless when it has no APP14 marker; transparent and monochrome images stay lossless), output?: {conversion?: none|destination|preserveNumbers (destination: RGB becomes the destination CMYK, and working-space CMYK is converted when the destination is another profile, and a CMYK JPEG with its own CMYK profile is converted from it unless it is the destination; preserveNumbers keeps CMYK numbers; rendering intent and black point compensation from color.settings), destination?: a CMYK profile name from color.settings (default, or \"Document CMYK\": the working CMYK; load a file with color.loadProfile first), or \"sRGB IEC61966-2.1\" (either conversion: colours, spot colours, CMYK images, gradients and blending in sRGB, with no CMYK and no CMYK profile in the file, except what placed PDF and SVG content brings, which keeps its own colours; left out with a warning in PDF/X)} (Output, craft-pdf's settings model; a converting export blends in the destination and, in PDF/X, names it as the output intent; PDF/A stays RGB; profiles, outputIntent, outputCondition, outputConditionId, registry and trapped are refused unless left at their defaults), tagged?: bool (structure tree: stories as paragraphs, figures with alt text), media?: bool (interactive: embed placed video and sound), title?, author?, created?: int (creation date in Unix seconds; default now, for reproducible files), preset?: name (a built-in PDF preset, see file.pdfPresets, matched without case: its settings, under the keys given here), useDocumentSettings?: bool (the PDF export settings stored with the document, see document.outputSettings, under the keys given here; none stored: none; not with preset)} → {path, bytes, pages, warnings} (no path: {base64, …}); skippedHidden: how many pages on hidden spreads were left out, when there are any",
        has_doc, export_pdf),
        cmd!(
            on_document_change(output_settings_unchanged) "document.outputSettings",
            "Document Output Settings",
            [],
            None,
            "{kind: pdfExport|print, settings?: object (the keys a document keeps of file.exportPdf (pdfExport) or file.print (print): spreads, bleed, slug, marks, standard, compressImages, compression, output, flatten, tagged; pdfExport also media, fullScreen, bookmarksPanel, pageLayout, view; print also copies, collate, duplex, scaling, colorMode, textAsBlack, colorManagement, grayscale, sequence, reverseOrder, sendData, outputResolution, fonts, asBitmap, bitmapResolution, pagesPerJob, layers, nonPrinting, printBlankPages, guides, inks, allSpotsToProcess, flip, negative, plateResolution, separationsOutput, simulateOverprint, paper, orientation, position, scale, tile, thumbnails; each value one the command accepts), keep?: [setting names] (with settings: those stay as they are stored, whether or not this build knows or accepts them, and those nothing is stored for stay without; a value settings has for one is only checked, together with the others), clear?: bool (remove them)} — output settings stored with the document, which file.exportPdf and file.print use with useDocumentSettings; without settings or clear, a query → {kind, settings: object|null}",
            has_doc,
            output_settings
        ),
        cmd!(noundo "document.keepPrintSettings", "Keep Print Settings", [], None,
        "{kind: print, settings?, keep?, clear?: as document.outputSettings takes them} — stores the print settings with the document as a print does: the document is modified, but there is no undo step, and undo and redo leave the settings as they are, up to an undoable change of them; refused inside script.run → {kind, settings: object|null}",
        has_doc, keep_print_settings),
        cmd!(query "file.pdfPresets", "PDF Presets", [], None,
        "{} → {presets: [{name, settings}]} — the built-in PDF presets in the order Export PDF lists them; file.exportPdf, file.print, book.exportPdf and file.package's pdf take a name as `preset`",
        crate::cmd::always, |_, _| Ok(super::presets::presets_value())),
        cmd!(noundo "file.exportEpub", "Export EPUB (Reflowable)…", ["File"], None,
        "{path?, title?, author?, language?: \"en\", identifier?: str (dc:identifier; a stable urn:uuid by default), coverImage?: path (a PNG or JPEG as the cover), tocTitle?: str (the table of contents' title; from the language by default), cover?: bool (the first page as the cover image), embedFonts?: bool (package the stylesheet's fonts whose licence allows it, whole files), split?: \"off\"|\"exportTags\"|{style: name} (Split Document for this export, not stored; the document's `document.epubSplit` by default), fixedLayout?: bool (pre-paginated: each page as an image with its text)} → {path, bytes, warnings} (no path: {base64, bytes, warnings}); pictures in formats readers don't show (TIFF, BMP, PSD, TGA…) go in as PNG, and a placed PDF or EPS as an image of its page or preview; warnings name pictures that could not be converted and are left out, images without alt text, exported as decorative, and fonts that could not be embedded; skippedHidden: how many pages on hidden spreads were left out, when there are any (a story that is also on a visible spread is written whole)",
        has_doc, export_epub),
        cmd!(
            "document.epubSplit",
            "EPUB Split Document",
            [],
            None,
            "{split?: \"off\"|\"exportTags\"|{style: name}} — EPUB Export Options › Split Document, stored with the document: one content file (off, the default), a file before each paragraph whose style has Export Tagging › Split Document on (exportTags), or before each paragraph of one style → {split}",
            has_doc,
            |s, p| {
                const ID: &str = "document.epubSplit";
                let cur = s.doc()?.doc.settings.epub_split.clone();
                let Some(v) = p.get("split") else { return Ok(json!({"split": cur})) };
                let split = epub_split_param(ID, &s.doc()?.doc, v)?;
                if split != cur {
                    let stored = split.clone();
                    s.edit(move |d, _| {
                        d.settings.epub_split = stored;
                        Ok(Value::Null)
                    })?;
                }
                Ok(json!({"split": split}))
            }
        ),
        cmd!(noundo "file.exportFixedEpub", "Export EPUB (Fixed Layout)…", ["File"], None,
        "{path?, title?, author?, language?} — pre-paginated EPUB → {path, bytes, pages, warnings} (no path: {base64, bytes, pages, warnings}); warnings name the button actions it doesn't carry; skippedHidden: how many pages on hidden spreads were left out, when there are any",
        has_doc, |s, p| {
            export_epub(s, &crate::cmd::with_param(p, "fixedLayout", serde_json::json!(true)))
        }),
        cmd!(noundo "file.printBooklet", "Print Booklet…", ["File"], None,
        "{path?, type?: saddleStitch|perfectBound|twoUpConsecutive|threeUpConsecutive|fourUpConsecutive (default saddleStitch), pages?: \"1-3,5\" (several impositions separated by `;`, such as \"1-2,27-28; 3-26\" for a cover and the inside, or a list of such ranges) | [1,3] (default all), pageNumbering?: absolute|section (as file.exportPdf), signatureSize?: 4–1024 (perfectBound: pages per signature, a multiple of 4; default 16), spaceBetween? (pt, a negative one is 0; no effect on saddleStitch), bleedBetween? (pt; perfectBound: how far objects reach past the page's edge into the gap, up to half of it), creep?: -1440–1440 (pt; saddleStitch and perfectBound: negative moves the pages of inner sheets toward the spine, positive those of outer sheets away from it), binding?: left|right (default the document's), printBlankPages?: bool (default true; false leaves out pages that print nothing), printBlankSpreads?: bool (default true; false leaves out sheets blank on both sides), autoMargins?: bool (default true: as wide as the marks, the bleed and creep need), margins?: {top, bottom, left, right} | [top, bottom, left, right] (pt, with `autoMargins: false`; default 0), paper?: preset name (layout.pageSize presets) or [w, h] (pt; default the printer spread with its margins), orientation?: portrait|landscape (default the spread's), scaleToFit?: bool (default true: spreads larger than the paper are scaled down; false cuts them off), marks?, bleed?, output?, layers?, nonPrinting?, guides? (as file.exportPdf), title? (of the PDF), created?: Unix seconds (the date in the page information), sequence?: all|odd|even (printer spreads, counted from 1), reverseOrder?: bool, print?: bool (send it to a printer instead of returning or writing it; not with `path`), printer?, copies?, collate?, duplex?: \"auto\"|\"default\"|\"off\"|\"longEdge\"|\"shortEdge\" (auto, the default: two-sided, flipping on the short edge of a landscape sheet and the long edge of a portrait one; one-sided with sequence odd or even, unless duplex is given, here or in the preset or stored settings), scaling?: shrinkToFit|exact (as file.print, given here only: one of the preset or stored settings is left out), colorMode?: unchanged|gray, grayscale? (the older form of colorMode gray), media?, driverOptions? (as file.print), dryRun?: bool (build and preview the print job, submit nothing), preset?: name, useDocumentSettings?: bool (as file.print; settings a booklet can't use are left out with a warning)} — printer spreads as PDF, pages imposed in booklet order and centred on their sheets; the pages of one imposition must have one size → {path, bytes, sheets, parts, signatures, warnings} (no path: {base64, …}); with `print`: {printer, copies, sheets, parts, signatures, bytes, command, warnings}; skippedHidden: how many pages on hidden spreads were left out, when there are any",
        has_doc, print_booklet),
        cmd!(query "file.bookletPlan", "Booklet Plan", [], None,
        "{type?: saddleStitch|perfectBound|twoUpConsecutive|threeUpConsecutive|fourUpConsecutive (default saddleStitch), pages?: \"1-3,5\" (several impositions separated by `;`, such as \"1-2,27-28; 3-26\" for a cover and the inside, or a list of such ranges) | [1,3] (default all), pageNumbering?: absolute|section (as file.exportPdf), signatureSize?: 4–1024 (perfectBound: pages per signature, a multiple of 4; default 16), spaceBetween? (pt, a negative one is 0; no effect on saddleStitch), bleedBetween? (pt; perfectBound: how far objects reach past the page's edge into the gap, up to half of it), creep?: -1440–1440 (pt; saddleStitch and perfectBound: negative moves the pages of inner sheets toward the spine, positive those of outer sheets away from it), binding?: left|right (default the document's), printBlankPages?: bool (default true; false leaves out pages that print nothing), printBlankSpreads?: bool (default true; false leaves out sheets blank on both sides), autoMargins?: bool (default true: as wide as the marks, the bleed and creep need), margins?: {top, bottom, left, right} | [top, bottom, left, right] (pt, with `autoMargins: false`; default 0), paper?: preset name (layout.pageSize presets) or [w, h] (pt; default the printer spread with its margins), orientation?: portrait|landscape (default the spread's), scaleToFit?: bool (default true: spreads larger than the paper are scaled down; false cuts them off), marks?, bleed?, output?, layers?, nonPrinting?, guides? (as file.exportPdf), title? (of the PDF), created?: Unix seconds (the date in the page information), sequence?: all|odd|even (printer spreads, counted from 1), reverseOrder?: bool, print?: bool (send it to a printer instead of returning or writing it; not with `path`), printer?, copies?, collate?, duplex?: \"auto\"|\"default\"|\"off\"|\"longEdge\"|\"shortEdge\" (auto, the default: two-sided, flipping on the short edge of a landscape sheet and the long edge of a portrait one; one-sided with sequence odd or even, unless duplex is given, here or in the preset or stored settings), scaling?: shrinkToFit|exact (as file.print, given here only: one of the preset or stored settings is left out), colorMode?: unchanged|gray, grayscale? (the older form of colorMode gray), media?, driverOptions? (as file.print), dryRun?: bool (build and preview the print job, submit nothing), preset?: name, useDocumentSettings?: bool (as file.print; settings a booklet can't use are left out with a warning)} — what file.printBooklet would write with the same parameters, without writing or printing → {parts: [{part (its number among those asked for, from 1), pages, type, signatures, sheets, spreads, pageSize, trim, margins: [top, bottom, left, right], sheetSize, scale}], spreads: [{index, part, signature, sheet (within its signature, 0 the outermost), face: front|back, cells: [page or null], blank, shift, rects: [[x, y, w, h]], visible (what is drawn of each page within its rect, cut where creep moves it past the fold or past margins that are too small; null for a blank cell), overflow}], conflicts: [{level: error|warning|info, code, message}]}; lengths in points on the sheet, except pageSize; consecutive types have no signatures, sheets or faces; an error is why file.printBooklet would refuse; skippedHidden: how many pages on hidden spreads were left out, when there are any",
        has_doc, booklet_plan),
        cmd!(noundo "file.exportHtml", "Export HTML…", ["File"], None,
        "{path?, title?, language?} — one self-contained page (styles inline, images embedded), stories and graphics in reading order; pictures in formats browsers don't show (TIFF, BMP, PSD, TGA…) go in as PNG, and a placed PDF or EPS as an image of its page or preview; warnings name pictures that could not be converted and are left out → {path, bytes, warnings} (no path: {text, bytes, warnings}); skippedHidden: how many pages on hidden spreads were left out, when there are any (a story that is also on a visible spread is written whole)",
        has_doc, export_html),
        cmd!(noundo "file.exportPptx", "Export PowerPoint…", ["File"], None,
        "{path?, pages?: \"1-3,5\" | [1,3] (1-based positions; default all), pageNumbering?: absolute|section (how a string `pages` names pages: absolute, the default, by position; section, as the page box names them: page names such as ii, Prefix:N for page N of the section with that prefix, a prefix alone for its whole section, +n for the n-th page whatever its name; names match without case and Prefix:N- ends with that section), lineBreaks?: keep|reflow (keep: DesignCraft's lines, spacing and leading; reflow: one box per frame, PowerPoint sets the lines), rasterize?: bool (default true: objects PowerPoint can't show — placed PDF/EPS, type on a path, some effects — go in as 300 ppi images), embedFonts?: bool (default false, as PowerPoint's own save does; true embeds the TrueType fonts whose licences allow it), title?, author?} — every page as a slide of editable shapes, pictures, text boxes and tables → {path, bytes, slides, warnings} (no path: {base64, …}); skippedHidden: how many pages on hidden spreads were left out, when there are any",
        has_doc, export_pptx),
        cmd!(noundo "file.exportPng", "Export PNG…", ["File"], None,
            "{path?: \"page.png\" (several images become page-1.png, page-2.png, …; a spread, page-2-3.png), pages?: \"1-3,5\" | [1,3] (1-based positions; default all), pageNumbering?: absolute|section (how a string `pages` names pages: absolute, the default, by position; section, as the page box names them: page names such as ii, Prefix:N for page N of the section with that prefix, a prefix alone for its whole section, +n for the n-th page whatever its name; names match without case and Prefix:N- ends with that section; file.exportPng and file.exportJpeg alike), spreads?: bool (one image per spread the pages are on, rather than one per page), ppi?: number (72..=1200; default 300), colorSpace?: rgb|gray (default rgb), transparent?: bool (no canvas or paper fill, so the PNG's alpha is the artwork's), bleed?: bool (include the document bleed)} → {files: [{path, page, pages, bytes, width, height}], pages, warnings} (no path: {images: [{page, pages, base64, …}], pages, warnings}); the file records the ppi as its print resolution; skippedHidden: how many pages on hidden spreads were left out, when there are any",
            has_doc, export_png),
        cmd!(noundo "file.exportJpeg", "Export JPEG…", ["File"], None,
            "{path?: \"page.jpg\" (several images become page-1.jpg, page-2.jpg, …; a spread, page-2-3.jpg), pages?: \"1-3,5\" | [1,3] (1-based positions; default all), pageNumbering?: absolute|section (how a string `pages` names pages: absolute, the default, by position; section, as the page box names them: page names such as ii, Prefix:N for page N of the section with that prefix, a prefix alone for its whole section, +n for the n-th page whatever its name; names match without case and Prefix:N- ends with that section; file.exportPng and file.exportJpeg alike), spreads?: bool (one image per spread the pages are on, rather than one per page), ppi?: number (72..=1200; default 300), quality?: int (1..=100; default 85), colorSpace?: rgb|cmyk|gray (default rgb; cmyk converts to the working CMYK space of the colour settings and embeds its profile when it has one; converted from the RGB rendering, so a 100% K black comes out as a rich black), bleed?: bool (include the document bleed)} → {files: [{path, page, pages, bytes, width, height}], pages, warnings} (no path: {images: [{page, pages, base64, …}], pages, warnings}); the file records the ppi as its print resolution; skippedHidden: how many pages on hidden spreads were left out, when there are any",
            has_doc, export_jpeg),
        cmd!(noundo "file.exportText", "Export Text…", ["File"], None,
        "{path?, format?: \"txt\"|\"rtf\"|\"tagged\" (Tagged Text; default from the path, else txt), story?, frame?} — the story being edited or of the selected frame → {path, bytes} (no path: {text, bytes})",
        has_story_target, export_text),
    ]
}

/// `document.keepPrintSettings`.
fn keep_print_settings(s: &mut Session, p: &Value) -> Result<Value> {
    // A script's steps end up as one undo step on the document it started in, so a change with no step of its own has
    // nowhere to go there.
    if s.script_depth > 0 {
        return Err(bad("document.keepPrintSettings", "not in a script: use document.outputSettings"));
    }
    let OutputSettingsPlan { kind, current, new } = output_settings_plan(s, p)?;
    if kind != OutputKind::Print {
        return Err(bad("document.keepPrintSettings", "`kind`: print"));
    }
    let Some(new) = new.filter(|new| *new != current) else { return Ok(output_settings_result(kind, current)) };
    s.set_print_settings_outside_history(new.clone());
    Ok(output_settings_result(kind, new))
}

#[cfg(test)]
mod keep_tests;

/// What `document.outputSettings` asks for.
struct OutputSettingsPlan {
    kind: OutputKind,
    /// The settings stored now.
    current: Option<OutputParams>,
    /// The settings to store: `None` for a query, `Some(None)` to remove them. Settings with no members remove them, as
    /// nothing is left to store.
    new: Option<Option<OutputParams>>,
}

fn output_settings_plan(s: &Session, p: &Value) -> Result<OutputSettingsPlan> {
    const ID: &str = "document.outputSettings";
    let kind = str_param(p, "kind").and_then(OutputKind::parse).ok_or_else(|| bad(ID, "`kind`: pdfExport or print"))?;
    let settings = p.get("settings").filter(|v| !v.is_null());
    let clear = match p.get("clear") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(bad(ID, "`clear` must be a boolean")),
    };
    let keep: Vec<String> = match p.get("keep") {
        None | Some(Value::Null) => Vec::new(),
        Some(v) => serde_json::from_value(v.clone()).map_err(|_| bad(ID, "`keep` is a list of setting names"))?,
    };
    if settings.is_none() && !keep.is_empty() {
        return Err(bad(ID, "`keep` goes with `settings`"));
    }
    let current = s.doc()?.doc.settings.output.get(kind).cloned();
    let new = match (settings, clear) {
        (Some(_), true) => return Err(bad(ID, "choose `settings` or `clear`")),
        (Some(v), false) => {
            let mut new = from_params(s, kind, ID, v, Unknown::Refuse)?;
            // The settings were checked as a whole. Only what is stored already is kept without a check, so nothing
            // unknown gets in this way.
            for key in keep {
                match current.as_ref().and_then(|stored| stored.0.get(&key)) {
                    Some(value) => new.0.insert(key, value.clone()),
                    None => new.0.remove(&key),
                };
            }
            Some(Some(new).filter(|o| !o.is_empty()))
        }
        (None, true) => Some(None),
        (None, false) => None,
    };
    Ok(OutputSettingsPlan { kind, current, new })
}

fn output_settings_result(kind: OutputKind, settings: Option<OutputParams>) -> Value {
    json!({"kind": kind.id(), "settings": settings.map(|o| Value::Object(o.0))})
}

/// A query, or settings equal to those stored: answered before the edit lifecycle, so it neither ends a data
/// merge preview nor records an undo step.
fn output_settings_unchanged(s: &Session, p: &Value) -> Option<Value> {
    let OutputSettingsPlan { kind, current, new } = output_settings_plan(s, p).ok()?;
    match new {
        Some(new) if new != current => None,
        _ => Some(output_settings_result(kind, current)),
    }
}

/// `document.outputSettings`: the stored settings of `kind`, set, cleared or queried; a change is
/// one undo step.
fn output_settings(s: &mut Session, p: &Value) -> Result<Value> {
    let OutputSettingsPlan { kind, current, new } = output_settings_plan(s, p)?;
    let Some(new) = new else { return Ok(output_settings_result(kind, current)) };
    if new != current {
        let stored = new.clone();
        if kind == OutputKind::Print {
            s.step_label = Some("Print Settings");
        }
        // An undoable change of the print settings: a later print leaves the states before it alone.
        let change = (kind == OutputKind::Print).then(crate::next_revision);
        s.edit(move |d, _| {
            d.settings.output.print_change = change.unwrap_or(d.settings.output.print_change);
            d.settings.output.set(kind, stored);
            Ok(Value::Null)
        })?;
    }
    Ok(output_settings_result(kind, new))
}
