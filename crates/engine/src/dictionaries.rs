//! User dictionaries: word lists kept in files that apply to every document, several per language
//! key in check order (`*` for All Languages), shared with other sessions and apps.
//!
//! The store is configured in `<settings>/dictionaries/user-dictionaries.json`:
//! `{"version": 1, "mergeIntoDocument": false, "dictionaries": [{"language", "path"}]}`. The files
//! use craft-proof's custom-dictionary format (one added word a line), with removed words in a
//! `<stem>.removed.txt` sibling. A language key with no entries of its own uses its default file,
//! `<settings>/custom-dictionary.txt` for `*` (WordCraft's file) and
//! `<settings>/custom-dictionary.<key>.txt` for the others, created on the first write.
//!
//! Each entry is `ok`, `missing`, `unreadable`, `readOnly` or `locked` ([`State`]). A session
//! locks each writable file it loads with `<file>.lock` and never breaks another's lock. Files
//! are checked for changes other sessions saved on each list call, before each write, when a
//! document is opened and when the window calls [`Session::refresh_dictionaries`].
//!
//! After every change each session using the store gets a fresh
//! [`designcraft_doc::UserDictionaries`]: the used entries' words in list order and the session's
//! ignored words. Ignored words (Ignore All) live in craft-proof's per-language ignore lists for
//! the session and need no store. There is no store on the web or without a settings folder.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, OnceLock, PoisonError};

use serde_json::Value;

use crate::cmd::{CommandSpec, always, bad, cmd, str_param};
use crate::{Result, Session};

/// Why a user-dictionary command fails when there is no store.
pub const NO_STORE: &str = "User dictionaries need a settings folder; words can still be added to the document.";

/// The language keys this process ignored words for; craft-proof keeps the words.
fn ignored_keys() -> &'static Mutex<BTreeSet<String>> {
    static KEYS: OnceLock<Mutex<BTreeSet<String>>> = OnceLock::new();
    KEYS.get_or_init(Default::default)
}

/// The words ignored this session, per language key (keys without words left out).
pub(crate) fn ignored_lists() -> BTreeMap<String, Vec<String>> {
    let keys = ignored_keys().lock().unwrap_or_else(PoisonError::into_inner).clone();
    keys.into_iter()
        .filter_map(|key| {
            let words = craft_proof::ignored_words(&key);
            (!words.is_empty()).then_some((key, words))
        })
        .collect()
}

/// Ignore `word` in runs whose key chain holds `key`, until the app closes.
pub(crate) fn ignore_word(key: &str, word: &str) {
    ignored_keys().lock().unwrap_or_else(PoisonError::into_inner).insert(key.to_owned());
    craft_proof::ignore_word_in(key, word);
}

/// The `language` parameter as a language key ([`designcraft_doc::language_key`]: a key or a
/// document language name), `default` when it is absent.
pub(crate) fn key_param(command: &str, p: &Value, default: Option<&str>) -> Result<Option<String>> {
    match str_param(p, "language").map(str::trim).filter(|l| !l.is_empty()) {
        Some(language) => {
            designcraft_doc::language_key(language).map(Some).ok_or_else(|| bad(command, format!("{language} isn't a language that has word lists")))
        }
        None => Ok(default.map(str::to_owned)),
    }
}

/// A language key as messages name it.
#[cfg(not(target_arch = "wasm32"))]
fn key_name(key: &str) -> String {
    if key == "*" { "All Languages".to_owned() } else { key.to_owned() }
}

/// `word` as a word list keeps it, or the error for one that isn't a single word.
#[cfg(not(target_arch = "wasm32"))]
fn dictionary_word(command: &str, word: &str) -> Result<String> {
    let word = word.trim();
    if word.is_empty() {
        return Err(bad(command, "missing word"));
    }
    craft_proof::custom_word(word).ok_or_else(|| bad(command, format!("{word} isn't a single word of at most 64 letters")))
}

/// Which word list of a dictionary a command names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WordList {
    Added,
    Removed,
    Ignored,
}

fn word_list(command: &str, p: &Value, ignored: bool) -> Result<WordList> {
    match str_param(p, "list") {
        None | Some("added") => Ok(WordList::Added),
        Some("removed") => Ok(WordList::Removed),
        Some("ignored") if ignored => Ok(WordList::Ignored),
        Some(other) if ignored => Err(bad(command, format!("list must be \"added\", \"removed\" or \"ignored\", not \"{other}\""))),
        Some(other) => Err(bad(command, format!("list must be \"added\" or \"removed\", not \"{other}\""))),
    }
}

pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(query "dictionary.list", "User Dictionaries", [], None,
            "{language?} → {available, mergeIntoDocument, dictionaries: [{language, path, name, isDefault, state: \"ok\"|\"missing\"|\"unreadable\"|\"readOnly\"|\"locked\", error?, lockedSince?, added, removed, exceptions}]}: each language key's user dictionaries in check order, all keys when `language` is omitted. `isDefault`: the key's default file, used while the key lists none of its own. Missing and unreadable dictionaries' words aren't used; read-only and locked ones are used but not edited. `available` is false without a settings folder",
            always, handlers::list),
        cmd!(noundo "dictionary.new", "New User Dictionary", [], None,
            "{language, path} — create an empty dictionary file (`.txt` is added when the name has another extension) and append it to the language's list; refused when the file exists → the language's dictionary.list",
            always, handlers::new),
        cmd!(noundo "dictionary.add", "Add User Dictionary", [], None,
            "{language, path} — append an existing text dictionary file (one word a line) to the language's list; refused when it is listed already or isn't a text file → the language's dictionary.list",
            always, handlers::add),
        cmd!(noundo "dictionary.remove", "Remove User Dictionary", [], None,
            "{language, path} — take a dictionary out of the language's list; the file stays. Refused for the language's default file → the language's dictionary.list",
            always, handlers::remove),
        cmd!(noundo "dictionary.relink", "Relink User Dictionary", [], None,
            "{language, path, to} — point a listed dictionary at the readable file `to`, keeping its place in the list → the language's dictionary.list",
            always, handlers::relink),
        cmd!(noundo "dictionary.move", "Move User Dictionary", [], None,
            "{language, path, index} — move a dictionary to `index` (from 0, clamped to the list) in the language's check order → the language's dictionary.list",
            always, handlers::move_to),
        cmd!(noundo "dictionary.settings", "User Dictionary Settings", [], None,
            "{mergeIntoDocument?} → {mergeIntoDocument}: with it on, Save and Package first copy the user dictionaries' words into the document",
            always, handlers::settings),
        cmd!(query "dictionary.words", "User Dictionary Words", [], None,
            "{language? = \"*\", dictionary?: path, list?: \"added\"|\"removed\"|\"ignored\" = \"added\"} → [word]: one listed dictionary's words as written (with their ~), or, without `dictionary`, the words of the language's used dictionaries, the first dictionary's entry for each word. `ignored`: the words ignored for the language this session",
            always, handlers::words),
        cmd!(noundo "dictionary.addWord", "Add to User Dictionary", [], None,
            "{word, language? = \"*\", list?: \"added\"|\"removed\" = \"added\", dictionary?: path} — add the word to the first editable dictionary of the language's list (or to `dictionary`), off its other list; a word with ~ is a hyphenation exception → {dictionary: path}",
            always, handlers::add_word),
        cmd!(noundo "dictionary.removeWord", "Remove from User Dictionary", [], None,
            "{word, language? = \"*\", list?: \"added\"|\"removed\" = \"added\", dictionary?: path} — take the word off that list of every dictionary of the language that has it (or of `dictionary`); refused when one of them can't be edited → {removed: whether a list had it}",
            always, handlers::remove_word),
    ]
}

