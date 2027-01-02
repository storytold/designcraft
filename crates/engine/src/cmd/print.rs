//! File › Print: the pages go to a printer through the system print spooler (craft-print), as PDF.

use super::{CommandSpec, cmd, has_doc};

pub(crate) mod bitmap;
pub(crate) mod color;
pub(crate) mod graphics;
#[cfg(not(target_arch = "wasm32"))]
mod grayscale;
pub(crate) mod groups;
mod job;
pub(crate) mod layout;
#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
mod layout_tests;
mod order;
pub(crate) mod paper;
mod printers;
mod run;
pub(crate) mod scope;
pub(crate) mod selection;
#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
mod selection_tests;
#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
mod send_data_tests;
pub(crate) mod separation;
mod summary;
#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
mod tests;

#[cfg(not(target_arch = "wasm32"))]
pub(crate) use grayscale::convert as gray_pages;
pub(super) use job::bool_opt;
pub(crate) use job::build_job;
#[cfg(not(target_arch = "wasm32"))]
pub use job::job_options;
pub(crate) use order::PageOrder;

/// The CUPS-only command is documented on every host, but registered only on Unix.
pub(super) fn printer_media_spec() -> CommandSpec {
    #[cfg(unix)]
    let run: super::Run = printers::printer_media;
    #[cfg(not(unix))]
    let run: super::Run = |_, _| Err(super::bad("file.printerMedia", "CUPS printer media is unavailable on this platform"));
    cmd!(query "file.printerMedia", "Printer Paper Sizes", [], None, "{printer} → {sizes: [{key, label, width, height (pt)}], default}", super::always, run)
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(query "file.printers", "Printers", [], None, "{} → {printers: [names], default}", super::always, |_, _| Ok(printers::printers())),
        #[cfg(unix)]
        printer_media_spec(),
        cmd!(
            query "file.paperSizes",
            "Paper Sizes",
            [],
            None,
            "{} → {sizes: [{id, name, width, height (pt)}]}: the named papers file.print takes as paper.size, each upright. file.printerMedia lists the papers of one printer",
            super::always,
            |_, _| Ok(paper::paper_sizes())
        ),
        cmd!(
            query "file.printProfiles",
            "Printer Profiles",
            [],
            None,
            "{} → {rgb: [names], cmyk: [names]} (the profiles file.print takes as colorManagement.profile with colorMode rgb and cmyk)",
            super::always,
            |_, _| Ok(color::profiles())
        ),
        cmd!(
            query "file.printInks",
            "Print Inks",
            [],
            None,
            "{allSpotsToProcess?: bool (default the document's)} → {inks: [{name, kind: process|spot|other, print, frequency: lpi|null (the printer screens the plate), angle, defaultAngle, plate: ink|null (null: prints as process)}], allSpotsToProcess}: the inks file.print makes separations of, in the order their plates print, with the document's settings. An ink whose `plate` is another ink or null has no plate of its own",
            has_doc,
            separation::print_inks
        ),
        cmd!(
            query "file.printerOptions",
            "Printer Options",
            [],
            None,
            "{printer: name} → {printer, options: [{key, label, group, default, choices: [{value, label}]}]} (CUPS PPD job options; empty on other platforms)",
            super::always,
            printers::printer_options
        ),
        cmd!(
            noundo "file.print",
            "Print…",
            ["File"],
            Some("Cmd+P"),
            "{preflight?: off (default)|warn|block (check the document first with its preflight profile: warn adds a warning that counts the errors and warnings, block writes nothing when there are errors), printer?, copies?: 1, collate?: true, duplex?: \"default\"|\"off\"|\"longEdge\"|\"shortEdge\", scaling?: \"shrinkToFit\"|\"exact\", colorMode?: \"unchanged\"|\"gray\"|\"rgb\"|\"cmyk\"|\"separations\" (gray: pages converted to Rec.709 gray, monochrome requested; rgb: every colour written as sRGB; cmyk: every colour written as CMYK in the printer profile; placed PDFs and SVGs keep their own colours in both, with a warning, unless asBitmap or standard x1a converts the whole page; separations: a grey page for each ink that prints, or a proof of them; rgb and cmyk not with output.conversion or output.destination; a blank output.destination is the same as none given and keeps the stored or the preset's), grayscale?: false (the older form of colorMode gray), textAsBlack?: false (text prints in black, except text in [None], [Paper] or white and text in placed PDFs and SVGs; in the K ink for separations and with simulateOverprint, which therefore shows it as the press prints K alone), colorManagement?: {handling?: \"app\" (default)|\"printer\" (the printer converts the colours, so no profile or preserve choice), profile?: a name from file.printProfiles for colorMode rgb or cmyk (default sRGB, or the document's CMYK), preserveRgb?: false (colorMode rgb: RGB colours keep their numbers), preserveCmyk?: false (colorMode cmyk: CMYK colours keep their numbers)}, media?: a paper key from file.printerMedia for the selected CUPS queue, paper?: {size: \"default\" (the printer's)|an id from file.paperSizes|\"custom\", and for custom width?, height?: 7.2–14400 pt or \"auto\" (default; what holds the largest page, and the edges the printer reports it can't print on when it has paper that large), offset?: 0 pt (a strip left blank at the left; the page stands right of it), gap?: 0 pt (paper fed after each page), transverse?: false (the sheet turned a quarter clockwise)} (the sheets sent have this size; a CUPS queue is asked for it, and refused when it doesn't have it; not with a `media` of another size; when the printer doesn't report the edges it can't print on, it shrinks pages scaled to fit, and other pages keep their size with a warning), orientation?: \"auto\"|\"portrait\"|\"landscape\"|\"reversePortrait\"|\"reverseLandscape\" (how the sheet stands; the page is never turned a quarter; auto: as the job's first page), position?: \"center\"|\"topLeft\"|\"centerHorizontally\"|\"centerVertically\" (no effect with shrinkToFit, tile and thumbnails), scale?: {width?: 100, height?: 100} (1–1000 percent; instead of scaling shrinkToFit), tile?: {mode: \"off\"|\"auto\"|\"autoJustified\"|\"manual\", overlap?: 0 pt} (pages larger than the paper over several sheets, at most 1024 each; needs scaling exact or scale, and a known paper; a warning with a two-sided duplex; manual: the one sheet that starts at tileZeroPoint), tileZeroPoint?: [x, y] (pt from the page's corner; default the rulers' zero point), thumbnails?: {perSheet: 2|4|6|9|12|16|20|25} (small pages in rows, without marks, bleed and slug; not with scale, tile or plates), paperSize?|imageable?: as file.printLayout (the printer's default paper and the edges it can't print on, instead of asking it), sequence?: \"all\"|\"odd\"|\"even\" (by a page's place among the document's pages, without those on hidden spreads, whatever `pages` asks for; parent pages count among themselves; cannot be combined with `spreads`), reverseOrder?: false, sendData?: \"all\"|\"optimized\"|\"proxy\"|\"none\" (placed images as `compression` leaves them; reduced to half `outputResolution`, at most 300 ppi, and 1-bit images to all of it, at most 1200; at 72 ppi; crossed frames instead of every graphic. Placed PDFs and SVGs stay vectors, except with none. An object with soft effects prints as a picture: at 300 ppi, or at the resolution for images when it shows placed images and no text, PDF or SVG), outputResolution?: 72–4800 dpi (default 600; used with sendData optimized), fonts?: \"subset\"|\"complete\" (the glyphs used, or every glyph of the fonts that allow it; the others are named in fonts.subsetFallbacks), asBitmap?: false (send each page as one RGB picture, or a grey one with colorMode gray; refused with cmyk), bitmapResolution?: 72–1200 dpi (default 300; lowered for a page over 120 megapixels or 16384 pixels a side), inks?: [{ink: name, print?: bool, frequency?: 10–400 lpi, angle?: degrees}] (separations: what this job sets for an ink instead of the document's settings; a frequency prints the plate as halftone dots at plateResolution, which must be at least twice the frequency, and without one the printer screens it; file.printInks lists the inks), allSpotsToProcess?: bool (default the Ink Manager's), plateResolution?: 150–2400 dpi (default 600; separations and simulateOverprint; lowered for a page over 256 megapixels or 8192 pixels across), separationsOutput?: \"plates\"|\"proof\" (proof: one RGB picture of each page as the printing plates print it), flip?: \"none\"|\"horizontal\"|\"vertical\"|\"both\" (gray and separations, not a proof), negative?: false (as flip), simulateOverprint?: false (gray, rgb and cmyk: each page a picture in which overprinting inks mix; not with asBitmap), pagesPerJob?: 1–999 (jobs of at most that many document pages, titled with them; a spread stays in one job, and with duplex longEdge or shortEdge so do the two sides of a sheet, so 1 prints two pages in each job, or two spreads when spreads print; when the printer's default or its driver settings make a job two-sided, an odd limit can part the two sides of a sheet; refused with several collated copies), driverOptions?: {ppdKey: value} (CUPS PPD options; refused on non-CUPS backends), pages?: \"1-3,5\", pageNumbering?: absolute|section (as file.exportPdf; the Print dialog sends section unless absolute page numbers are on), layouts?: [layout names] (their pages; instead of `pages`), separateJobs?: bool (a print job per layout, titled after it), separateSizes?: false (a print job per page size, titled with it; with separateJobs per layout, then per size), parentPages?: false|true|[names as the Pages panel shows them, such as \"A-Parent\"] (the document's parent pages, or those named, instead of its pages; not with `pages` or `layouts`), printBlankPages?: true (false leaves out pages that print nothing, with spreads those whose whole spread prints nothing; ignored with separations), layers?, nonPrinting?, guides? (as file.exportPdf; guides are ignored with separations), dryRun?: bool (export and preview submission without printing or grayscale conversion; pages made from plates and asBitmap pages are drawn), preset?: name (a built-in PDF preset, as file.exportPdf), useDocumentSettings?: bool (the print settings stored with the document, see document.outputSettings, under the keys given here; not with preset), …the PDF settings of file.exportPdf (the PDF it writes is what prints)} → {printer, copies, pages, sheets (of paper; `pages` when the printer fits the pages itself), paper: null|{name, width, height, orientation} (the first sheet), skippedBlank: [1-based pages left out by printBlankPages: false; with parentPages counted among them], sizes (how many page sizes print), command, bytes, warnings, settingWarnings: those of warnings that only say what the settings do or ask of the user (the others are about what came of the job; file.printSummary doesn't have those about objects with soft effects, rasterised regions and hidden layers of placed PDFs), graphics: {sendData, replaced}, fonts: {mode, subsetFallbacks: [names]}, bitmap: null|{dpi, pages: [{page, dpi}]}, separations: null|{dpi, pages: [{page, dpi, plates: [{ink, screened, frequency?, angle?}], skippedBlank, blank: [inks without ink on the page]}], flip, negative, output}, proof: bool, jobs: [titles], submissions: [{title, receipt}], colour: {mode, handling, writtenAs: document|srgb|cmyk|grayPictures|rgbPictures|cmykPictures|plates (what the sent file's colours are written as, except in placed PDFs and SVGs, as colorMode says), destination: the profile they are in or null, conversion: none|destination|preserveNumbers (how they got there, whatever asked for it: a colour mode, output, the PDF standard, asBitmap, simulateOverprint or a proof; none when destination is null), textAsBlack}}; skippedHidden: how many pages on hidden spreads were left out, when there are any. All pages of a print made as pictures (separations, simulateOverprint, asBitmap, gray) hold at most 1 GiB of compressed data together, over every job; a print that would pass it is refused with the page it reached, and nothing is sent",
            has_doc,
            run::print
        ),
        cmd!(
            query "file.printSummary",
            "Print Summary",
            [],
            None,
            "{…the parameters of file.print} → {groups: [{id, label, lines: [{key, label, value, name?: true for a value that is a name, such as a printer's}]}], warnings: [text]}: the settings file.print would run with, in English and in the document's ruler unit, grouped as the Print dialog's sections (id: printer, general, setup, marksAndBleed, output, graphics, colorManagement, advanced). Reads the parameters as file.print does and refuses what it refuses, except a paper the queue doesn't offer. Asks no printer: paperSize and imageable say what the caller knows of the paper, and without imageable the number of sheets a job is tiled over is left out, with a warning; exports and sends nothing",
            has_doc,
            summary::print_summary
        ),
        cmd!(
            query "file.pageSizes",
            "Page Sizes",
            [],
            None,
            "{pages?: \"1-3,5\" | [1,3] (default all), pageNumbering?: absolute|section (as file.exportPdf), spreads?: false (count each page by its spread: the size its pages share, or the spread's outline when they differ)} → {sizes: [{width, height (pt), pages: [1-based positions, ascending; with spreads the first page of each spread]}]}, in the order each size first comes. The sizes of the document's pages; file.printerMedia has a printer's papers",
            has_doc,
            selection::sizes
        ),
        cmd!(
            query "file.printLayout",
            "Print Layout",
            [],
            None,
            "{…the parameters of file.print, previewSheet?: 1 (the sheet to lay out, 1-based; past either end the nearest one), paperSize?: [width, height] (pt; the paper, without asking the printer; default the paper `media` of the printer, else its default paper), imageable?: [left, top, right, bottom] (pt; the edges the printer can't print on, for a custom size those of the sheet as it is sent; default what the printer reports)} → {outputMode: composite|gray|rgb|cmyk|separations, flip: {horizontal, vertical} (the pages are turned over, and their rects with them), paper: {width, height, source: printer|paper|document (paper: what `paper` names; document: no paper is known, so it is the sheet's own size), label} (as the sheet stands), imageable: null|{left, top, right, bottom}, sheets: [{number, pages: [names], positions: [1-based; of parent pages, among those printed], pageBoxes: [rect of each page], trim, bleed, marks: null|rect, markShapes: null|{lines: [[x0, y0, x1, y1]], circles: [[x, y, radius]], bars: [{rect, cmyk: [0-1]}], info: null|rect (of the page information), weight (of the lines)}, slug: null|rect, content (the PDF's page box), scale and scaleHeight (along the page's width and height), position, orientation: portrait|landscape, turned: 0|90|180|270 (degrees clockwise the page is turned on the sheet), tile: null|{column, row, columns, rows} (from 1; which part of the page this sheet shows), tiles: null|[rect of what each sheet of the page shows, around this one], thumbnails: null|[rect of each small page], overflow: [rects of what falls outside the paper or the printable area]}] (only the sheet asked for), sheetCount (of paper: a tile is one, and with separations each prints once per plate), pageCount, fitPercent: null|[least, most] (of pages shrunk to fit), skippedHidden, skippedBlank, sizes, warnings: [text], custom: null|{maxWidth, maxHeight, offset, gap, transverse}}: where file.print's sheets land on the paper, each rect [x, y, width, height] in points from the paper's top left corner. Refuses the parameters file.print refuses, but finds nothing that only the export would; exports and sends nothing. Naming a printer without paperSize asks it for its papers, which may take a while",
            has_doc,
            layout::print_layout
        ),
    ]
}
