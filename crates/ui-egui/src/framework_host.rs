//! The craft UI framework's `Host` for DesignCraft, and the words its components read in the app's language.
//!
//! The Keyboard Shortcuts dialog (`craft_menu::shortcuts`) asks the scope for its words and the `Host` for command labels.
//! DesignCraft's translations are `i18n::tr` tables keyed by English text, so this module builds both from them: a `Host`
//! whose `Commands` translate a command's label, and a `Words` whose lookup translates every word of a component by its
//! English text. Both are built once per language, because a new `Host` or `Words` is a new generation to the framework,
//! which then builds every view that reads them again.

use std::sync::{Arc, Mutex, PoisonError};

use craft_host::{AppInfo, Commands, Host};
use craft_ui_widgets::runtime::env::Words;

/// The labels of the app's commands in one language; a label with no translation stays English.
struct DcCommands {
    lang: String,
}

impl Commands for DcCommands {
    fn label(&self, _id: &str, english: &str) -> String {
        crate::i18n::tr(&self.lang, english).to_owned()
    }
}

/// The file service framework features pick files through (Import Theme… in Preferences); its panels are the app's
/// (`DesignApp::file_panels`).
static FILES: std::sync::OnceLock<Arc<dyn craft_host::Files>> = std::sync::OnceLock::new();

/// Installs the file service of the first app made; the hosts built from then on use it.
pub(crate) fn set_files(files: Arc<dyn craft_host::Files>) {
    let _ = FILES.set(files);
}

/// The host for the interface language `lang` (`UiState::language`): the same `Arc` every frame, so the framework does not
/// build its views again.
pub(crate) fn host(lang: &str) -> Arc<Host> {
    static HOSTS: Mutex<Vec<(String, Arc<Host>)>> = Mutex::new(Vec::new());
    let mut hosts = HOSTS.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, host)) = hosts.iter().find(|(code, _)| code == lang) {
        return host.clone();
    }
    let info = AppInfo { id: "designcraft", name: "DesignCraft", version: env!("CARGO_PKG_VERSION") };
    let mut builder = Host::builder(info).commands(Arc::new(DcCommands { lang: lang.to_owned() }));
    if let Some(files) = FILES.get() {
        builder = builder.files(files.clone());
    }
    #[cfg(test)]
    let builder = builder.i18n(pinned_region());
    let host = Arc::new(builder.build());
    hosts.push((lang.to_owned(), host.clone()));
    host
}

/// The catalogs of a test's host: English only, with numbers written as in the US. Without them the framework writes and reads
/// numbers in the machine's own region (a German one has "42,875 pt", and reads "12.5" as 125), which the suite's
/// expectations do not follow; CI's is a US one.
#[cfg(test)]
fn pinned_region() -> Arc<craft_i18n::I18n> {
    let (i18n, _) = craft_i18n::I18n::from_owned([], &[]);
    i18n.set_region(&craft_i18n::Region::from_tag("en-US"), craft_i18n::Digits::Locale);
    Arc::new(i18n)
}

/// The words of a framework component in `lang`: each word reads as the app's translation of its English text, and stays
/// English where the tables have none. A count reads the singular or the plural form of its English texts, with `{n}` filled.
pub(crate) fn words(lang: &str) -> Arc<Words> {
    static WORDS: Mutex<Vec<(String, Arc<Words>)>> = Mutex::new(Vec::new());
    let mut cache = WORDS.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, words)) = cache.iter().find(|(code, _)| code == lang) {
        return words.clone();
    }
    let (single, plural) = (lang.to_owned(), lang.to_owned());
    let words = Words::new(move |word| {
        let text = crate::i18n::tr(&single, word.english);
        (text != word.english).then(|| text.to_owned())
    })
    .with_plural(move |_id, n, one, other| {
        let form = if n == 1 { one } else { other };
        let text = crate::i18n::tr(&plural, form);
        (text != form).then(|| text.replace("{n}", &n.to_string()))
    });
    let words = Arc::new(words);
    cache.push((lang.to_owned(), words.clone()));
    words
}

/// Runs `body` with the framework's words and layout direction in the interface language `lang`. The dock gives its panels the
/// same; what draws outside it (the menu bar, Quick Apply, a dialog in an `Area` of its own) starts from the root values, whose
/// words are English, and has to come through here.
pub(crate) fn in_app_env<R>(ui: &mut egui::Ui, lang: &str, body: impl FnOnce(&mut egui::Ui) -> R) -> R {
    use craft_ui_widgets::runtime::env::{Direction, WordsOverride, with_env};
    let direction = if crate::i18n::is_rtl(lang) { Direction::Rtl } else { Direction::Ltr };
    let words = words(lang);
    with_env(
        ui,
        |env| {
            env.direction = Some(direction);
            env.words = Some(WordsOverride::Replace(words));
        },
        body,
    )
}

/// The name of the button that steps the field `label` up or down, in the words `ui` shows.
pub(crate) fn step_name(ui: &egui::Ui, up: bool, label: &str) -> String {
    use craft_ui_widgets::runtime::env::{Env, Word};
    let english = if up { "Increase {field}" } else { "Decrease {field}" };
    Env::of(ui).words.get(Word::plain(english)).replace("{field}", label)
}

/// [`in_app_env`] as the body of a panel or an area: `Panel::show(ui, app_env(lang, |ui| …))`.
pub(crate) fn app_env<R>(lang: &str, body: impl FnOnce(&mut egui::Ui) -> R) -> impl FnOnce(&mut egui::Ui) -> R {
    move |ui| in_app_env(ui, lang, body)
}

/// The foreground area of a dialog: it only gives the dialog a parent `Ui`, in the app's words and direction (the dialog mounts
/// a layer of its own).
pub(crate) fn dialog_area<R>(ctx: &egui::Context, lang: &str, id: egui::Id, body: impl FnOnce(&mut egui::Ui) -> R) -> egui::InnerResponse<R> {
    egui::Area::new(id).order(egui::Order::Foreground).show(ctx, app_env(lang, body))
}