impl Session {
    /// Check the user dictionary files for words other sessions saved, files that went missing or
    /// came back, and locks that went away; every open document gets the result. The window calls
    /// it when a document is brought to the front.
    pub fn refresh_dictionaries(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(store) = self.dictionary_store.clone() {
            native::lock(&store).refresh();
        }
        self.follow_dictionary_store();
    }

    /// How many listed user dictionaries can't be found: their words aren't used.
    pub fn missing_dictionaries(&self) -> usize {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(store) = &self.dictionary_store {
            return native::lock(store).missing();
        }
        0
    }

    /// The number of missing user dictionaries the first time any are missing this session, for
    /// the window's one notice ("<n> user dictionaries can't be found"); None afterwards and
    /// while none is missing.
    pub fn take_missing_dictionaries_notice(&mut self) -> Option<usize> {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(store) = &self.dictionary_store {
            return native::lock(store).take_missing_notice();
        }
        None
    }

    /// The user dictionary store this session uses, if any.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn dictionary_store(&self) -> Option<&native::SharedStore> {
        self.dictionary_store.as_ref()
    }

    /// Use `store` (None: no store) for this session's user dictionaries; open documents get its
    /// words at once. Sessions start with the store [`crate::cmd::spelling::use_settings_dictionaries`] opened.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn set_dictionary_store(&mut self, store: Option<native::SharedStore>) {
        self.dictionary_store = store;
        match &self.dictionary_store {
            Some(store) => {
                let snapshot = native::lock(store).snapshot();
                self.adopt_user_dictionaries(snapshot);
            }
            None => self.set_user_dictionaries(designcraft_doc::UserDictionaries { ignored: ignored_lists(), ..Default::default() }),
        }
    }

    /// Take the store's latest words when another session sharing it changed them.
    pub(crate) fn follow_dictionary_store(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(store) = &self.dictionary_store {
            let snapshot = native::lock(store).snapshot();
            if snapshot.generation != self.user_dictionaries.generation {
                self.adopt_user_dictionaries(snapshot);
            }
        }
    }

    /// Give this session, and its open documents, the store's user dictionaries as they are.
    #[cfg(not(target_arch = "wasm32"))]
    fn adopt_user_dictionaries(&mut self, dictionaries: std::sync::Arc<designcraft_doc::UserDictionaries>) {
        self.user_dictionaries = dictionaries;
        self.sync_user_dictionaries();
    }

    /// The ignored words changed: rebuild the user dictionaries with them.
    pub(crate) fn ignored_words_changed(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(store) = self.dictionary_store.clone() {
            native::lock(&store).rebuild();
            self.follow_dictionary_store();
            return;
        }
        let mut next = (*self.user_dictionaries).clone();
        next.ignored = ignored_lists();
        self.set_user_dictionaries(next);
    }

    /// How many user dictionaries a language key's list holds whose words are used.
    pub(crate) fn user_dictionary_count(&self, key: &str) -> usize {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(store) = &self.dictionary_store {
            return native::lock(store).used_count(key);
        }
        let _ = key;
        0
    }

    /// Before command `id`: with Merge User Dictionary into Document on, Save and Package copy
    /// the user dictionaries' words into the document first, outside its undo history. Returns
    /// what [`Session::dictionaries_after`] needs to put the document back if the save fails.
    pub(crate) fn dictionaries_before(&mut self, id: &str) -> Option<SaveMerge> {
        if !matches!(id, "file.save" | "file.saveAs" | "file.package") || !self.merges_on_save() {
            return None;
        }
        let st = self.active_mut()?;
        let mut doc = (*st.doc).clone();
        let user = doc.dictionaries.clone();
        let counts = crate::cmd::spelling::merge_user_dictionaries(&mut doc, &user);
        if counts == Default::default() {
            return None;
        }
        let before = std::mem::replace(&mut st.doc, std::sync::Arc::new(doc));
        st.bump_revision();
        Some(SaveMerge { uid: st.uid, before })
    }

    /// Whether Merge User Dictionary into Document is on.
    fn merges_on_save(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(store) = &self.dictionary_store {
            return native::lock(store).merge_into_document();
        }
        false
    }

    /// After command `id` (`ok`: it succeeded): a failed save takes its merge back, a document
    /// opened checks the dictionary files again, and the store's latest words reach this session.
    pub(crate) fn dictionaries_after(&mut self, id: &str, merge: Option<SaveMerge>, ok: bool) {
        if let Some(merge) = merge.filter(|_| !ok)
            && let Some(st) = self.docs.iter_mut().find(|st| st.uid == merge.uid)
        {
            st.doc = merge.before;
            st.bump_revision();
        }
        if ok && id == "file.open" {
            self.refresh_dictionaries();
        } else {
            self.follow_dictionary_store();
        }
    }
}

/// A document a save merged the user dictionaries into, as it was before.
pub(crate) struct SaveMerge {
    uid: u64,
    before: std::sync::Arc<designcraft_doc::Document>,
}

/// Removes the dictionary locks of the store [`crate::cmd::spelling::use_settings_dictionaries`]
/// opened when dropped: keep it until the app ends.
#[derive(Debug)]
pub struct DictionaryLocks {
    _private: (),
}

