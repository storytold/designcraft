//! Installed dictionaries (Preferences › Dictionary › Installed Dictionaries): Hunspell `.aff` and
//! `.dic` pairs and `hyph_<locale>.dic` hyphenation files are copied flat into
//! `<settings>/dictionaries/`, the folder craft-proof reads them from, one by one or out of an
//! `.oxt` or `.zip` archive. Installing or removing one reloads the dictionaries, so spelling
//! marks and line breaks change in open documents without a restart. These are application
//! actions, not undoable. The web has no settings folder: there every command refuses.

use serde_json::Value;

use super::{CommandSpec, always, cmd};
#[cfg(target_arch = "wasm32")]
use crate::EngineError;
use crate::{Result, Session};

/// The refusal without a settings folder, the same as the user dictionaries'.
const NO_SETTINGS: &str = "User dictionaries need a settings folder; words can still be added to the document.";

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(noundo "dictionary.install", "Install Dictionary…", [], None,
            "{paths: [path], replace?: false} → {installed: [{file, kind: \"spelling\"|\"hyphenation\", languages: [tag]}], warnings: [text]}: copies dictionary files into the settings folder's `dictionaries` folder and reloads the dictionaries, so spelling marks and line breaks change in open documents at once. Accepts an .aff and .dic pair with the same name (both are needed), hyph_<locale>.dic hyphenation files, and .oxt or .zip archives, whose .aff, .dic and hyph_*.dic entries are taken by file name (at most 64 entries and 256 MiB; 64 MiB a file). A file of the same name already installed is refused unless `replace`. `languages`: the languages that read the file now",
            always, install),
        cmd!(noundo "dictionary.uninstall", "Remove Installed Dictionary", [], None,
            "{file} → {removed: [file]}: deletes an installed dictionary file (its name, or its path in the dictionaries folder) and its .aff or .dic partner from the settings folder's `dictionaries` folder, then reloads the dictionaries. A dictionary from a Language pack, the system or the app is refused",
            always, uninstall),
        cmd!(query "dictionary.installed", "Installed Dictionaries", [], None,
            "{} → {languages: [{language, spelling: {file?, source: \"folder\"|\"pack\"|\"system\"|\"builtin\"|null, error?}, hyphenation: {file?, source: \"folder\"|\"pack\"|\"bundled\"|null, error?}}]}: where each language's spelling and hyphenation come from now; `source` null: none installed. `error`: why an installed file can't be read",
            always, installed),
    ]
}

/// The settings folder whose `dictionaries` folder takes installed files: the one
/// [`super::spelling::use_settings_dictionaries`] gives craft-proof.
#[cfg(not(target_arch = "wasm32"))]
static SETTINGS: std::sync::RwLock<Option<std::path::PathBuf>> = std::sync::RwLock::new(None);

/// Install into and remove from `<settings>/dictionaries/`; `None`: there is no settings folder.
pub fn use_settings_folder(settings: Option<std::path::PathBuf>) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        *SETTINGS.write().unwrap_or_else(std::sync::PoisonError::into_inner) = settings;
    }
    #[cfg(target_arch = "wasm32")]
    let _ = settings;
}

#[cfg(not(target_arch = "wasm32"))]
fn install(_: &mut Session, p: &Value) -> Result<Value> {
    imp::install(p)
}

#[cfg(not(target_arch = "wasm32"))]
fn uninstall(_: &mut Session, p: &Value) -> Result<Value> {
    imp::uninstall(p)
}

#[cfg(not(target_arch = "wasm32"))]
fn installed(_: &mut Session, _: &Value) -> Result<Value> {
    imp::installed()
}

#[cfg(target_arch = "wasm32")]
fn install(_: &mut Session, _: &Value) -> Result<Value> {
    Err(EngineError::Other(NO_SETTINGS.to_owned()))
}

#[cfg(target_arch = "wasm32")]
fn uninstall(_: &mut Session, _: &Value) -> Result<Value> {
    Err(EngineError::Other(NO_SETTINGS.to_owned()))
}

#[cfg(target_arch = "wasm32")]
fn installed(_: &mut Session, _: &Value) -> Result<Value> {
    Err(EngineError::Other(NO_SETTINGS.to_owned()))
}

#[cfg(not(target_arch = "wasm32"))]
mod imp {
    use std::io::Read;
    use std::path::{Path, PathBuf};

    use craft_proof::{DictionaryKind, DictionarySource, ProofLang};
    use serde_json::{Value, json};

    use super::NO_SETTINGS;
    use crate::cmd::{bad, bool_or, str_param};
    use crate::{EngineError, Result};

