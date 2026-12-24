//! Colour management of documents: the effective colour context of the document shown
//! ([`Session::sync_color`]), the status lines about document profiles that aren't available,
//! and converting a document's colours from one context into another (Assign Profiles with
//! convert, the Convert policy).

use std::collections::HashSet;
use std::sync::{Mutex, MutexGuard, PoisonError};

use designcraft_color::cms::{self, Cms, ColorSettings, DocProfile, ProfileKind};
use designcraft_color::{Color, ColorType, SwatchValue, swatch};
use designcraft_doc::{AssetId, Document};

use crate::Session;

/// What a session remembers about document profiles.
#[derive(Debug, Default)]
pub(crate) struct ColorState {
    /// Documents (uid) whose profile asset named so was offered to the profile registry.
    registered: HashSet<(u64, String)>,
    /// Documents (uid) told about a profile that isn't available, by model (`rgb`, `cmyk`) and name.
    noticed: HashSet<(u64, &'static str, String)>,
    /// Status lines not taken yet ([`Session::take_profile_notices`]).
    notices: Vec<String>,
}

/// Which colour models [`convert_document_colors`] converts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Models {
    pub rgb: bool,
    pub cmyk: bool,
}

impl Models {
    pub const BOTH: Models = Models { rgb: true, cmyk: true };

    fn selects(self, c: &Color) -> bool {
        match c {
            Color::Rgb { .. } => self.rgb,
            Color::Cmyk { .. } => self.cmyk,
            Color::Gray { .. } => false,
        }
    }
}

/// Convert the process colours of `doc` whose model `models` selects from context `from` into
/// `to` (the solid colour intent of `to`), so they look the same in `to`; returns how many colour
/// values changed. Process swatches and the inline colours of gradient stops (plain ones, and
/// those of a process swatch) change; spot swatches, the special swatches and tints keep their
/// values (tints follow their base, and so do gradient stops that name one). A value-named swatch takes the name of its new value, its
/// users following, unless another swatch has that name. Placed images are not touched.
pub fn convert_document_colors(doc: &mut Document, from: &Cms, to: &Cms, models: Models) -> usize {
    let intent = to.settings().intent;
    let convert = |c: &Color| -> Option<Color> {
        if !models.selects(c) {
            return None;
        }
        let n = to.convert_from(from, c, intent);
        (n != *c).then_some(n)
    };
    let process: HashSet<String> = doc
        .swatches
        .iter()
        .filter(|w| !w.locked && matches!(w.value, SwatchValue::Color { color_type: ColorType::Process, .. }))
        .map(|w| w.name.clone())
        .collect();
    let mut changed = 0;
    let mut renames = Vec::new();
    for (i, w) in doc.swatches.iter_mut().enumerate() {
        match &mut w.value {
            SwatchValue::Color { color, color_type: ColorType::Process } if !w.locked => {
                if let Some(n) = convert(color) {
                    *color = n;
                    changed += 1;
                    if !w.named {
                        let name = swatch::value_name(n);
                        if name != w.name {
                            renames.push((i, name));
                        }
                    }
                }
            }
            SwatchValue::Gradient { gradient } => {
                for stop in &mut gradient.stops {
                    if stop.swatch.as_ref().is_none_or(|s| process.contains(s))
                        && let Some(n) = convert(&stop.color)
                    {
                        stop.color = n;
                        changed += 1;
                    }
                }
            }
            _ => {}
        }
    }
    for (i, name) in renames {
        if doc.swatches.iter().any(|w| w.name == name) {
            continue;
        }
        let old = std::mem::replace(&mut doc.swatches[i].name, name.clone());
        doc.rename_swatch_refs(&old, &name);
    }
    // Stops that name a tint take the tint of its converted base.
    doc.refresh_gradient_stops();
    changed
}

/// The working space name of `kind` in `settings`.
fn working_name(settings: &ColorSettings, kind: ProfileKind) -> &str {
    if kind == ProfileKind::Rgb { &settings.rgb } else { &settings.cmyk }
}

fn model_id(kind: ProfileKind) -> &'static str {
    match kind {
        ProfileKind::Rgb => "rgb",
        ProfileKind::Cmyk => "cmyk",
        ProfileKind::Gray => "gray",
    }
}

/// Whether the profile registry knows `name` (loaded, built in, or a name a built-in stands in for).
fn known(kind: ProfileKind, name: &str) -> bool {
    cms::same_profile(kind, name, name).is_some() || cms::profiles().iter().any(|p| p.name == name)
}