impl DictionaryLocks {
    pub(crate) fn new() -> Self {
        DictionaryLocks { _private: () }
    }
}

impl Drop for DictionaryLocks {
    fn drop(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(store) = native::default_store() {
            native::lock(&store).release_locks();
        }
    }
}

/// The user dictionaries a new session starts with: the default store's.
pub(crate) fn default_snapshot() -> std::sync::Arc<designcraft_doc::UserDictionaries> {
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(store) = native::default_store() {
        return native::lock(&store).snapshot();
    }
    std::sync::Arc::default()
}

#[cfg(not(target_arch = "wasm32"))]
pub use native::{DictionaryStore, SharedStore, State, default_store, open_default};

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use std::collections::{BTreeSet, HashSet};
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
    use std::time::SystemTime;

    use craft_proof::{DictionaryLock, LockOutcome, UserList};
    use designcraft_doc::{DictionaryWords, UserDictionaries};
    use serde::{Deserialize, Serialize};
    use serde_json::{Value, json};

    use super::key_name;
    use crate::cmd::spelling::exception_word;

    /// The name a lock file gives its holder.
    const APP: &str = "DesignCraft";
    /// Largest `user-dictionaries.json` read.
    const MAX_CONFIG_BYTES: u64 = 4 << 20;
    /// How much of a file is read to tell a text dictionary from another format.
    const SNIFF_BYTES: u64 = 64 << 10;
    const AT_LEAST_ONE: &str = "Each language keeps at least one user dictionary.";
    const BINARY: &str = "This dictionary format can't be read. Export its words as a text file and add that file.";

    /// A store several sessions share (the window's and its Book workers').
    pub type SharedStore = Arc<Mutex<DictionaryStore>>;

    pub(crate) fn lock(store: &SharedStore) -> MutexGuard<'_, DictionaryStore> {
        store.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn default_slot() -> &'static Mutex<Option<SharedStore>> {
        static SLOT: OnceLock<Mutex<Option<SharedStore>>> = OnceLock::new();
        SLOT.get_or_init(Default::default)
    }

    /// The store of the settings folder, which new sessions use.
    pub fn default_store() -> Option<SharedStore> {
        default_slot().lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Open the store of the settings folder `settings` for every session made from now on.
    pub fn open_default(settings: &Path) {
        let store = Arc::new(Mutex::new(DictionaryStore::open(settings)));
        *default_slot().lock().unwrap_or_else(PoisonError::into_inner) = Some(store);
    }

    /// What a user dictionary entry is.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub enum State {
        Ok,
        /// The file is absent (an entry the user listed, not a default file). Its words aren't used.
        Missing,
        /// Over the caps or an I/O error, with its text. Its words aren't used.
        Unreadable(String),
        /// The system refuses writing. Used, not edited.
        ReadOnly,
        /// Another session holds the lock (None when the lock file can't be read). Used, not edited.
        Locked(Option<DictionaryLock>),
    }

    impl State {
        fn id(&self) -> &'static str {
            match self {
                State::Ok => "ok",
                State::Missing => "missing",
                State::Unreadable(_) => "unreadable",
                State::ReadOnly => "readOnly",
                State::Locked(_) => "locked",
            }
        }

        /// Whether its words count.
        fn used(&self) -> bool {
            matches!(self, State::Ok | State::ReadOnly | State::Locked(_))
        }

        /// Why it can't be edited, for messages; None for `ok`.
        fn reason(&self, path: &Path) -> Option<String> {
            match self {
                State::Ok => None,
                State::Missing => Some("it can't be found".to_owned()),
                State::Unreadable(e) => Some(format!("it can't be read ({e})")),
                State::ReadOnly => Some("the file is read-only".to_owned()),
                State::Locked(lock) => Some(locked_message(lock.as_ref(), path)),
            }
        }
    }

    fn locked_message(lock: Option<&DictionaryLock>, path: &Path) -> String {
        let file = craft_proof::lock_file(path);
        match lock {
            Some(DictionaryLock { app, since: Some(since), .. }) if !app.is_empty() => {
                format!("Locked by another {app} session since {}. If none is running, delete {}.", since.to_rfc3339(), file.display())
            }
            _ => format!("Locked by another session. If none is running, delete {}.", file.display()),
        }
    }

    /// A file's size and modification time, to notice another process's save.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    struct Stamp {
        modified: Option<SystemTime>,
        len: u64,
    }

    fn stamp(path: &Path) -> Option<Stamp> {
        std::fs::metadata(path).ok().map(|m| Stamp { modified: m.modified().ok(), len: m.len() })
    }

    /// The stamps of a dictionary file and its removed-words file.
    fn stamps(path: &Path) -> (Option<Stamp>, Option<Stamp>) {
        (stamp(path), stamp(&craft_proof::removed_words_file(path)))
    }

    struct Entry {
        language: String,
        path: PathBuf,
        /// The key's default file, used while the key lists none of its own.
        implicit: bool,
        state: State,
        stamps: (Option<Stamp>, Option<Stamp>),
    }

    impl Entry {
        fn new(language: &str, path: PathBuf, implicit: bool) -> Self {
            Entry { language: language.to_owned(), path, implicit, state: State::Ok, stamps: (None, None) }
        }

        fn list(&self) -> UserList {
            UserList::new(&self.language, Some(&self.path))
        }

        /// The file's name without its extension ("Clients" for `Clients.txt`), as rows and messages show it.
        fn name(&self) -> String {
            self.path.file_stem().map_or_else(|| self.path.display().to_string(), |n| n.to_string_lossy().into_owned())
        }
    }

    #[derive(Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Config {
        version: u32,
        #[serde(default)]
        merge_into_document: bool,
        #[serde(default)]
        dictionaries: Vec<ConfigEntry>,
    }

    #[derive(Serialize, Deserialize)]
    struct ConfigEntry {
        language: String,
        path: PathBuf,
    }

    /// The user dictionaries of one settings folder.
    pub struct DictionaryStore {
        settings: PathBuf,
        merge_into_document: bool,
        /// The entries the user listed, in config order, then the default files of the keys that
        /// list none.
        entries: Vec<Entry>,
        /// Keys whose default file is used while they list nothing: `*`, keys with a default file
        /// in the settings folder, and every key listed once.
        default_keys: BTreeSet<String>,
        /// The dictionaries this store locked.
        held: HashSet<PathBuf>,
        config_stamp: Option<Stamp>,
        folder_stamp: Option<Stamp>,
        /// The missing-dictionary notice was given.
        noticed: bool,
        snapshot: Arc<UserDictionaries>,
    }

    impl Drop for DictionaryStore {
        fn drop(&mut self) {
            self.release_locks();
        }
    }

    fn absolute(path: &Path) -> PathBuf {
        std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
    }

    impl DictionaryStore {
        /// Open the store of settings folder `settings`: read its config (a file that can't be
        /// parsed is renamed `user-dictionaries.json.bad`, with one logged warning, and the store
        /// starts empty), load every dictionary and lock the writable ones.
        pub fn open(settings: &Path) -> Self {
            let mut store = DictionaryStore {
                settings: absolute(settings),
                merge_into_document: false,
                entries: Vec::new(),
                default_keys: BTreeSet::from(["*".to_owned()]),
                held: HashSet::new(),
                config_stamp: None,
                folder_stamp: None,
                noticed: false,
                snapshot: Arc::default(),
            };
            if let Some(config) = store.read_config() {
                store.apply_config(config);
            }
            store.scan_defaults();
            store.normalize();
            store.rebuild();
            store
        }

        fn config_path(&self) -> PathBuf {
            self.settings.join("dictionaries").join("user-dictionaries.json")
        }

        /// The default file of language key `key`.
        pub fn default_path(&self, key: &str) -> PathBuf {
            if key == "*" { self.settings.join("custom-dictionary.txt") } else { self.settings.join(format!("custom-dictionary.{key}.txt")) }
        }

        /// The config file, or None when there is none or it can't be parsed (then it is renamed).
        fn read_config(&mut self) -> Option<Config> {
            use std::io::Read as _;
            let path = self.config_path();
            self.config_stamp = stamp(&path);
            let mut bytes = Vec::new();
            match std::fs::File::open(&path).and_then(|f| f.take(MAX_CONFIG_BYTES + 1).read_to_end(&mut bytes)) {
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
                Err(e) => {
                    log::warn!("user dictionaries: {} can't be read ({e}); no user dictionaries are listed", path.display());
                    return None;
                }
            }
            let parsed = if bytes.len() as u64 > MAX_CONFIG_BYTES {
                Err(format!("larger than {MAX_CONFIG_BYTES} bytes"))
            } else {
                serde_json::from_slice::<Config>(&bytes).map_err(|e| e.to_string())
            };
            match parsed {
                Ok(config) => {
                    if config.version > 1 {
                        log::warn!(
                            "user dictionaries: {} is from a newer version ({}); the parts this one knows are used",
                            path.display(),
                            config.version
                        );
                    }
                    Some(config)
                }
                Err(e) => {
                    let mut bad = path.clone().into_os_string();
                    bad.push(".bad");
                    let bad = PathBuf::from(bad);
                    let _ = std::fs::remove_file(&bad);
                    match std::fs::rename(&path, &bad) {
                        Ok(()) => log::warn!(
                            "user dictionaries: {} can't be read ({e}); it was renamed {} and the list starts empty",
                            path.display(),
                            bad.display()
                        ),
                        Err(r) => log::warn!("user dictionaries: {} can't be read ({e}) or renamed ({r}); the list starts empty", path.display()),
                    }
                    self.config_stamp = None;
                    None
                }
            }
        }

        /// Make the listed entries those of `config`, keeping the state of entries it still
        /// lists. Returns whether the list changed.
        fn apply_config(&mut self, config: Config) -> bool {
            let mut changed = self.merge_into_document != config.merge_into_document;
            self.merge_into_document = config.merge_into_document;
            let folder = self.settings.join("dictionaries");
            let mut wanted: Vec<(String, PathBuf)> = Vec::new();
            for e in config.dictionaries {
                let Some(key) = designcraft_doc::language_key(&e.language) else { continue };
                let path = if e.path.is_relative() { folder.join(&e.path) } else { e.path };
                if !wanted.iter().any(|(k, p)| *k == key && *p == path) {
                    wanted.push((key, path));
                }
            }
            let mut old: Vec<Entry> = std::mem::take(&mut self.entries);
            for (key, path) in wanted {
                match old.iter().position(|e| !e.implicit && e.language == key && e.path == path) {
                    Some(i) => self.entries.push(old.remove(i)),
                    None => {
                        let mut entry = Entry::new(&key, path, false);
                        self.load(&mut entry);
                        self.entries.push(entry);
                        changed = true;
                    }
                }
            }
            // The default files stay; normalize drops those a listed entry now replaces.
            for entry in old {
                if entry.implicit {
                    self.entries.push(entry);
                } else {
                    self.release(&entry);
                    changed = true;
                }
            }
            changed
        }

        fn save_config(&mut self) -> std::result::Result<(), String> {
            let config = Config {
                version: 1,
                merge_into_document: self.merge_into_document,
                dictionaries: self
                    .entries
                    .iter()
                    .filter(|e| !e.implicit)
                    .map(|e| ConfigEntry { language: e.language.clone(), path: e.path.clone() })
                    .collect(),
            };
            let path = self.config_path();
            let bytes = serde_json::to_vec_pretty(&config).map_err(|e| e.to_string())?;
            let written = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| crate::atomic::write_atomic(&path, &bytes));
            self.config_stamp = stamp(&path);
            written.map_err(|e| format!("The user dictionary list couldn't be saved to {}: {e}", path.display()))
        }

        /// Note the keys whose default file is in the settings folder.
        fn scan_defaults(&mut self) {
            self.folder_stamp = stamp(&self.settings);
            let Ok(dir) = std::fs::read_dir(&self.settings) else { return };
            for item in dir.flatten() {
                let name = item.file_name();
                let Some(key) = name.to_str().and_then(|n| n.strip_prefix("custom-dictionary.")).and_then(|n| n.strip_suffix(".txt")) else {
                    continue;
                };
                if !key.is_empty() && !key.ends_with(".removed") && designcraft_doc::language_key(key).as_deref() == Some(key) {
                    self.default_keys.insert(key.to_owned());
                }
            }
        }

        /// Every key in use has a list: its own entries, else its default file. Returns whether
        /// the entries changed.
        fn normalize(&mut self) -> bool {
            let listed: BTreeSet<String> = self.entries.iter().filter(|e| !e.implicit).map(|e| e.language.clone()).collect();
            self.default_keys.extend(listed.iter().cloned());
            let mut changed = false;
            let mut kept = Vec::with_capacity(self.entries.len());
            for entry in std::mem::take(&mut self.entries) {
                if entry.implicit && listed.contains(&entry.language) {
                    self.release(&entry);
                    changed = true;
                } else {
                    kept.push(entry);
                }
            }
            self.entries = kept;
            let keys: Vec<String> = self.default_keys.iter().filter(|k| !self.entries.iter().any(|e| e.language == **k)).cloned().collect();
            for key in keys {
                let mut entry = Entry::new(&key, self.default_path(&key), true);
                self.load(&mut entry);
                self.entries.push(entry);
                changed = true;
            }
            changed
        }

        /// Read an entry's words and find its state, locking it when it can be written.
        fn load(&mut self, entry: &mut Entry) {
            let list = entry.list();
            entry.stamps = stamps(&entry.path);
            entry.state = match craft_proof::load_user_list(&list) {
                Ok(()) => self.lock_state(&entry.path),
                Err(e) => {
                    craft_proof::drop_user_list(&list);
                    match e.kind() {
                        // A default file is created on the first write; until then it has no words.
                        std::io::ErrorKind::NotFound if entry.implicit => State::Ok,
                        std::io::ErrorKind::NotFound => State::Missing,
                        _ => State::Unreadable(e.to_string()),
                    }
                }
            };
        }

        /// `ok` when this store holds or takes the lock of the writable file `path`.
        fn lock_state(&mut self, path: &Path) -> State {
            if craft_proof::is_dictionary_read_only(path) {
                return State::ReadOnly;
            }
            let lock_exists = craft_proof::lock_file(path).exists();
            if self.held.contains(path) {
                if lock_exists {
                    return State::Ok;
                }
                // Someone deleted our lock: take it again.
                self.held.remove(path);
            } else if lock_exists {
                // Another session's, possibly in this process: never broken.
                return State::Locked(craft_proof::dictionary_lock(path));
            }
            match craft_proof::lock_dictionary(path, APP) {
                Ok(LockOutcome::Locked) => {
                    self.held.insert(path.to_path_buf());
                    State::Ok
                }
                Ok(LockOutcome::HeldBy(lock)) => State::Locked(Some(lock)),
                Ok(_) => State::Locked(None),
                Err(e) => {
                    log::warn!("user dictionaries: {} can't be locked ({e}); it is used but not edited", path.display());
                    State::ReadOnly
                }
            }
        }

        /// Forget an entry that leaves the list: its lock (if ours) and its words.
        fn release(&mut self, entry: &Entry) {
            if self.held.remove(&entry.path)
                && let Err(e) = craft_proof::unlock_dictionary(&entry.path)
            {
                log::warn!("user dictionaries: the lock of {} can't be removed: {e}", entry.path.display());
            }
            craft_proof::drop_user_list(&entry.list());
        }

        /// Remove every lock this store holds (at exit).
        pub fn release_locks(&mut self) {
            for path in std::mem::take(&mut self.held) {
                if let Err(e) = craft_proof::unlock_dictionary(&path) {
                    log::warn!("user dictionaries: the lock of {} can't be removed: {e}", path.display());
                }
            }
        }

        /// Check the files for changes: the config another session saved, default files that
        /// appeared, dictionaries saved, deleted or restored, locks that went away. Rebuilds the
        /// user dictionaries when anything changed; returns whether it did.
        pub fn refresh(&mut self) -> bool {
            let mut changed = false;
            if stamp(&self.config_path()) != self.config_stamp
                && let Some(config) = self.read_config()
            {
                changed |= self.apply_config(config);
            }
            if stamp(&self.settings) != self.folder_stamp {
                self.scan_defaults();
            }
            changed |= self.normalize();
            let mut entries = std::mem::take(&mut self.entries);
            for entry in &mut entries {
                let now = stamps(&entry.path);
                let recheck = now != entry.stamps
                    || match &entry.state {
                        State::Locked(_) => !craft_proof::lock_file(&entry.path).exists(),
                        State::ReadOnly => !craft_proof::is_dictionary_read_only(&entry.path),
                        _ => false,
                    };
                if recheck {
                    let before = (entry.state.clone(), entry.stamps);
                    self.load(entry);
                    changed |= before != (entry.state.clone(), entry.stamps);
                }
            }
            self.entries = entries;
            if changed {
                self.rebuild();
            }
            changed
        }

        /// Make the snapshot sessions use from the used entries' words and the ignored words.
        pub fn rebuild(&mut self) {
            let mut dictionaries = Vec::new();
            for entry in self.entries.iter().filter(|e| e.state.used()) {
                let list = entry.list();
                let (exceptions, added): (Vec<String>, Vec<String>) =
                    craft_proof::added_words_in(&list).into_iter().partition(|w| designcraft_doc::parse_hyphenation_exception(w, false).1.is_some());
                dictionaries.push(DictionaryWords {
                    language: entry.language.clone(),
                    added,
                    removed: craft_proof::removed_words_in(&list),
                    exceptions,
                });
            }
            let generation = crate::NEXT_DICTIONARY_GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            self.snapshot = Arc::new(UserDictionaries { dictionaries, ignored: super::ignored_lists(), generation });
        }

        /// The user dictionaries and ignored words as last built.
        pub fn snapshot(&self) -> Arc<UserDictionaries> {
            self.snapshot.clone()
        }

        pub fn merge_into_document(&self) -> bool {
            self.merge_into_document
        }

        /// How many listed dictionaries can't be found.
        pub fn missing(&self) -> usize {
            self.entries.iter().filter(|e| e.state == State::Missing).count()
        }

        pub(crate) fn take_missing_notice(&mut self) -> Option<usize> {
            let missing = self.missing();
            if missing == 0 || self.noticed {
                return None;
            }
            self.noticed = true;
            Some(missing)
        }

        pub(crate) fn used_count(&self, key: &str) -> usize {
            self.entries.iter().filter(|e| e.language == key && e.state.used()).count()
        }

        /// Make sure `key` has a list (its default file when it lists nothing).
        fn ensure_key(&mut self, key: &str) {
            if self.default_keys.insert(key.to_owned()) && self.normalize() {
                self.rebuild();
            }
        }

        /// Indices of `key`'s list, in check order.
        fn list_of(&self, key: &str) -> Vec<usize> {
            (0..self.entries.len()).filter(|&i| self.entries[i].language == key).collect()
        }

        fn find(&self, key: &str, path: &Path) -> Option<usize> {
            self.list_of(key).into_iter().find(|&i| self.entries[i].path == path)
        }

        fn row(&self, entry: &Entry) -> Value {
            let list = entry.list();
            let used = entry.state.used();
            let added = if used { craft_proof::added_words_in(&list) } else { Vec::new() };
            let exceptions = added.iter().filter(|w| designcraft_doc::parse_hyphenation_exception(w, false).1.is_some()).count();
            let mut row = json!({
                "language": entry.language,
                "path": entry.path,
                "name": entry.name(),
                "isDefault": entry.implicit,
                "state": entry.state.id(),
                "added": added.len() - exceptions,
                "removed": if used { craft_proof::removed_words_in(&list).len() } else { 0 },
                "exceptions": exceptions,
            });
            match &entry.state {
                State::Unreadable(e) => row["error"] = json!(e),
                State::Locked(lock) => {
                    row["error"] = json!(locked_message(lock.as_ref(), &entry.path));
                    if let Some(since) = lock.as_ref().and_then(|l| l.since) {
                        row["lockedSince"] = json!(since.to_rfc3339());
                    }
                }
                _ => {}
            }
            row
        }

        /// `dictionary.list`: checks the files first.
        pub fn list(&mut self, key: Option<&str>) -> Value {
            self.refresh();
            if let Some(key) = key {
                self.ensure_key(key);
            }
            let rows: Vec<Value> = self.entries.iter().filter(|e| key.is_none_or(|k| e.language == k)).map(|e| self.row(e)).collect();
            json!({"available": true, "mergeIntoDocument": self.merge_into_document, "dictionaries": rows})
        }

        /// A list change is done: drop shadowed defaults, save the config, rebuild.
        fn list_changed(&mut self) -> std::result::Result<(), String> {
            self.normalize();
            self.rebuild();
            self.save_config()
        }

        /// `dictionary.new`: `path` made absolute with `.txt`.
        pub fn create(&mut self, key: &str, path: &Path) -> std::result::Result<(), String> {
            if path.exists() {
                return Err(format!("{} already exists", path.display()));
            }
            std::fs::OpenOptions::new().write(true).create_new(true).open(path).map_err(|e| format!("{} can't be created: {e}", path.display()))?;
            let mut entry = Entry::new(key, path.to_path_buf(), false);
            self.load(&mut entry);
            self.entries.push(entry);
            self.list_changed()
        }

        /// `dictionary.add`.
        pub fn add(&mut self, key: &str, path: &Path) -> std::result::Result<(), String> {
            if self.entries.iter().any(|e| !e.implicit && e.language == key && e.path == path) {
                return Err(format!("{} is already in the {} list", path.display(), key_name(key)));
            }
            check_text_file(path)?;
            let mut entry = Entry::new(key, path.to_path_buf(), false);
            self.load(&mut entry);
            self.entries.push(entry);
            self.list_changed()
        }

        /// `dictionary.remove`: the file stays.
        pub fn remove(&mut self, key: &str, path: &Path) -> std::result::Result<(), String> {
            let Some(i) = self.find(key, path) else {
                if *path == self.default_path(key) {
                    return Err(AT_LEAST_ONE.to_owned());
                }
                return Err(format!("{} isn't in the {} list", path.display(), key_name(key)));
            };
            if self.entries[i].implicit {
                return Err(AT_LEAST_ONE.to_owned());
            }
            let entry = self.entries.remove(i);
            self.release(&entry);
            self.list_changed()
        }

        /// `dictionary.relink`: `to` replaces the path in place.
        pub fn relink(&mut self, key: &str, path: &Path, to: &Path) -> std::result::Result<(), String> {
            let i = self.find(key, path).ok_or_else(|| format!("{} isn't in the {} list", path.display(), key_name(key)))?;
            if to != path && self.find(key, to).is_some() {
                return Err(format!("{} is already in the {} list", to.display(), key_name(key)));
            }
            std::fs::File::open(to).map_err(|e| format!("{} can't be read: {e}", to.display()))?;
            check_text_file(to)?;
            // Out of the list while it is released and loaded again; it goes back to its place.
            let mut entry = std::mem::replace(&mut self.entries[i], Entry::new(key, to.to_path_buf(), false));
            self.release(&entry);
            entry.path = to.to_path_buf();
            entry.implicit = false;
            self.load(&mut entry);
            self.entries[i] = entry;
            self.list_changed()
        }

        /// `dictionary.move`: `index` is clamped to the list.
        pub fn move_to(&mut self, key: &str, path: &Path, index: usize) -> std::result::Result<(), String> {
            let slots = self.list_of(key);
            let from = slots
                .iter()
                .position(|&i| self.entries[i].path == path)
                .ok_or_else(|| format!("{} isn't in the {} list", path.display(), key_name(key)))?;
            let to = index.min(slots.len().saturating_sub(1));
            if from == to {
                return Ok(());
            }
            let mut group: Vec<Entry> = slots.iter().rev().map(|&i| self.entries.remove(i)).collect();
            group.reverse();
            let moved = group.remove(from);
            group.insert(to, moved);
            for (&slot, entry) in slots.iter().zip(group) {
                self.entries.insert(slot, entry);
            }
            self.list_changed()
        }

        /// `dictionary.settings`.
        pub fn set_merge_into_document(&mut self, on: bool) -> std::result::Result<(), String> {
            if self.merge_into_document == on {
                return Ok(());
            }
            self.merge_into_document = on;
            self.save_config()
        }

        /// `dictionary.words` for the added or removed list.
        pub fn words(&mut self, key: &str, dictionary: Option<&Path>, removed: bool) -> std::result::Result<Vec<String>, String> {
            self.refresh();
            self.ensure_key(key);
            let of = |entry: &Entry| if removed { craft_proof::removed_words_in(&entry.list()) } else { craft_proof::added_words_in(&entry.list()) };
            if let Some(path) = dictionary {
                let i = self.find(key, path).ok_or_else(|| format!("{} isn't in the {} list", path.display(), key_name(key)))?;
                return Ok(if self.entries[i].state.used() { of(&self.entries[i]) } else { Vec::new() });
            }
            let mut seen = HashSet::new();
            let mut words = Vec::new();
            for i in self.list_of(key) {
                if self.entries[i].state.used() {
                    words.extend(of(&self.entries[i]).into_iter().filter(|w| seen.insert(exception_word(w))));
                }
            }
            Ok(words)
        }

        /// Refuse when the entry can't be edited; take its lock first if it is a default file
        /// written for the first time.
        fn editable(&mut self, i: usize) -> std::result::Result<(), String> {
            if self.entries[i].state == State::Ok && !self.held.contains(&self.entries[i].path) {
                let path = self.entries[i].path.clone();
                if let Some(dir) = path.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                let state = self.lock_state(&path);
                self.entries[i].state = state;
            }
            let entry = &self.entries[i];
            match entry.state.reason(&entry.path) {
                None => Ok(()),
                Some(reason) if matches!(entry.state, State::Locked(_) | State::ReadOnly) => Err(format!("{} is locked: {reason}", entry.name())),
                Some(reason) => Err(format!("{} can't be edited: {reason}", entry.name())),
            }
        }

        /// The dictionary a write to `key` goes to: `dictionary`, else the first editable one.
        fn target(&mut self, key: &str, dictionary: Option<&Path>) -> std::result::Result<usize, String> {
            self.ensure_key(key);
            if let Some(path) = dictionary {
                let i = self.find(key, path).ok_or_else(|| format!("{} isn't in the {} list", path.display(), key_name(key)))?;
                self.editable(i)?;
                return Ok(i);
            }
            let list = self.list_of(key);
            for &i in &list {
                if self.entries[i].state == State::Ok && self.editable(i).is_ok() {
                    return Ok(i);
                }
            }
            let first = list.first().map(|&i| &self.entries[i]);
            let state = first.and_then(|e| e.state.reason(&e.path)).unwrap_or_else(|| "it has none".to_owned());
            Err(format!("No {} user dictionary can be edited: {state}.", key_name(key)))
        }

        fn save(&mut self, i: usize) -> std::result::Result<(), String> {
            let entry = &mut self.entries[i];
            let saved = craft_proof::save_user_list(&entry.list());
            entry.stamps = stamps(&entry.path);
            saved.map_err(|e| format!("{} couldn't be saved: {e}", entry.name()))
        }

        /// `dictionary.addWord`: `word` as [`craft_proof::custom_word`] gives it. Returns the
        /// dictionary written.
        pub fn add_word(&mut self, key: &str, word: &str, removed: bool, dictionary: Option<&Path>) -> std::result::Result<PathBuf, String> {
            self.refresh();
            let i = self.target(key, dictionary)?;
            let list = self.entries[i].list();
            if removed {
                craft_proof::mark_misspelled_in(&list, word);
            } else {
                craft_proof::add_word_in(&list, word);
            }
            let saved = self.save(i);
            self.rebuild();
            saved.map(|()| self.entries[i].path.clone())
        }

        /// `dictionary.removeWord`: takes `word` off that list of each dictionary of `key` that
        /// has it (or of `dictionary`). Returns whether one had it.
        pub fn remove_word(&mut self, key: &str, word: &str, removed: bool, dictionary: Option<&Path>) -> std::result::Result<bool, String> {
            self.refresh();
            self.ensure_key(key);
            let candidates = match dictionary {
                Some(path) => vec![self.find(key, path).ok_or_else(|| format!("{} isn't in the {} list", path.display(), key_name(key)))?],
                None => self.list_of(key),
            };
            let wanted = exception_word(word);
            let holders: Vec<usize> = candidates
                .into_iter()
                .filter(|&i| {
                    let list = self.entries[i].list();
                    let words = if removed { craft_proof::removed_words_in(&list) } else { craft_proof::added_words_in(&list) };
                    words.iter().any(|w| exception_word(w) == wanted)
                })
                .collect();
            for &i in &holders {
                self.editable(i)?;
            }
            let mut saved = Ok(());
            for &i in &holders {
                craft_proof::forget_word_in(&self.entries[i].list(), word);
                saved = saved.and(self.save(i));
            }
            if !holders.is_empty() {
                self.rebuild();
            }
            saved.map(|()| !holders.is_empty())
        }
    }

    /// Refuse a file that isn't a text dictionary: a binary format (a NUL byte, or bytes that
    /// aren't UTF-8, in its first part), a folder, or one that can't be read.
    fn check_text_file(path: &Path) -> std::result::Result<(), String> {
        use std::io::Read as _;
        let meta = std::fs::metadata(path).map_err(|e| format!("{} can't be read: {e}", path.display()))?;
        if !meta.is_file() {
            return Err(format!("{} isn't a file", path.display()));
        }
        let mut head = Vec::new();
        std::fs::File::open(path)
            .and_then(|f| f.take(SNIFF_BYTES).read_to_end(&mut head))
            .map_err(|e| format!("{} can't be read: {e}", path.display()))?;
        // A multi-byte character cut at the end of the sample is not an error.
        let invalid = std::str::from_utf8(&head).err().is_some_and(|e| e.error_len().is_some());
        if head.contains(&0) || invalid {
            return Err(BINARY.to_owned());
        }
        Ok(())
    }
}