    /// Largest dictionary file: craft-proof reads none larger.
    const MAX_FILE: u64 = 64 << 20;
    /// Largest archive, and most bytes taken out of one.
    const MAX_ARCHIVE: u64 = 256 << 20;
    /// Most entries in an archive.
    const MAX_ENTRIES: usize = 64;

    fn refuse(text: impl Into<String>) -> EngineError {
        EngineError::Other(text.into())
    }

    /// `<settings>/dictionaries`, or the refusal without a settings folder.
    fn folder() -> Result<PathBuf> {
        super::SETTINGS
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .map(|settings| settings.join("dictionaries"))
            .ok_or_else(|| refuse(NO_SETTINGS))
    }

    /// Read the dictionaries again from `folder`, so spelling is checked again (craft-proof's
    /// dictionary generation changes) and every story composes again with the installed
    /// hyphenation.
    fn reload(folder: &Path) {
        craft_proof::set_dictionaries_folder(Some(folder.to_path_buf()));
        designcraft_compose::hyphen::installed_hyphenation_changed();
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Kind {
        /// One file of a Hunspell `.aff`/`.dic` pair.
        Spelling,
        /// A `hyph_<locale>.dic` file.
        Hyphenation,
    }

    impl Kind {
        fn of(name: &str) -> Option<Kind> {
            let lower = name.to_ascii_lowercase();
            if lower.starts_with("hyph_") && lower.ends_with(".dic") {
                Some(Kind::Hyphenation)
            } else if lower.ends_with(".dic") || lower.ends_with(".aff") {
                Some(Kind::Spelling)
            } else {
                None
            }
        }

        fn name(self) -> &'static str {
            match self {
                Kind::Spelling => "spelling",
                Kind::Hyphenation => "hyphenation",
            }
        }

        fn dictionary_kind(self) -> DictionaryKind {
            match self {
                Kind::Spelling => DictionaryKind::Spelling,
                Kind::Hyphenation => DictionaryKind::Hyphenation,
            }
        }
    }

    /// A file to install: its name in the folder and its bytes.
    struct Staged {
        name: String,
        bytes: Vec<u8>,
        kind: Kind,
    }

    /// The last component of `name`, whichever separator it uses; None when that is no plain
    /// file name (empty, `.`/`..`, hidden, or holding control characters).
    fn base_name(name: &str) -> Option<&str> {
        let base = name.rsplit(['/', '\\']).next()?;
        let plain = !base.is_empty() && !base.starts_with('.') && !base.chars().any(char::is_control) && !base.contains(':');
        plain.then_some(base)
    }

    /// The name without its extension.
    fn stem(name: &str) -> &str {
        name.rsplit_once('.').map_or(name, |(s, _)| s)
    }

    /// The `.aff` or `.dic` partner of the spelling file `name` (same stem, the other extension,
    /// lower case as Hunspell names are).
    fn partner(name: &str) -> String {
        let ext = if name.to_ascii_lowercase().ends_with(".dic") { "aff" } else { "dic" };
        format!("{}.{ext}", stem(name))
    }

    fn too_large(name: &str) -> EngineError {
        refuse(format!("{name} is larger than 64 MiB, the limit for a dictionary file"))
    }

    /// The bytes of `path`, at most `cap` of them (the read itself is bounded: a size the file
    /// system reports can be wrong, or the file can grow).
    fn read_capped(path: &Path, cap: u64, name: &str) -> Result<Vec<u8>> {
        let file = std::fs::File::open(path).map_err(|e| refuse(format!("{}: {e}", path.display())))?;
        let mut bytes = Vec::new();
        file.take(cap + 1).read_to_end(&mut bytes).map_err(|e| refuse(format!("{}: {e}", path.display())))?;
        if bytes.len() as u64 > cap {
            return Err(if cap == MAX_FILE { too_large(name) } else { refuse(format!("{name} is larger than 256 MiB, the limit for an archive")) });
        }
        Ok(bytes)
    }

