use super::{Document, Metadata, krilla};

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn now_unix() -> Option<i64> {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now().duration_since(UNIX_EPOCH).ok().map(|d| d.as_secs() as i64)
}

#[cfg(target_arch = "wasm32")]
pub(super) fn now_unix() -> Option<i64> {
    None
}

/// The date an exported file records, when the caller gives none: `SOURCE_DATE_EPOCH` if it holds
/// a non-negative whole number of seconds, else the clock. Pinning it makes an export repeat its
/// bytes, which is otherwise impossible -- the only thing that differs between two exports of one
/// document is the timestamp, and the instance id krilla derives from the bytes follows it.
///
/// <https://reproducible-builds.org/specs/source-date-epoch/>
pub(super) fn export_time() -> Option<i64> {
    pinned_or(|name| std::env::var(name).ok(), now_unix)
}

/// [`export_time`] with the environment and the clock given, so a test can show which wins.
fn pinned_or(get: impl Fn(&str) -> Option<String>, clock: impl Fn() -> Option<i64>) -> Option<i64> {
    let pinned = get("SOURCE_DATE_EPOCH").and_then(|v| v.trim().parse::<i64>().ok()).filter(|secs| PDF_DATES.contains(secs));
    pinned.or_else(clock)
}

/// The dates a PDF can hold, as Unix seconds: `date_time` clamps the year to 0..=9999, so a value
/// outside this would be recorded as some other date rather than the one asked for. A value that
/// cannot be honoured is left to the clock, as a malformed one is.
const PDF_DATES: std::ops::RangeInclusive<i64> = 0..=253_402_300_799;

/// The document information from File Info (title, author, description, keywords). `title` and
/// `author` from the export options replace File Info's.
pub(super) fn file_info_metadata(doc: &Document, title: Option<&str>, author: Option<&str>) -> Metadata {
    let info = &doc.file_info;
    let description = info.description.trim();
    Metadata {
        creator: "DesignCraft".into(),
        producer: "DesignCraft".into(),
        title: Some(title.unwrap_or_else(|| doc.metadata_title()).to_string()),
        authors: author.or_else(|| doc.metadata_author()).map(str::to_string).into_iter().collect(),
        description: (!description.is_empty()).then(|| description.to_string()),
        keywords: info.keywords.clone(),
        created: None,
        modified: None,
    }
}

/// `info` as the document's metadata, with its main language. The writer takes the language only
/// when it is made, before any text is drawn, and the language drawn most is known after.
pub(super) fn with_language(info: &Metadata, language: &str) -> krilla::metadata::Metadata {
    let mut metadata = krilla::metadata::Metadata::new()
        .creator(info.creator.clone())
        .producer(info.producer.clone())
        .authors(info.authors.clone())
        .keywords(info.keywords.clone())
        .language(language.to_string());
    if let Some(title) = &info.title {
        metadata = metadata.title(title.clone());
    }
    if let Some(description) = &info.description {
        metadata = metadata.description(description.clone());
    }
    if let Some(created) = info.created {
        metadata = metadata.creation_date(created);
    }
    if let Some(modified) = info.modified {
        metadata = metadata.modification_date(modified);
    }
    metadata
}

pub(super) fn date_time(t: i64) -> krilla::metadata::DateTime {
    let c = civil(t);
    krilla::metadata::DateTime::new(c.0.clamp(0, 9999) as u16)
        .month(c.1)
        .day(c.2)
        .hour(c.3)
        .minute(c.4)
        .second(c.5)
        .utc_offset_hour(0)
        .utc_offset_minute(0)
}

/// Unix seconds (UTC) → (year, month, day, hour, minute, second), proleptic Gregorian. A time
/// outside chrono's year range still converts (the calendar repeats every 400 years, so the
/// instant is moved into range by whole cycles and only the year is carried, matching the old
/// `civil`), rather than resetting to the epoch. `date_time` applies the PDF `0..=9999` year clamp.
pub(crate) fn civil(t: i64) -> (i64, u8, u8, u8, u8, u8) {
    use chrono::{Datelike, Timelike};
    let (y, t) = designcraft_doc::time::utc_parts(t, 0);
    (y, t.month() as u8, t.day() as u8, t.hour() as u8, t.minute() as u8, t.second() as u8)
}

#[cfg(test)]
mod export_time_tests {
    use super::pinned_or;