/// The command handlers. On the web there is no store: they say so.
#[cfg(not(target_arch = "wasm32"))]
mod handlers {
    use std::path::{Path, PathBuf};

    use serde_json::{Value, json};

    use super::native::{SharedStore, lock};
    use super::{WordList, dictionary_word, key_param, word_list};
    use crate::cmd::{bad, str_param};
    use crate::{Result, Session};

    fn store(s: &Session, command: &str) -> Result<SharedStore> {
        s.dictionary_store.clone().ok_or_else(|| bad(command, super::NO_STORE))
    }

    fn required_key(command: &str, p: &Value) -> Result<String> {
        key_param(command, p, None)?.ok_or_else(|| bad(command, "missing language"))
    }

    /// The path parameter `key` made absolute.
    fn path_param(command: &str, p: &Value, key: &str) -> Result<PathBuf> {
        let path = str_param(p, key).map(str::trim).filter(|v| !v.is_empty()).ok_or_else(|| bad(command, format!("missing {key}")))?;
        Ok(std::path::absolute(path).unwrap_or_else(|_| PathBuf::from(path)))
    }

    fn optional_path(command: &str, p: &Value, key: &str) -> Result<Option<PathBuf>> {
        if str_param(p, key).is_some_and(|v| !v.trim().is_empty()) { path_param(command, p, key).map(Some) } else { Ok(None) }
    }