    /// The dictionary entries of the archive at `path`, by file name: `.aff`, `.dic` and
    /// `hyph_*.dic` entries only, never a path, each `.aff`/`.dic` only with its partner (else a
    /// warning). An archive over the caps is refused whole.
    fn archive_entries(path: &Path, name: &str, warnings: &mut Vec<String>) -> Result<Vec<Staged>> {
        let bytes = read_capped(path, MAX_ARCHIVE, name)?;
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| refuse(format!("{name} can't be read as an archive: {e}")))?;
        if zip.len() > MAX_ENTRIES {
            return Err(refuse(format!("{name} holds more than {MAX_ENTRIES} entries, the limit for an archive")));
        }
        let mut out: Vec<Staged> = Vec::new();
        let mut total: u64 = 0;
        for i in 0..zip.len() {
            let mut entry = zip.by_index(i).map_err(|e| refuse(format!("{name}: {e}")))?;
            if !entry.is_file() {
                continue;
            }
            let Ok(entry_name) = entry.name().map(|n| n.into_owned()) else { continue };
            let Some(base) = base_name(&entry_name).map(str::to_owned) else { continue };
            let Some(kind) = Kind::of(&base) else { continue };
            if out.iter().any(|s| s.name.eq_ignore_ascii_case(&base)) {
                continue;
            }
            let mut data = Vec::new();
            (&mut entry).take(MAX_FILE + 1).read_to_end(&mut data).map_err(|e| refuse(format!("{name}: {base}: {e}")))?;
            if data.len() as u64 > MAX_FILE {
                return Err(too_large(&base));
            }
            total += data.len() as u64;
            if total > MAX_ARCHIVE {
                return Err(refuse(format!("{name} unpacks to more than 256 MiB, the limit for an archive")));
            }
            out.push(Staged { name: base, bytes: data, kind });
        }
        let names: Vec<String> = out.iter().map(|s| s.name.to_ascii_lowercase()).collect();
        out.retain(|s| {
            let paired = s.kind == Kind::Hyphenation || names.contains(&partner(&s.name).to_ascii_lowercase());
            if !paired {
                warnings.push(format!("{} in {name} was left out: a spelling dictionary needs its .aff and .dic files", s.name));
            }
            paired
        });
        Ok(out)
    }

    /// The files `paths` give, checked against the read roots and the caps; loose `.aff`/`.dic`
    /// files must come in pairs.
    fn stage(paths: &[&str], warnings: &mut Vec<String>) -> Result<Vec<Staged>> {
        // A name given twice is taken once, the first time.
        fn add(s: Staged, staged: &mut Vec<Staged>) {
            if !staged.iter().any(|t| t.name.eq_ignore_ascii_case(&s.name)) {
                staged.push(s);
            }
        }
        let mut staged: Vec<Staged> = Vec::new();
        for &given in paths {
            let path = Path::new(given);
            crate::file_access::check_read(path).map_err(EngineError::Other)?;
            let name = path.file_name().and_then(|n| n.to_str()).and_then(base_name).ok_or_else(|| refuse(format!("{given} isn't a file")))?;
            let lower = name.to_ascii_lowercase();
            if lower.ends_with(".oxt") || lower.ends_with(".zip") {
                for s in archive_entries(path, name, warnings)? {
                    add(s, &mut staged);
                }
                continue;
            }
            let Some(kind) = Kind::of(name) else {
                return Err(refuse(format!(
                    "{name} isn't a dictionary file: install an .aff and .dic pair, a hyph_<locale>.dic file, or an .oxt or .zip archive"
                )));
            };
            let bytes = read_capped(path, MAX_FILE, name)?;
            add(Staged { name: name.to_owned(), bytes, kind }, &mut staged);
        }
        let loose: Vec<String> = staged.iter().map(|s| s.name.to_ascii_lowercase()).collect();
        if let Some(lone) = staged.iter().find(|s| s.kind == Kind::Spelling && !loose.contains(&partner(&s.name).to_ascii_lowercase())) {
            return Err(refuse(format!("Install {} together with {}: a spelling dictionary needs both files", lone.name, partner(&lone.name))));
        }
        Ok(staged)
    }

    /// The tag a dictionary's file name gives: `de_CH.dic` and `hyph_de_CH.dic` give `de-ch`.
    fn file_tag(name: &str, kind: Kind) -> String {
        let stem = stem(name);
        let stem = if kind == Kind::Hyphenation { stem.get(5..).unwrap_or("") } else { stem };
        stem.replace('_', "-").to_ascii_lowercase()
    }

    /// The languages that can read the installed file `name` now: the language its name gives,
    /// when that language lists the file among its dictionaries.
    fn languages_using(name: &str, kind: Kind) -> Vec<String> {
        let tag = file_tag(name, kind);
        let lang = ProofLang::from_tag(Some(tag.as_str()));
        if lang == ProofLang::Other {
            return Vec::new();
        }
        let listed = craft_proof::dictionary_candidates(lang).into_iter().any(|c| {
            c.kind == kind.dictionary_kind()
                && c.source == DictionarySource::Folder
                && c.file.as_deref().and_then(Path::file_name).is_some_and(|f| f.to_string_lossy().eq_ignore_ascii_case(name))
        });
        if listed { vec![tag] } else { Vec::new() }
    }

    pub(super) fn install(p: &Value) -> Result<Value> {
        let folder = folder()?;
        let paths: Vec<&str> = p.get("paths").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
        if paths.is_empty() {
            return Err(bad("dictionary.install", "missing paths"));
        }
        let replace = bool_or(p, "replace", false);
        let mut warnings: Vec<String> = Vec::new();
        let staged = stage(&paths, &mut warnings)?;
        if staged.is_empty() {
            return Err(refuse("No dictionary file was found to install"));
        }
        if !replace && let Some(s) = staged.iter().find(|s| folder.join(&s.name).exists()) {
            return Err(refuse(format!("{} is already installed", s.name)));
        }
        std::fs::create_dir_all(&folder).map_err(|e| refuse(format!("{}: {e}", folder.display())))?;
        for s in &staged {
            let dest = folder.join(&s.name);
            crate::atomic::write_atomic(&dest, &s.bytes).map_err(|e| refuse(format!("{}: {e}", dest.display())))?;
        }
        reload(&folder);
        let hyphenation = craft_proof::hyphen::installed_hyphenation();
        let mut installed: Vec<Value> = Vec::new();
        let mut unused: Vec<String> = Vec::new();
        for s in &staged {
            let tag = file_tag(&s.name, s.kind);
            let english = s.kind == Kind::Hyphenation && designcraft_doc::language_subtag(&tag) == "en";
            let languages = if english { Vec::new() } else { languages_using(&s.name, s.kind) };
            if english {
                let text = "English keeps its bundled hyphenation dictionary.".to_owned();
                if !warnings.contains(&text) {
                    warnings.push(text);
                }
            } else if languages.is_empty() {
                // One warning for a pair.
                let stem = stem(&s.name).to_owned();
                if !unused.contains(&stem) {
                    warnings.push(format!("No language uses {stem}; name it after its locale, for example de_CH."));
                    unused.push(stem);
                }
            }
            if s.kind == Kind::Hyphenation
                && let Some(error) =
                    hyphenation.iter().find(|h| h.file.file_name().is_some_and(|f| f.to_string_lossy() == s.name)).and_then(|h| h.error.clone())
            {
                warnings.push(format!("{} can't be read: {error}", s.name));
            }
            installed.push(json!({"file": s.name, "kind": s.kind.name(), "languages": languages}));
        }
        Ok(json!({"installed": installed, "warnings": warnings}))
    }

    /// Where a dictionary outside the folder comes from, for the refusal to remove it.
    fn source_of(path: &Path) -> &'static str {
        match craft_proof::packs::packs_dir() {
            Some(packs) if path.starts_with(&packs) => "a Language pack",
            _ => "the system",
        }
    }

    pub(super) fn uninstall(p: &Value) -> Result<Value> {
        let folder = folder()?;
        let given = str_param(p, "file").map(str::trim).filter(|f| !f.is_empty()).ok_or_else(|| bad("dictionary.uninstall", "missing file"))?;
        if given == craft_proof::BUILT_IN {
            return Err(refuse("This dictionary comes from the app; remove it there."));
        }
        let path = Path::new(given);
        let name =
            path.file_name().and_then(|n| n.to_str()).and_then(base_name).ok_or_else(|| refuse(format!("{given} isn't an installed dictionary")))?;
        // A bare name is a file in the folder; a path must lead into the folder.
        if path.parent().is_some_and(|dir| !dir.as_os_str().is_empty()) {
            let same = |a: &Path, b: &Path| a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(x), Ok(y)) if x == y);
            if !path.parent().is_some_and(|dir| same(dir, &folder)) {
                return Err(refuse(format!("This dictionary comes from {}; remove it there.", source_of(path))));
            }
        }
        let Some(kind) = Kind::of(name) else {
            return Err(refuse(format!("{name} isn't an installed dictionary")));
        };
        let file = folder.join(name);
        if !file.is_file() {
            return Err(refuse(format!("{name} isn't installed")));
        }
        let mut names = vec![name.to_owned()];
        if kind == Kind::Spelling {
            // The partner as the folder spells it.
            let want = partner(name).to_ascii_lowercase();
            if let Ok(entries) = std::fs::read_dir(&folder) {
                names.extend(entries.filter_map(|e| e.ok()?.file_name().into_string().ok()).filter(|n| n.to_ascii_lowercase() == want));
            }
        }
        let mut removed: Vec<String> = Vec::new();
        for n in names {
            let target = folder.join(&n);
            std::fs::remove_file(&target).map_err(|e| refuse(format!("{}: {e}", target.display())))?;
            removed.push(n);
        }
        reload(&folder);
        Ok(json!({"removed": removed}))
    }

    /// The languages `dictionary.installed` reports: every language craft-proof checks with a
    /// Hunspell dictionary, then those the installed files name.
    fn reported_languages(folder: Option<&Path>) -> Vec<ProofLang> {
        let mut langs: Vec<ProofLang> = craft_proof::installed_dictionaries().into_iter().map(|(l, _)| l).collect();
        let mut push = |l: ProofLang| {
            if l != ProofLang::Other && !langs.contains(&l) {
                langs.push(l);
            }
        };
        for h in craft_proof::hyphen::installed_hyphenation() {
            push(ProofLang::from_tag(Some(h.locale.as_str())));
        }
        if let Some(entries) = folder.and_then(|f| std::fs::read_dir(f).ok()) {
            let mut names: Vec<String> = entries.filter_map(|e| e.ok()?.file_name().into_string().ok()).collect();
            names.sort();
            for n in names.iter().filter(|n| Kind::of(n) == Some(Kind::Spelling) && n.to_ascii_lowercase().ends_with(".dic")) {
                push(ProofLang::from_tag(Some(file_tag(n, Kind::Spelling).as_str())));
            }
        }
        langs
    }

    fn source_name(source: DictionarySource) -> &'static str {
        match source {
            DictionarySource::Folder => "folder",
            DictionarySource::Pack => "pack",
            DictionarySource::System => "system",
            _ => "builtin",
        }
    }

    fn of_kind(candidates: &[craft_proof::Candidate], kind: DictionaryKind) -> impl Iterator<Item = &craft_proof::Candidate> {
        candidates.iter().filter(move |c| c.kind == kind)
    }

    fn file_name(path: &Path) -> String {
        path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned())
    }

    pub(super) fn installed() -> Result<Value> {
        let folder = folder()?;
        let in_use: Vec<(ProofLang, Option<PathBuf>)> = craft_proof::installed_dictionaries();
        let hyphenation = craft_proof::hyphen::installed_hyphenation();
        let mut languages: Vec<Value> = Vec::new();
        for lang in reported_languages(Some(&folder)) {
            let candidates = craft_proof::dictionary_candidates(lang);
            let listed = |kind: DictionaryKind| of_kind(&candidates, kind);
            // Spelling: the file read now, else the first candidate (the automatic choice).
            let reading = in_use.iter().find(|(l, _)| *l == lang).and_then(|(_, f)| f.clone()).or_else(|| craft_proof::pack_dictionary_file(lang));
            let spelling_choice = match &reading {
                Some(file) => {
                    listed(DictionaryKind::Spelling).find(|c| c.file.as_ref() == Some(file)).or_else(|| listed(DictionaryKind::Spelling).next())
                }
                None => listed(DictionaryKind::Spelling).find(|c| c.source == DictionarySource::BuiltIn),
            };
            let mut spelling = json!({"source": spelling_choice.map(|c| source_name(c.source))});
            if let Some(file) = reading.as_deref().or_else(|| spelling_choice.and_then(|c| c.file.as_deref())) {
                spelling["file"] = json!(file_name(file));
            }
            if let Some(error) = craft_proof::dictionary_load_error(lang) {
                spelling["error"] = json!(error);
            }
            // Hyphenation: a folder file, else a Language pack's, else the bundled patterns.
            let mut hyph = match craft_proof::hyphen::hyphenation_file(lang) {
                Some(file) => json!({"file": file_name(&file), "source": "folder"}),
                None => match listed(DictionaryKind::Hyphenation).find(|c| c.source == DictionarySource::Pack) {
                    Some(pack) => json!({"file": pack.name, "source": "pack"}),
                    None if listed(DictionaryKind::Hyphenation).any(|c| c.source == DictionarySource::BuiltIn)
                        || designcraft_compose::hyphen::Lang::for_language(&lang.tag()).is_some() =>
                    {
                        json!({"source": "bundled"})
                    }
                    None => json!({"source": null}),
                },
            };
            let tag = lang.tag().to_ascii_lowercase();
            if let Some(error) = hyphenation
                .iter()
                .find(|h| h.error.is_some() && (h.locale == tag || designcraft_doc::language_subtag(&h.locale) == tag))
                .and_then(|h| h.error.clone())
            {
                hyph["error"] = json!(error);
            }
            languages.push(json!({"language": tag, "spelling": spelling, "hyphenation": hyph}));
        }
        Ok(json!({"languages": languages}))
    }
}
