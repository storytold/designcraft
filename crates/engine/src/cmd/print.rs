//! File › Print: the pages go to a printer through the system print spooler (craft-print), as PDF.

use super::{CommandSpec, cmd, has_doc};

pub(crate) mod bitmap;
pub(crate) mod color;
pub(crate) mod graphics;
#[cfg(not(target_arch = "wasm32"))]
mod grayscale;
pub(crate) mod groups;
mod job;
mod order;
mod printers;
mod run;
#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
mod send_data_tests;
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

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(query "file.printers", "Printers", [], None, "{} → {printers: [names], default}", super::always, |_, _| Ok(printers::printers())),
        #[cfg(unix)]
        cmd!(query "file.printerMedia", "Printer Paper Sizes", [], None, "{printer} → {sizes: [{key, label}], default}", super::always, printers::printer_media),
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
            "{printer?, copies?: 1, collate?: true, duplex?: \"default\"|\"off\"|\"longEdge\"|\"shortEdge\", scaling?: \"shrinkToFit\"|\"exact\", colorMode?: \"unchanged\"|\"gray\"|\"rgb\"|\"cmyk\" (gray: pages converted to Rec.709 gray, monochrome requested; rgb: every colour written as sRGB; cmyk: every colour written as CMYK in the printer profile; placed PDFs and SVGs keep their own colours in both, with a warning, unless asBitmap or standard x1a converts the whole page; rgb and cmyk not with output.conversion or output.destination; a blank output.destination is the same as none given and keeps the stored or the preset's), grayscale?: false (the older form of colorMode gray), textAsBlack?: false (text prints in black, except text in [None], [Paper] or white and text in placed PDFs and SVGs), colorManagement?: {handling?: \"app\" (default)|\"printer\" (the printer converts the colours, so no profile or preserve choice), profile?: a name from file.printProfiles for colorMode rgb or cmyk (default sRGB, or the document's CMYK), preserveRgb?: false (colorMode rgb: RGB colours keep their numbers), preserveCmyk?: false (colorMode cmyk: CMYK colours keep their numbers)}, media?: a paper key from file.printerMedia for the selected CUPS queue, sequence?: \"all\"|\"odd\"|\"even\" (by a page's place among the document's pages that print, so without those on hidden spreads, whatever `pages` asks for; cannot be combined with `spreads`), reverseOrder?: false, sendData?: \"all\"|\"optimized\"|\"proxy\"|\"none\" (placed images as `compression` leaves them; reduced to half `outputResolution`, at most 300 ppi, and 1-bit images to all of it, at most 1200; at 72 ppi; crossed frames instead of every graphic. Placed PDFs and SVGs stay vectors, except with none. An object with soft effects prints as a picture: at 300 ppi, or at the resolution for images when it shows placed images and no text, PDF or SVG), outputResolution?: 72–4800 dpi (default 600; used with sendData optimized), fonts?: \"subset\"|\"complete\" (the glyphs used, or every glyph of the fonts that allow it; the others are named in fonts.subsetFallbacks), asBitmap?: false (send each page as one RGB picture, or a grey one with colorMode gray; refused with cmyk), bitmapResolution?: 72–1200 dpi (default 300; lowered for a page over 120 megapixels or 16384 pixels a side), pagesPerJob?: 1–999 (jobs of at most that many pages, titled with them; a spread stays in one job, and with duplex longEdge or shortEdge so do the two sides of a sheet, so 1 prints two pages in each job, or two spreads when spreads print; when the printer's default or its driver settings make a job two-sided, an odd limit can part the two sides of a sheet; refused with several collated copies), driverOptions?: {ppdKey: value} (CUPS PPD options; refused on non-CUPS backends), pages?: \"1-3,5\", pageNumbering?: absolute|section (as file.exportPdf; the Print dialog sends section unless absolute page numbers are on), layouts?: [layout names] (their pages; instead of `pages`), separateJobs?: bool (a print job per layout, titled after it), dryRun?: bool (export and preview submission without printing or grayscale conversion; asBitmap pages are drawn), preset?: name (a built-in PDF preset, as file.exportPdf), useDocumentSettings?: bool (the print settings stored with the document, see document.outputSettings, under the keys given here; not with preset), …the PDF settings of file.exportPdf (the PDF it writes is what prints)} → {printer, copies, pages, command, bytes, warnings, settingWarnings: those of warnings that only say what the settings do or ask of the user (the others are about what came of the job; file.printSummary doesn't have those about objects with soft effects, rasterised regions and hidden layers of placed PDFs), graphics: {sendData, replaced}, fonts: {mode, subsetFallbacks: [names]}, bitmap: null|{dpi, pages: [{page, dpi}]}, jobs: [titles], submissions: [{title, receipt}], colour: {mode, handling, writtenAs: document|srgb|cmyk|grayPictures|rgbPictures (what the sent file's colours are written as, except in placed PDFs and SVGs, as colorMode says), destination: the profile they are in or null, conversion: none|destination|preserveNumbers (how they got there, whatever asked for it: a colour mode, output, the PDF standard or asBitmap; none when destination is null), textAsBlack}}; skippedHidden: how many pages on hidden spreads were left out, when there are any",
            has_doc,
            run::print
        ),
        cmd!(
            query "file.printSummary",
            "Print Summary",
            [],
            None,
            "{…the parameters of file.print} → {groups: [{id, label, lines: [{key, label, value, name?: true for a value that is a name, such as a printer's}]}], warnings: [text]}: the settings file.print would run with, in English and in the document's ruler unit, grouped as the Print dialog's sections (id: printer, general, setup, marksAndBleed, output, graphics, colorManagement, advanced). Reads the parameters as file.print does and refuses what it refuses, except a paper the queue doesn't offer; exports and sends nothing",
            has_doc,
            summary::print_summary
        ),
    ]
}