    /// Run a list change, then answer with the key's dictionary.list; every session using the
    /// store follows at the end of the command.
    fn change(
        s: &mut Session,
        command: &str,
        key: &str,
        f: impl FnOnce(&mut super::native::DictionaryStore) -> std::result::Result<(), String>,
    ) -> Result<Value> {
        let store = store(s, command)?;
        let mut st = lock(&store);
        st.refresh();
        let done = f(&mut st);
        let listed = st.list(Some(key));
        drop(st);
        s.follow_dictionary_store();
        done.map_err(|e| bad(command, e))?;
        Ok(listed)
    }

    fn read_root(command: &str, path: &Path) -> Result<()> {
        crate::file_access::check_read(path).map_err(|e| bad(command, e))
    }

    pub fn list(s: &mut Session, p: &Value) -> Result<Value> {
        let key = key_param("dictionary.list", p, None)?;
        let Some(store) = s.dictionary_store.clone() else {
            return Ok(json!({"available": false, "mergeIntoDocument": false, "dictionaries": []}));
        };
        let listed = lock(&store).list(key.as_deref());
        s.follow_dictionary_store();
        Ok(listed)
    }

    pub fn new(s: &mut Session, p: &Value) -> Result<Value> {
        let command = "dictionary.new";
        let key = required_key(command, p)?;
        let mut path = path_param(command, p, "path")?;
        if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("txt")) {
            let mut name = path.clone().into_os_string();
            name.push(".txt");
            path = PathBuf::from(name);
        }
        crate::file_access::check_write(&path).map_err(|e| bad(command, e))?;
        change(s, command, &key, |st| st.create(&key, &path))
    }

    pub fn add(s: &mut Session, p: &Value) -> Result<Value> {
        let command = "dictionary.add";
        let key = required_key(command, p)?;
        let path = path_param(command, p, "path")?;
        read_root(command, &path)?;
        change(s, command, &key, |st| st.add(&key, &path))
    }

    pub fn remove(s: &mut Session, p: &Value) -> Result<Value> {
        let command = "dictionary.remove";
        let key = required_key(command, p)?;
        let path = path_param(command, p, "path")?;
        change(s, command, &key, |st| st.remove(&key, &path))
    }

    pub fn relink(s: &mut Session, p: &Value) -> Result<Value> {
        let command = "dictionary.relink";
        let key = required_key(command, p)?;
        let path = path_param(command, p, "path")?;
        let to = path_param(command, p, "to")?;
        read_root(command, &to)?;
        change(s, command, &key, |st| st.relink(&key, &path, &to))
    }

    pub fn move_to(s: &mut Session, p: &Value) -> Result<Value> {
        let command = "dictionary.move";
        let key = required_key(command, p)?;
        let path = path_param(command, p, "path")?;
        let index = match p.get("index") {
            Some(v) if v.is_u64() => usize::try_from(v.as_u64().unwrap_or(0)).unwrap_or(usize::MAX),
            Some(v) if v.is_i64() => 0,
            _ => return Err(bad(command, "index must be a whole number")),
        };
        change(s, command, &key, |st| st.move_to(&key, &path, index))
    }

    pub fn settings(s: &mut Session, p: &Value) -> Result<Value> {
        let command = "dictionary.settings";
        let store = store(s, command)?;
        let mut st = lock(&store);
        if let Some(on) = p.get("mergeIntoDocument") {
            let on = on.as_bool().ok_or_else(|| bad(command, "mergeIntoDocument must be true or false"))?;
            st.set_merge_into_document(on).map_err(|e| bad(command, e))?;
        }
        Ok(json!({"mergeIntoDocument": st.merge_into_document()}))
    }

    pub fn words(s: &mut Session, p: &Value) -> Result<Value> {
        let command = "dictionary.words";
        let key = key_param(command, p, Some("*"))?.unwrap_or_else(|| "*".to_owned());
        let list = word_list(command, p, true)?;
        if list == WordList::Ignored {
            return Ok(json!(craft_proof::ignored_words(&key)));
        }
        let dictionary = optional_path(command, p, "dictionary")?;
        let store = store(s, command)?;
        let words = lock(&store).words(&key, dictionary.as_deref(), list == WordList::Removed).map_err(|e| bad(command, e))?;
        s.follow_dictionary_store();
        Ok(json!(words))
    }

    pub fn add_word(s: &mut Session, p: &Value) -> Result<Value> {
        let command = "dictionary.addWord";
        let word = dictionary_word(command, str_param(p, "word").unwrap_or(""))?;
        let key = key_param(command, p, Some("*"))?.unwrap_or_else(|| "*".to_owned());
        let removed = word_list(command, p, false)? == WordList::Removed;
        let dictionary = optional_path(command, p, "dictionary")?;
        let store = store(s, command)?;
        let written = lock(&store).add_word(&key, &word, removed, dictionary.as_deref());
        s.follow_dictionary_store();
        let path = written.map_err(|e| bad(command, e))?;
        Ok(json!({"dictionary": path}))
    }

    pub fn remove_word(s: &mut Session, p: &Value) -> Result<Value> {
        let command = "dictionary.removeWord";
        let word = dictionary_word(command, str_param(p, "word").unwrap_or(""))?;
        let key = key_param(command, p, Some("*"))?.unwrap_or_else(|| "*".to_owned());
        let removed = word_list(command, p, false)? == WordList::Removed;
        let dictionary = optional_path(command, p, "dictionary")?;
        let store = store(s, command)?;
        let done = lock(&store).remove_word(&key, &word, removed, dictionary.as_deref());
        s.follow_dictionary_store();
        Ok(json!({"removed": done.map_err(|e| bad(command, e))?}))
    }
}