/// The document's tags with their model.
fn tags(doc: &Document) -> impl Iterator<Item = (ProfileKind, &DocProfile)> {
    [(ProfileKind::Rgb, &doc.color_profiles.rgb), (ProfileKind::Cmyk, &doc.color_profiles.cmyk)]
        .into_iter()
        .filter_map(|(k, t)| Some((k, t.as_ref()?)))
}

/// Offer the ICC bytes `doc` keeps for its tags to the profile registry, once per document and
/// name in this session and only for names it doesn't know. A failure leaves the name unresolved
/// (reported as missing).
pub(crate) fn register_assets(state: &mut ColorState, uid: u64, doc: &Document) {
    for (kind, tag) in tags(doc) {
        if tag.asset.is_some() && state.registered.insert((uid, tag.name.clone())) {
            register_tag(kind, tag, doc);
        }
    }
}

/// [`register_assets`] for a document no session record keeps (a copy being pasted, a Book
/// chapter read for export), tried each time → the tag names that still have no profile.
pub(crate) fn register_unrecorded(doc: &Document) -> Vec<String> {
    for (kind, tag) in tags(doc) {
        register_tag(kind, tag, doc);
    }
    cms::working().for_document(&doc.color_profiles).1
}

/// Register the ICC bytes `doc` keeps for `tag`, unless the registry knows its name.
fn register_tag(kind: ProfileKind, tag: &DocProfile, doc: &Document) {
    let Some(asset) = tag.asset else { return };
    if known(kind, &tag.name) {
        return;
    }
    let Some(a) = doc.assets.get(&AssetId(asset)).filter(|a| a.is_icc_profile()) else {
        log::warn!("profile {}: the document has no ICC data for it", tag.name);
        return;
    };
    let bytes = match a.data.load() {
        Ok(b) if b.len() <= designcraft_images::colour::MAX_ICC_BYTES => b,
        Ok(_) => {
            log::warn!("profile {}: its ICC data is too large", tag.name);
            return;
        }
        Err(e) => {
            log::warn!("profile {}: {e}", tag.name);
            return;
        }
    };
    if let Err(e) = cms::register_icc(&bytes, Some(tag.name.clone())) {
        log::warn!("profile {}: {e}", tag.name);
    }
}

/// [`Session::sync_color`].
pub(crate) fn sync(s: &mut Session) {
    let working = cms::working();
    let settings = match s.active() {
        // With colour management off, no document's settings are the same as an untagged one's.
        None => working.for_document(&Default::default()).0,
        Some(st) => {
            let (doc, uid) = (st.doc.clone(), st.uid);
            register_assets(&mut s.color, uid, &doc);
            let (settings, missing) = working.for_document(&doc.color_profiles);
            for (kind, tag) in tags(&doc) {
                if missing.contains(&tag.name) && s.color.noticed.insert((uid, model_id(kind), tag.name.clone())) {
                    s.color.notices.push(format!("Profile {} isn't available; using {}", tag.name, working_name(&working, kind)));
                }
            }
            settings
        }
    };
    // Policies and Ask switches don't change how colours display: a toggle of one keeps the
    // context (and every colour cache) as it is.
    let settings = settings.conversion_only();
    if cms::active_settings() != settings
        && let Err(e) = cms::set_active(&settings)
    {
        log::warn!("colour settings of the document shown: {e}");
    }
}

/// [`Session::take_profile_notices`].
pub(crate) fn take_notices(s: &mut Session) -> Vec<String> {
    std::mem::take(&mut s.color.notices)
}

/// Held by tests that change the process-wide colour settings (the working settings, or the
/// active context through a tagged document) or that read values converted through them: test
/// threads share the settings. Take it through [`lock_settings`], which also puts them back.
#[doc(hidden)]
pub static TEST_LOCK: Mutex<()> = Mutex::new(());

/// Holds [`TEST_LOCK`]; dropped (also by a panic), it restores the working and active settings
/// it found.
#[doc(hidden)]
pub struct SettingsLock {
    working: ColorSettings,
    active: ColorSettings,
    _lock: MutexGuard<'static, ()>,
}

/// Take [`TEST_LOCK`] and remember the settings to restore.
#[doc(hidden)]
pub fn lock_settings() -> SettingsLock {
    let lock = TEST_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    SettingsLock { working: cms::working(), active: cms::active_settings(), _lock: lock }
}

impl Drop for SettingsLock {
    fn drop(&mut self) {
        let _ = cms::set_working(&self.working);
        let _ = cms::set_active(&self.active);
    }
}