    /// What an export records when the caller gives no date: `SOURCE_DATE_EPOCH` when it holds a
    /// non-negative whole number of seconds, the clock whenever it does not. The environment and
    /// the clock are given here rather than set, so no test changes this process's environment --
    /// that is `unsafe` under edition 2024 and would reach every test beside it.
    #[test]
    fn a_pinned_epoch_is_preferred_and_the_clock_answers_otherwise() {
        let env = |v: Option<&'static str>| move |_: &str| v.map(str::to_owned);
        let clock = || Some(1_000_000);
        assert_eq!(pinned_or(env(Some("1791208980")), clock), Some(1_791_208_980), "the variable wins");
        assert_eq!(pinned_or(env(Some("0")), clock), Some(0), "the epoch itself counts");
        assert_eq!(pinned_or(env(Some("  1791208980  ")), clock), Some(1_791_208_980), "spaces around it are allowed");
        // A date a PDF cannot hold is left to the clock too: `date_time` would clamp the year and
        // record some other date. 253402300799 is 9999-12-31T23:59:59Z, the last one it can.
        assert_eq!(pinned_or(env(Some("253402300799")), clock), Some(253_402_300_799), "the last date a PDF can hold");
        for ignored in [
            None,
            Some(""),
            Some("   "),
            Some("-1"),
            Some("later"),
            Some("1791208980.5"),
            Some("99999999999999999999"),
            Some("253402300800"),
            Some("9223372036854775807"),
        ] {
            assert_eq!(pinned_or(env(ignored), clock), Some(1_000_000), "{ignored:?} leaves it to the clock");
        }
        // A platform with no clock and no variable records no date at all.
        assert_eq!(pinned_or(env(None), || None), None);
        assert_eq!(pinned_or(env(Some("1791208980")), || None), Some(1_791_208_980), "the variable needs no clock");
        // Only that variable is read.
        assert_eq!(pinned_or(|name: &str| (name == "TZ").then(|| "1791208980".to_owned()), clock), Some(1_000_000));
    }
}

#[cfg(test)]
mod language_tests {
    use super::super::{Writer, krilla, write};
    use super::{Metadata, date_time, with_language};
    use krilla::configure::{Archival, PdfVersion};
    use krilla::geom::Size;
    use krilla::page::PageSettings;

    /// A one-page PDF with `metadata`, its language given to the writer, or set afterwards the way
    /// the export does.
    fn written(settings: krilla::SerializeSettings, metadata: &Metadata, afterwards: bool) -> Vec<u8> {
        let language = "de-DE";
        let mut writer = if afterwards {
            Writer::new(settings, metadata.clone())
        } else {
            Writer::new_with_language(settings, metadata.clone(), Some(language.into()))
        };
        let pdf = writer.document_mut();
        let mut page = pdf.start_page_with(PageSettings::new(Size::from_wh(100.0, 100.0).unwrap()));
        page.surface().finish();
        page.finish();
        if afterwards {
            pdf.set_metadata(with_language(metadata, language));
        }
        writer.finish().unwrap()
    }

    /// The language is set after the pages are drawn by rebuilding the metadata `craft_pdf`'s
    /// writer makes itself, which it keeps private: a craft-libs update that adds or changes a field
    /// there has to show up here, not as a document that silently lost it.
    #[test]
    fn metadata_with_a_language_set_afterwards_is_what_the_writer_makes() {
        let cms = designcraft_color::cms::active();
        let (print, _icc, _) = crate::pdfx::print_settings_and_profile_with(&cms, true).unwrap();
        let settings = |version, archival, base: krilla::SerializeSettings| krilla::SerializeSettings {
            configuration: write::configuration(version, archival).unwrap(),
            compress_content_streams: false,
            ..base
        };
        let standards = [
            ("plain", settings(PdfVersion::Pdf17, None, krilla::SerializeSettings::default())),
            ("PDF/A-2b", settings(PdfVersion::Pdf17, Some(Archival::A2_B), krilla::SerializeSettings::default())),
            ("PDF/X-4", settings(PdfVersion::Pdf16, None, krilla::SerializeSettings { pdfx_version: Some("PDF/X-4".into()), ..print })),
        ];
        let full = Metadata {
            creator: "DesignCraft".into(),
            producer: "DesignCraft".into(),
            title: Some("A title".into()),
            authors: vec!["An Author".into(), "Another".into()],
            description: Some("About it".into()),
            keywords: vec!["one".into(), "two".into()],
            created: Some(date_time(1_700_000_000)),
            modified: Some(date_time(1_700_086_400)),
        };
        let undated = Metadata { creator: "DesignCraft".into(), producer: "DesignCraft".into(), ..Default::default() };
        let bare = Metadata { created: Some(date_time(1_700_000_000)), ..undated.clone() };
        let titled = Metadata { title: Some("Only a title".into()), ..bare.clone() };
        for (name, settings) in standards {
            // PDF/A wants a date.
            let kinds = [("full", &full), ("bare", &bare), ("titled", &titled), ("undated", &undated)];
            for (kind, metadata) in kinds.into_iter().filter(|(_, m)| m.created.is_some() || name == "plain") {
                let (a, b) = (written(settings.clone(), metadata, false), written(settings.clone(), metadata, true));
                assert!(String::from_utf8_lossy(&a).contains("/Lang(de-DE)"), "{name} {kind}: the writer's own");
                assert!(a == b, "{name} {kind}: the metadata set afterwards differs from the writer's");
            }
        }
    }
}