#[cfg(target_arch = "wasm32")]
mod handlers {
    use serde_json::{Value, json};

    use crate::cmd::bad;
    use crate::{Result, Session};

    pub fn list(_: &mut Session, _: &Value) -> Result<Value> {
        Ok(json!({"available": false, "mergeIntoDocument": false, "dictionaries": []}))
    }

    pub fn words(_: &mut Session, p: &Value) -> Result<Value> {
        let command = "dictionary.words";
        let key = super::key_param(command, p, Some("*"))?.unwrap_or_else(|| "*".to_owned());
        if super::word_list(command, p, true)? == super::WordList::Ignored {
            return Ok(json!(craft_proof::ignored_words(&key)));
        }
        Err(bad(command, super::NO_STORE))
    }

    macro_rules! no_store {
        ($($name:ident = $id:literal),* $(,)?) => {
            $(pub fn $name(_: &mut Session, _: &Value) -> Result<Value> {
                Err(bad($id, super::NO_STORE))
            })*
        };
    }

    no_store!(
        new = "dictionary.new",
        add = "dictionary.add",
        remove = "dictionary.remove",
        relink = "dictionary.relink",
        move_to = "dictionary.move",
        settings = "dictionary.settings",
        add_word = "dictionary.addWord",
        remove_word = "dictionary.removeWord",
    );
}
