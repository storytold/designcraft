//! Installing dictionary files into the settings folder: an archive can't write outside the
//! dictionaries folder or past its caps, and an installed pair is used at once, without a
//! restart, until it is removed.
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use designcraft_engine::Session;
use serde_json::{Value, json};

/// The settings folder is one for the process: one test at a time sets it.
static SETTINGS: Mutex<()> = Mutex::new(());

/// A fresh settings folder (`settings`) beside a folder for the files to install (`files`), with
/// the settings folder in use.
fn folders(name: &str) -> (PathBuf, PathBuf) {
    let base = std::env::temp_dir().join(format!("dc-dictionary-install-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let (settings, files) = (base.join("settings"), base.join("files"));
    std::fs::create_dir_all(&settings).unwrap();
    std::fs::create_dir_all(&files).unwrap();
    designcraft_engine::cmd::spelling::use_settings_dictionaries(Some(settings.clone()));
    (settings, files)
}

fn archive(path: &Path, entries: &[(&str, &[u8])]) {
    let mut w = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    let stored = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, bytes) in entries {
        w.start_file(*name, stored).unwrap();
        w.write_all(bytes).unwrap();
    }
    w.finish().unwrap();
}

/// Every file under `dir`, at any depth, sorted.
fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            out.extend(files_under(&path));
        } else {
            out.push(path);
        }
    }
    out.sort();
    out
}

fn install(s: &mut Session, path: &Path) -> Result<Value, String> {
    s.execute("dictionary.install", &json!({"paths": [path.to_string_lossy()]})).map_err(|e| e.to_string())
}

#[test]
fn an_archive_stays_inside_the_dictionaries_folder_and_its_caps() {
    let _one = SETTINGS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let (settings, files) = folders("hostile");
    let dictionaries = settings.join("dictionaries");
    let mut s = Session::new();

    // Entry names with a path are taken by their file name, inside the folder; others are left out.
    let escaping = files.join("escaping.zip");
    archive(&escaping, &[("../x.aff", b"SET UTF-8\n".as_slice()), ("../x.dic", b"1\nzorbel\n".as_slice()), ("../../README.txt", b"read me".as_slice())]);
    install(&mut s, &escaping).unwrap();
    let written = files_under(&settings);
    assert!(written.iter().any(|f| f.file_name().is_some_and(|n| n == "x.dic")), "the pair is installed: {written:?}");
    assert!(written.iter().all(|f| f.parent() == Some(dictionaries.as_path())), "nothing outside the dictionaries folder: {written:?}");
    assert!(!files_under(settings.parent().unwrap()).iter().any(|f| f.file_name().is_some_and(|n| n == "README.txt")));
    let before = files_under(&settings);

    // An entry over the file cap, and an archive over the entry cap, are refused whole.
    let oversized = files.join("oversized.zip");
    let big = vec![0u8; (64 << 20) + 1];
    archive(&oversized, &[("y.aff", b"SET UTF-8\n".as_slice()), ("y.dic", big.as_slice())]);
    drop(big);
    assert!(install(&mut s, &oversized).is_err(), "an entry over 64 MiB is refused");
    let _ = std::fs::remove_file(&oversized);

    let crowded = files.join("crowded.zip");
    let names: Vec<String> = (0..70).map(|i| format!("w{i}.dic")).collect();
    let entries: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), b"1\nzorbel\n".as_slice())).collect();
    archive(&crowded, &entries);
    assert!(install(&mut s, &crowded).is_err(), "an archive of more than 64 entries is refused");

    assert_eq!(files_under(&settings), before, "a refused archive leaves the folder as it was");
    designcraft_engine::cmd::spelling::use_settings_dictionaries(None);
}

/// Whether `spelling.status` reports text in `tag` checked.
fn checked(s: &mut Session, tag: &str) -> bool {
    let status = s.execute("spelling.status", &json!({})).unwrap();
    let languages = status["languages"].as_array().unwrap();
    let language = languages.iter().find(|l| l["tag"] == tag).unwrap_or_else(|| panic!("{tag} text is listed: {status}"));
    language["checked"].as_bool().unwrap()
}

#[test]
fn an_installed_pair_checks_its_language_until_it_is_removed() {
    let _one = SETTINGS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let (_settings, files) = folders("pair");
    // A private-use language, which no system has a dictionary for.
    let tag = "qaa";
    std::fs::write(files.join("qaa.aff"), "SET UTF-8\n").unwrap();
    std::fs::write(files.join("qaa.dic"), "2\nzorbel\nquimp\n").unwrap();
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let frame = s.execute("frame.create", &json!({"rect": [36, 36, 400, 200], "content": "text", "text": "zorbel quimp"})).unwrap();
    s.execute("text.select", &json!({"story": frame["story"], "anchor": 0, "focus": 12})).unwrap();
    s.execute("type.char", &json!({"attrs": {"language": tag}})).unwrap();
    assert!(!checked(&mut s, tag), "no dictionary yet");

    let paths = [files.join("qaa.aff").to_string_lossy().into_owned(), files.join("qaa.dic").to_string_lossy().into_owned()];
    s.execute("dictionary.install", &json!({"paths": paths})).unwrap();
    assert!(checked(&mut s, tag), "the installed pair is used at once");

    s.execute("dictionary.uninstall", &json!({"file": "qaa.dic"})).unwrap();
    assert!(!checked(&mut s, tag), "removed, it is no longer used");
    designcraft_engine::cmd::spelling::use_settings_dictionaries(None);
}
