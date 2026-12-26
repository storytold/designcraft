//! Colour management: working spaces, RGB ↔ CMYK ↔ Lab conversions with rendering intents,
//! gamut checks and soft-proof transforms.
//!
//! * **ICC profiles** go through `craft-cms`: the built-in RGB working spaces (sRGB, Adobe RGB
//!   (1998) compatible, Display P3, ProPhoto RGB), the default CMYK space [`COATED_FOGRA39`],
//!   and any `.icc` the user loads. Display output is sRGB; CMYK is shown relative colorimetric
//!   with the settings' black point compensation, as placed CMYK images are.
//! * **Other CMYK spaces:** [`GENERIC_CMYK`] is our own documented parametric press model
//!   ([`generic`]); [`DEVICE_CMYK`] is the old profile-free formula (kept for exact legacy numbers).
//! * The **working settings** (Edit → Color Settings, [`working`]) are process-wide. A document's
//!   own profiles and intents ([`DocProfiles`]) apply on top of them: [`for_document`] is that
//!   document's context, and the **active** context ([`active`]) is the one of the document
//!   shown, which [`crate::Color::to_rgb`] uses. Code that needs deterministic numbers builds its
//!   own [`Cms`] with [`Cms::new`].

pub mod generic;
pub mod icc;
pub mod icc_out;
pub mod lab;

use std::borrow::Cow;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, RwLock};

use serde::{Deserialize, Serialize};

pub use generic::GenericCmyk;
pub use icc::IccProfile;
pub use lab::{Lab, delta_e76, delta_e2000};

use crate::Color;

pub const SRGB: &str = "sRGB IEC61966-2.1";
pub const ADOBE_RGB: &str = "Adobe RGB (1998) compatible";
pub const DISPLAY_P3: &str = "Display P3";
pub const PROPHOTO_RGB: &str = "ProPhoto RGB";
/// craft-cms's coated offset profile fitted to the FOGRA39 characterisation data: the default
/// CMYK working space.
pub const COATED_FOGRA39: &str = craft_cms::builtin::COATED_FOGRA39_DESCRIPTION;
/// Our parametric press model (see [`generic`]). Not an Adobe/ECI profile.
pub const GENERIC_CMYK: &str = "DesignCraft Generic CMYK (SWOP-like)";
/// Profile-free CMYK (`rgb = (1−c)(1−k)` …): uncalibrated, kept for legacy numbers.
pub const DEVICE_CMYK: &str = "Device CMYK (uncalibrated)";

/// ΔE2000 above which a colour counts as out of the CMYK gamut (the gamut warning).
pub const GAMUT_THRESHOLD: f32 = 2.0;

/// ICC rendering intent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Intent {
    Perceptual,
    #[default]
    RelativeColorimetric,
    Saturation,
    AbsoluteColorimetric,
}

impl Intent {
    pub const ALL: [Intent; 4] = [Intent::Perceptual, Intent::RelativeColorimetric, Intent::Saturation, Intent::AbsoluteColorimetric];
    /// Parse `perceptual`, `relative`/`relativeColorimetric`, `saturation`, `absolute`/`absoluteColorimetric`.
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s.to_ascii_lowercase().replace([' ', '_', '-'], "").as_str() {
            "perceptual" => Intent::Perceptual,
            "relative" | "relativecolorimetric" => Intent::RelativeColorimetric,
            "saturation" => Intent::Saturation,
            "absolute" | "absolutecolorimetric" => Intent::AbsoluteColorimetric,
            _ => return None,
        })
    }
    pub fn id(&self) -> &'static str {
        match self {
            Intent::Perceptual => "perceptual",
            Intent::RelativeColorimetric => "relative",
            Intent::Saturation => "saturation",
            Intent::AbsoluteColorimetric => "absolute",
        }
    }
    pub fn label(&self) -> &'static str {
        match self {
            Intent::Perceptual => "Perceptual",
            Intent::RelativeColorimetric => "Relative Colorimetric",
            Intent::Saturation => "Saturation",
            Intent::AbsoluteColorimetric => "Absolute Colorimetric",
        }
    }
}

impl From<Intent> for craft_cms::Intent {
    fn from(i: Intent) -> Self {
        match i {
            Intent::Perceptual => craft_cms::Intent::Perceptual,
            Intent::RelativeColorimetric => craft_cms::Intent::RelativeColorimetric,
            Intent::Saturation => craft_cms::Intent::Saturation,
            Intent::AbsoluteColorimetric => craft_cms::Intent::AbsoluteColorimetric,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProfileKind {
    Rgb,
    Cmyk,
    Gray,
}

/// A profile the user can pick.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProfileInfo {
    pub name: String,
    pub kind: ProfileKind,
    pub builtin: bool,
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum CmsError {
    #[error("unknown colour profile: {0}")]
    UnknownProfile(String),
    #[error("invalid ICC profile: {0}")]
    BadProfile(String),
    #[error("unsupported: {0}")]
    Unsupported(String),
    #[error("cannot read profile: {0}")]
    Io(String),
}

/// Edit → Color Settings.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ColorSettings {
    /// RGB working space.
    pub rgb: String,
    /// CMYK working space.
    pub cmyk: String,
    /// Conversion intent (Convert to CMYK, document colour mode); a document's solid colour intent.
    pub intent: Intent,
    /// Black-point compensation.
    pub bpc: bool,
    /// Colour management on. Off: sRGB and Device CMYK, profiles and document tags ignored.
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub rgb_policy: Policy,
    #[serde(default)]
    pub cmyk_policy: Policy,
    /// Ask when a document opened carries other profiles than the working spaces.
    #[serde(default)]
    pub ask_open_mismatch: bool,
    /// Ask when pasted content carries other profiles than the target document.
    #[serde(default)]
    pub ask_paste_mismatch: bool,
    /// Ask when a document opened carries no profile.
    #[serde(default)]
    pub ask_open_missing: bool,
    /// A document's default image intent; `None` uses `intent`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_intent: Option<Intent>,
    /// A document's after-blending intent; `None` uses `intent`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blend_intent: Option<Intent>,
}

fn yes() -> bool {
    true
}

impl Default for ColorSettings {
    fn default() -> Self {
        Self {
            rgb: SRGB.into(),
            cmyk: COATED_FOGRA39.into(),
            intent: Intent::RelativeColorimetric,
            bpc: true,
            enabled: true,
            rgb_policy: Policy::PreserveEmbedded,
            cmyk_policy: Policy::PreserveEmbedded,
            ask_open_mismatch: false,
            ask_paste_mismatch: false,
            ask_open_missing: false,
            image_intent: None,
            blend_intent: None,
        }
    }
}

impl ColorSettings {
    /// These settings with each working space that isn't available (a profile that is no longer
    /// loaded, a name from another version) replaced by the default one: for saved settings.
    pub fn with_known_profiles(&self) -> Self {
        let d = Self::default();
        Self {
            rgb: if rgb_space(&self.rgb).is_ok() { self.rgb.clone() } else { d.rgb },
            cmyk: if cmyk_space(&self.cmyk).is_ok() { self.cmyk.clone() } else { d.cmyk },
            ..self.clone()
        }
    }

    /// These settings with the policies and Ask switches at their defaults: only what decides
    /// how colours convert and display. The active and per-document contexts hold this part, so
    /// a policy change doesn't count as a colour change; policies are read from [`working`].
    pub fn conversion_only(&self) -> Self {
        let d = Self::default();
        Self {
            rgb_policy: d.rgb_policy,
            cmyk_policy: d.cmyk_policy,
            ask_open_mismatch: d.ask_open_mismatch,
            ask_paste_mismatch: d.ask_paste_mismatch,
            ask_open_missing: d.ask_open_missing,
            ..self.clone()
        }
    }

    /// Intent for raster images (placed images, image conversion).
    pub fn image_intent(&self) -> Intent {
        self.image_intent.unwrap_or(self.intent)
    }

    /// Intent for the CMYK blend space (colours after transparency blending).
    pub fn blend_intent(&self) -> Intent {
        self.blend_intent.unwrap_or(self.intent)
    }

    /// The settings a document with tags `d` uses under these (working) settings, and the tag
    /// names that could not be resolved (the working space stands in for each).
    pub fn for_document(&self, d: &DocProfiles) -> (ColorSettings, Vec<String>) {
        if !self.enabled {
            return (ColorSettings { rgb: SRGB.into(), cmyk: DEVICE_CMYK.into(), ..self.clone() }, Vec::new());
        }
        let mut missing = Vec::new();
        let mut pick = |tag: &Option<DocProfile>, working: &str, resolves: fn(&str) -> bool| match tag {
            Some(t) if resolves(&t.name) => t.name.clone(),
            Some(t) => {
                missing.push(t.name.clone());
                working.to_string()
            }
            None => working.to_string(),
        };
        let rgb = pick(&d.rgb, &self.rgb, |n| rgb_space(n).is_ok());
        let cmyk = pick(&d.cmyk, &self.cmyk, |n| cmyk_space(n).is_ok());
        let settings = ColorSettings {
            rgb,
            cmyk,
            intent: d.solid_intent.unwrap_or(self.intent),
            image_intent: d.image_intent.or(self.image_intent),
            blend_intent: d.blend_intent.or(self.blend_intent),
            ..self.clone()
        };
        (settings, missing)
    }
}

/// Colour management policy for one colour model: what happens to content whose profile differs
/// from the working space (on open, paste and place).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Policy {
    /// Drop the content's profile; numbers stay.
    #[serde(rename = "off")]
    Off,
    /// Keep the content's profile.
    #[default]
    #[serde(rename = "preserve")]
    PreserveEmbedded,
    /// CMYK only: drop the profile and keep the numbers, also for placed images.
    #[serde(rename = "preserveNumbers")]
    PreserveNumbers,
    /// Convert the content's colours into the working space.
    #[serde(rename = "convert")]
    Convert,
}

impl Policy {
    pub const ALL: [Policy; 4] = [Policy::Off, Policy::PreserveEmbedded, Policy::PreserveNumbers, Policy::Convert];
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.id() == s)
    }
    pub fn id(&self) -> &'static str {
        match self {
            Policy::Off => "off",
            Policy::PreserveEmbedded => "preserve",
            Policy::PreserveNumbers => "preserveNumbers",
            Policy::Convert => "convert",
        }
    }
    pub fn label(&self) -> &'static str {
        match self {
            Policy::Off => "Off",
            Policy::PreserveEmbedded => "Preserve Embedded Profiles",
            Policy::PreserveNumbers => "Preserve Numbers (Ignore Linked Profiles)",
            Policy::Convert => "Convert to Working Space",
        }
    }
}

/// One profile a document is tagged with.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocProfile {
    pub name: String,
    /// The document asset (its `AssetId` number) holding the profile's ICC bytes, for a profile
    /// that is not built in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset: Option<u64>,
}

/// A document's own colour profiles and intents (Edit › Assign Profiles). `None` follows the
/// working settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocProfiles {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rgb: Option<DocProfile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cmyk: Option<DocProfile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub solid_intent: Option<Intent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_intent: Option<Intent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blend_intent: Option<Intent>,
}

impl DocProfiles {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// English labels of the fields in which `a` and `b` differ (preflight, book checks).
pub fn differences(a: &ColorSettings, b: &ColorSettings) -> Vec<&'static str> {
    // Exhaustive, so a new field needs a label here.
    let ColorSettings {
        rgb,
        cmyk,
        intent,
        bpc,
        enabled,
        rgb_policy,
        cmyk_policy,
        ask_open_mismatch,
        ask_paste_mismatch,
        ask_open_missing,
        image_intent,
        blend_intent,
    } = b;
    [
        (a.enabled != *enabled, "Colour management"),
        (a.rgb != *rgb, "RGB working space"),
        (a.cmyk != *cmyk, "CMYK working space"),
        (a.rgb_policy != *rgb_policy, "RGB policy"),
        (a.cmyk_policy != *cmyk_policy, "CMYK policy"),
        (a.ask_open_mismatch != *ask_open_mismatch, "Profile mismatches: ask when opening"),
        (a.ask_paste_mismatch != *ask_paste_mismatch, "Profile mismatches: ask when pasting"),
        (a.ask_open_missing != *ask_open_missing, "Missing profiles: ask when opening"),
        (a.intent != *intent, "Intent"),
        (a.image_intent != *image_intent, "Default image intent"),
        (a.blend_intent != *blend_intent, "After-blending intent"),
        (a.bpc != *bpc, "Black point compensation"),
    ]
    .into_iter()
    .filter_map(|(differs, label)| differs.then_some(label))
    .collect()
}

/// A PDF/X output intent: the destination profile and the condition it names.
#[derive(Clone, Debug)]
pub struct OutputIntent {
    pub icc: Cow<'static, [u8]>,
    /// `OutputConditionIdentifier`: a registered characterisation, or `Custom`.
    pub identifier: Cow<'static, str>,
    /// `OutputCondition` / `Info`: the profile's name.
    pub condition: String,
}

/// Registered characterisation reference names whose spelling in a profile description is the
/// registry's own: <https://registry.color.org/cmyk-registry/>. FOGRA's data sets run past the
/// registry -- FOGRA59, the one `eciCMYK v2` names, is not registered -- so a plausible-looking
/// number is not a registered name and `FOGRA999` never was one.
///
/// The registry's names that contain spaces (`CGATS TR 001`, `APTEC Coated CardBoard`) are not
/// looked for: finding a spaced name inside a free-form description is a different problem, and
/// not finding one costs only `Custom`, which is what PDF/X asks for when the condition is not
/// registered.
const REGISTERED: &[&str] = &[
    "FOGRA27",
    "FOGRA28",
    "FOGRA29",
    "FOGRA30",
    "FOGRA31",
    "FOGRA32",
    "FOGRA33",
    "FOGRA34",
    "FOGRA35",
    "FOGRA36",
    "FOGRA37",
    "FOGRA38",
    "FOGRA39",
    "FOGRA40",
    "FOGRA41",
    "FOGRA42",
    "FOGRA43",
    "FOGRA44",
    "FOGRA45",
    "FOGRA46",
    "FOGRA47",
    "FOGRA48",
    "FOGRA49",
    "FOGRA50",
    "FOGRA51",
    "FOGRA52",
    "FOGRA53",
    "FOGRA54",
    "IFRA26",
    "JCN2002",
    "JCW2003",
    "JC200103",
    "JC200104",
    "JCS2011",
    "EUROSB104",
    "EUROSB204",
    "APTEC_CTV_3",
    "APTEC_CTV_4",
    "APTEC_CTV_5",
    "APTEC_CTV_6",
    "APTEC_CTV_7",
    "APTEC_CTV_8",
];

/// The CGATS.21-2 reference printing conditions, CRPC1 to CRPC7.
const CRPCS: usize = 7;

/// The registered characterisation identifier a profile names in its own description, spelled as
/// the ICC registry spells it.
///
/// A print provider's preflight matches on the registered name, so `Custom` is only right when
/// the profile names no registered characterisation: `PSOuncoated_v3_FOGRA52` is FOGRA52 and
/// saying `Custom` for it loses the one field the provider reads (#1475). Nothing is guessed from
/// a profile's other properties -- the identifier has to be in the description, which is where
/// these profiles put it -- and nothing is emitted that the registry does not list, under the
/// spelling the registry uses (noted in review).
pub fn registered_identifier(description: &str) -> Option<String> {
    // `to_ascii_uppercase` keeps every byte's position, so an offset into `upper` is an offset
    // into `description` as well. Reading the name from a `Vec<char>` indexed by a byte offset
    // went wrong as soon as anything before it was multi-byte -- "Coated (R) FOGRA39" gave
    // FOGRA9 (review of #1475).
    let upper: String = description.to_ascii_uppercase();
    // `name`, somewhere in the description and not inside a longer word. The boundary after it
    // counts as much as the one before: "FOGRA52extra" names no registered condition, and
    // answering FOGRA52 for it put a PDF/X identifier on a profile that never claimed one.
    let names = |name: &str| {
        let bytes = upper.as_bytes();
        let mut from = 0;
        while let Some(at) = upper.get(from..).and_then(|s| s.find(name)).map(|i| i + from) {
            from = at + name.len();
            let before_is_word = at > 0 && bytes.get(at - 1).is_some_and(|b| b.is_ascii_alphanumeric());
            let after_is_word = bytes.get(from).is_some_and(|b| b.is_ascii_alphanumeric());
            if !before_is_word && !after_is_word {
                return true;
            }
        }
        false
    };
    if let Some(name) = REGISTERED.iter().find(|name| names(name)) {
        return Some((*name).to_string());
    }
    // The registry spells these `CGATS21-2-CRPCn`; profile descriptions also write
    // `CGATS21_CRPCn`. The spelling found is mapped to the registered one rather than emitted as
    // it stands, which a preflight check for the registered name would not match (noted in
    // review).
    (1..=CRPCS).map(|n| format!("CGATS21-2-CRPC{n}")).find(|registered| {
        [registered.replace("21-2-", "21_"), registered.replace('-', "_"), registered.replace("21-2-", "21-"), registered.clone()]
            .iter()
            .any(|s| names(s))
    })
}

/// Target colour model for [`Cms::convert`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Model {
    Rgb,
    Cmyk,
    Gray,
}

#[derive(Clone)]
enum CmykSpace {
    Generic(Arc<GenericCmyk>),
    Device,
    Icc(Arc<IccProfile>),
}

#[derive(Clone)]
enum RgbSpace {
    Srgb,
    Icc(Arc<IccProfile>),
}

/// The built-in Coated FOGRA39 space; `None` only if craft-cms can't use its own profile.
fn fogra39() -> Option<Arc<IccProfile>> {
    static P: OnceLock<Option<Arc<IccProfile>>> = OnceLock::new();
    P.get_or_init(|| icc::coated_fogra39().map(Arc::new)).clone()
}

fn generic() -> Arc<GenericCmyk> {
    static G: OnceLock<Arc<GenericCmyk>> = OnceLock::new();
    G.get_or_init(|| Arc::new(GenericCmyk::new(generic::swop_like()))).clone()
}

static USER: RwLock<Vec<Arc<IccProfile>>> = RwLock::new(Vec::new());

fn builtin_rgb_cache(name: &str) -> Option<Arc<IccProfile>> {
    static CACHE: Mutex<Vec<Arc<IccProfile>>> = Mutex::new(Vec::new());
    let mut c = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(p) = c.iter().find(|p| p.name == name) {
        return Some(p.clone());
    }
    let p = Arc::new(icc::builtin_rgb(name)?);
    c.push(p.clone());
    Some(p)
}

fn user_profile(name: &str) -> Option<Arc<IccProfile>> {
    USER.read().unwrap_or_else(PoisonError::into_inner).iter().find(|p| p.name == name).cloned()
}

/// The default CMYK space: Coated FOGRA39, or Generic CMYK should that profile be unusable.
fn default_cmyk() -> CmykSpace {
    fogra39().map_or_else(|| CmykSpace::Generic(generic()), CmykSpace::Icc)
}

fn cmyk_space(name: &str) -> Result<CmykSpace, CmsError> {
    match name {
        GENERIC_CMYK => Ok(CmykSpace::Generic(generic())),
        DEVICE_CMYK => Ok(CmykSpace::Device),
        COATED_FOGRA39 => Ok(default_cmyk()),
        _ => match user_profile(name) {
            Some(p) if p.kind == ProfileKind::Cmyk => Ok(CmykSpace::Icc(p)),
            Some(_) => Err(CmsError::Unsupported(format!("{name} is not a CMYK profile"))),
            // Names of the profiles the built-in stands in for (Coated FOGRA39 (ISO 12647-2:2004), ISO Coated v2 (ECI) …).
            None if craft_cms::Builtin::stand_in_for(name) == Some(craft_cms::Builtin::CoatedFogra39) => Ok(default_cmyk()),
            None => Err(CmsError::UnknownProfile(name.into())),
        },
    }
}

fn rgb_space(name: &str) -> Result<RgbSpace, CmsError> {
    if name == SRGB {
        return Ok(RgbSpace::Srgb);
    }
    if let Some(p) = builtin_rgb_cache(name) {
        return Ok(RgbSpace::Icc(p));
    }
    match user_profile(name) {
        Some(p) if p.kind == ProfileKind::Rgb => Ok(RgbSpace::Icc(p)),
        Some(_) => Err(CmsError::Unsupported(format!("{name} is not an RGB profile"))),
        None => Err(CmsError::UnknownProfile(name.into())),
    }
}

fn same_icc(a: &Arc<IccProfile>, b: &Arc<IccProfile>) -> bool {
    Arc::ptr_eq(a, b) || (a.profile().content_hash() == b.profile().content_hash() && a.profile().to_bytes() == b.profile().to_bytes())
}

fn same_rgb(a: &RgbSpace, b: &RgbSpace) -> bool {
    match (a, b) {
        (RgbSpace::Srgb, RgbSpace::Srgb) => true,
        (RgbSpace::Icc(a), RgbSpace::Icc(b)) => same_icc(a, b),
        _ => false,
    }
}

fn same_cmyk(a: &CmykSpace, b: &CmykSpace) -> bool {
    match (a, b) {
        (CmykSpace::Generic(_), CmykSpace::Generic(_)) | (CmykSpace::Device, CmykSpace::Device) => true,
        (CmykSpace::Icc(a), CmykSpace::Icc(b)) => same_icc(a, b),
        _ => false,
    }
}

/// Whether profile names `a` and `b` of `kind` resolve to the same profile: the same built-in
/// (a name the built-in stands in for equals it) or the same ICC bytes. `None` when either name
/// doesn't resolve to a profile of that kind; grey profiles are never working spaces, so `Gray`
/// is always `None`.
pub fn same_profile(kind: ProfileKind, a: &str, b: &str) -> Option<bool> {
    match kind {
        ProfileKind::Rgb => Some(same_rgb(&rgb_space(a).ok()?, &rgb_space(b).ok()?)),
        ProfileKind::Cmyk => Some(same_cmyk(&cmyk_space(a).ok()?, &cmyk_space(b).ok()?)),
        ProfileKind::Gray => None,
    }
}

/// The ICC profile named `name` (built in or loaded), for embedding or converting with it.
/// `None` for an unknown name, Device CMYK (it has no profile) and grey.
pub fn profile_icc(name: &str) -> Option<Arc<craft_cms::Profile>> {
    match rgb_space(name) {
        Ok(RgbSpace::Srgb) => return Some(Arc::new(craft_cms::Profile::clone(craft_cms::Builtin::Srgb.profile()))),
        Ok(RgbSpace::Icc(p)) => return Some(p.profile().clone()),
        Err(_) => {}
    }
    Cms::new(&ColorSettings { cmyk: name.into(), ..Default::default() }).ok()?.cmyk_icc_profile()
}

/// Every profile available (built-in first, then user-loaded).
pub fn profiles() -> Vec<ProfileInfo> {
    let mut v: Vec<ProfileInfo> = [SRGB, ADOBE_RGB, DISPLAY_P3, PROPHOTO_RGB]
        .iter()
        .map(|n| ProfileInfo { name: (*n).into(), kind: ProfileKind::Rgb, builtin: true })
        .chain([COATED_FOGRA39, GENERIC_CMYK, DEVICE_CMYK].iter().map(|n| ProfileInfo { name: (*n).into(), kind: ProfileKind::Cmyk, builtin: true }))
        .collect();
    for p in USER.read().unwrap_or_else(PoisonError::into_inner).iter() {
        v.push(ProfileInfo { name: p.name.clone(), kind: p.kind, builtin: false });
    }
    v
}

/// Register an ICC profile from bytes (named by its description unless `name` is given).
/// Re-registering a name replaces the old profile.
pub fn register_icc(bytes: &[u8], name: Option<String>) -> Result<ProfileInfo, CmsError> {
    let p = IccProfile::from_bytes(name, bytes)?;
    if p.kind == ProfileKind::Gray {
        return Err(CmsError::Unsupported("grayscale profiles can't be working spaces yet".into()));
    }
    if [SRGB, ADOBE_RGB, DISPLAY_P3, PROPHOTO_RGB, COATED_FOGRA39, GENERIC_CMYK, DEVICE_CMYK].contains(&p.name.as_str()) {
        return Err(CmsError::Unsupported(format!("{} clashes with a built-in profile name", p.name)));
    }
    if !p.usable() {
        return Err(CmsError::Unsupported(format!("{}: no usable transform to/from sRGB", p.name)));
    }
    let info = ProfileInfo { name: p.name.clone(), kind: p.kind, builtin: false };
    let mut u = USER.write().unwrap_or_else(PoisonError::into_inner);
    u.retain(|x| x.name != info.name);
    u.push(Arc::new(p));
    drop(u);
    clear_proof_cache();
    clear_document_cache();
    GENERATION.fetch_add(1, Ordering::Relaxed);
    Ok(info)
}

/// A colour-management context: resolved working spaces plus conversion settings.
#[derive(Clone)]
pub struct Cms {
    settings: ColorSettings,
    rgb: RgbSpace,
    cmyk: CmykSpace,
}

impl std::fmt::Debug for Cms {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Cms").field("settings", &self.settings).finish()
    }
}

impl Default for Cms {
    fn default() -> Self {
        Self { settings: ColorSettings::default(), rgb: RgbSpace::Srgb, cmyk: default_cmyk() }
    }
}

impl Cms {
    pub fn new(settings: &ColorSettings) -> Result<Self, CmsError> {
        Ok(Self { settings: settings.clone(), rgb: rgb_space(&settings.rgb)?, cmyk: cmyk_space(&settings.cmyk)? })
    }
    pub fn settings(&self) -> &ColorSettings {
        &self.settings
    }
    pub fn rgb_is_srgb(&self) -> bool {
        matches!(self.rgb, RgbSpace::Srgb)
    }

    /// The working CMYK space as an ICC profile, for converting CMYK pixels in bulk. `None` for
    /// Device CMYK, which has no profile (the `(1−c)(1−k)` formula).
    pub fn cmyk_icc_profile(&self) -> Option<Arc<craft_cms::Profile>> {
        match &self.cmyk {
            CmykSpace::Generic(_) => {
                static P: OnceLock<Option<Arc<craft_cms::Profile>>> = OnceLock::new();
                P.get_or_init(|| match icc_out::generic_cmyk_profile() {
                    Ok(p) => Some(Arc::new(p.clone())),
                    Err(e) => {
                        log::error!("Generic CMYK ICC profile unavailable: {e}");
                        None
                    }
                })
                .clone()
            }
            CmykSpace::Device => None,
            CmykSpace::Icc(p) => Some(p.profile().clone()),
        }
    }

    /// The PDF/X output intent for the working CMYK space. Device CMYK has no profile and is
    /// described by the Generic CMYK one.
    pub fn output_intent(&self) -> Result<OutputIntent, CmsError> {
        Ok(match &self.cmyk {
            CmykSpace::Icc(p) if p.name == COATED_FOGRA39 => OutputIntent {
                icc: Cow::Borrowed(craft_cms::builtin::COATED_FOGRA39_ICC),
                identifier: "FOGRA39".into(),
                condition: COATED_FOGRA39.into(),
            },
            // The identifier comes from the profile's own embedded description, not from
            // `p.name`: `register_icc` lets the caller name a profile what it likes, so reading
            // the name let a caller put a registered PDF/X identifier on an unrelated profile --
            // the identifier is a claim about the file's bytes. `p.name` stays the condition,
            // which is the human-facing description (noted in review).
            CmykSpace::Icc(p) => OutputIntent {
                icc: Cow::Owned(p.profile().to_bytes().to_vec()),
                identifier: registered_identifier(p.profile().description.trim_matches('\0').trim()).map_or(Cow::Borrowed("Custom"), Cow::Owned),
                condition: p.name.clone(),
            },
            CmykSpace::Generic(_) | CmykSpace::Device => {
                OutputIntent { icc: Cow::Borrowed(icc_out::generic_cmyk_icc()?), identifier: "Custom".into(), condition: GENERIC_CMYK.into() }
            }
        })
    }

    /// Working RGB → display sRGB.
    pub fn rgb_to_srgb(&self, rgb: [f32; 3]) -> [f32; 3] {
        match &self.rgb {
            RgbSpace::Srgb => rgb,
            RgbSpace::Icc(p) => p.to_srgb(&rgb, Intent::RelativeColorimetric, false).unwrap_or(rgb),
        }
    }
    /// Display sRGB → working RGB.
    pub fn srgb_to_rgb(&self, srgb: [f32; 3]) -> [f32; 3] {
        match &self.rgb {
            RgbSpace::Srgb => srgb,
            RgbSpace::Icc(p) => match p.from_srgb(srgb, Intent::RelativeColorimetric, false).as_deref() {
                Some(&[r, g, b]) => [r, g, b],
                _ => srgb,
            },
        }
    }

    /// `absolute` simulates the paper colour (absolute colorimetric, no black point
    /// compensation); otherwise relative colorimetric with `bpc`.
    fn cmyk_to_srgb_in(space: &CmykSpace, cmyk: [f32; 4], absolute: bool, bpc: bool) -> [f32; 3] {
        let cmyk = cmyk.map(|v| v.clamp(0.0, 1.0));
        match space {
            CmykSpace::Generic(g) => g.to_srgb(cmyk, absolute),
            CmykSpace::Device => naive_cmyk_to_rgb(cmyk),
            CmykSpace::Icc(p) => {
                let (i, bpc) = if absolute { (Intent::AbsoluteColorimetric, false) } else { (Intent::RelativeColorimetric, bpc) };
                p.to_srgb(&cmyk, i, bpc).unwrap_or_else(|| naive_cmyk_to_rgb(cmyk))
            }
        }
    }

    fn srgb_to_cmyk_in(space: &CmykSpace, srgb: [f32; 3], intent: Intent, bpc: bool) -> [f32; 4] {
        match space {
            CmykSpace::Generic(g) => g.from_srgb(srgb, intent, bpc),
            CmykSpace::Device => naive_rgb_to_cmyk(srgb),
            CmykSpace::Icc(p) => cmyk4(p.from_srgb(srgb, intent, bpc)).unwrap_or_else(|| naive_rgb_to_cmyk(srgb)),
        }
    }

    /// CMYK in the working space → display sRGB (`absolute` simulates the paper colour).
    pub fn cmyk_to_srgb(&self, cmyk: [f32; 4], absolute: bool) -> [f32; 3] {
        Self::cmyk_to_srgb_in(&self.cmyk, cmyk, absolute, self.settings.bpc)
    }
    /// Display sRGB → working CMYK with `intent`.
    pub fn srgb_to_cmyk(&self, srgb: [f32; 3], intent: Intent) -> [f32; 4] {
        Self::srgb_to_cmyk_in(&self.cmyk, srgb, intent, self.settings.bpc)
    }
    /// Media-relative Lab of a working-space CMYK colour.
    pub fn cmyk_to_lab(&self, cmyk: [f32; 4]) -> Lab {
        let cmyk = cmyk.map(|v| v.clamp(0.0, 1.0));
        match &self.cmyk {
            CmykSpace::Generic(g) => g.to_lab_rel(cmyk),
            CmykSpace::Icc(p) => p.to_lab(&cmyk).unwrap_or_else(|| lab::srgb_to_lab(naive_cmyk_to_rgb(cmyk))),
            CmykSpace::Device => lab::srgb_to_lab(self.cmyk_to_srgb(cmyk, false)),
        }
    }
    /// Lab → working CMYK with `intent`.
    pub fn lab_to_cmyk(&self, l: Lab, intent: Intent) -> [f32; 4] {
        match &self.cmyk {
            CmykSpace::Generic(g) => g.from_lab(l, intent, self.settings.bpc),
            CmykSpace::Icc(p) => cmyk4(p.from_lab(l, intent, self.settings.bpc)).unwrap_or_else(|| self.srgb_to_cmyk(lab::lab_to_srgb(l), intent)),
            CmykSpace::Device => self.srgb_to_cmyk(lab::lab_to_srgb(l), intent),
        }
    }

    /// Display sRGB of any colour.
    pub fn display_rgb(&self, c: &Color) -> [f32; 3] {
        match *c {
            Color::Rgb { r, g, b } => self.rgb_to_srgb([r, g, b]),
            Color::Cmyk { c, m, y, k } => self.cmyk_to_srgb([c, m, y, k], false),
            Color::Gray { k } => [1.0 - k.clamp(0.0, 1.0); 3],
        }
    }

    /// CIE Lab (D50) of any colour.
    pub fn lab(&self, c: &Color) -> Lab {
        match *c {
            Color::Cmyk { c, m, y, k } => self.cmyk_to_lab([c, m, y, k]),
            _ => lab::srgb_to_lab(self.display_rgb(c)),
        }
    }

    /// Ink values of any colour in the working CMYK space (CMYK passes through; grey is K only).
    pub fn to_cmyk(&self, c: &Color, intent: Intent) -> [f32; 4] {
        match *c {
            Color::Cmyk { c, m, y, k } => [c, m, y, k],
            Color::Gray { k } => [0.0, 0.0, 0.0, k],
            Color::Rgb { .. } => self.srgb_to_cmyk(self.display_rgb(c), intent),
        }
    }

    /// Convert `c` into `model` (a colour already in `model` is returned unchanged).
    pub fn convert(&self, c: &Color, model: Model, intent: Intent) -> Color {
        match (c, model) {
            (Color::Rgb { .. }, Model::Rgb) | (Color::Cmyk { .. }, Model::Cmyk) | (Color::Gray { .. }, Model::Gray) => *c,
            (_, Model::Cmyk) => {
                let [c, m, y, k] = self.to_cmyk(c, intent);
                Color::Cmyk { c, m, y, k }
            }
            (_, Model::Rgb) => {
                let [r, g, b] = self.srgb_to_rgb(self.display_rgb(c));
                Color::Rgb { r, g, b }
            }
            (_, Model::Gray) => {
                // Neutral with the same L* (grey ink percentage is 1 − lightness on screen).
                let l = self.lab(c).l;
                let v = lab::xyz_to_srgb(lab::lab_to_xyz(Lab::new(l, 0.0, 0.0)))[1];
                Color::Gray { k: (1.0 - v).clamp(0.0, 1.0) }
            }
        }
    }

    /// Colour from Lab (in the working RGB space).
    pub fn from_lab(&self, l: Lab) -> Color {
        let [r, g, b] = self.srgb_to_rgb(lab::lab_to_srgb(l));
        Color::Rgb { r, g, b }
    }

    /// How far (ΔE2000) the best CMYK reproduction of `c` is from `c` (0 for CMYK/grey colours).
    pub fn gamut_error(&self, c: &Color) -> f32 {
        match c {
            Color::Rgb { .. } => {
                let srgb = self.display_rgb(c);
                let src = lab::srgb_to_lab(srgb);
                match &self.cmyk {
                    CmykSpace::Generic(g) => g.gamut_error(src),
                    CmykSpace::Device => 0.0,
                    // The colour sent to the press (relative colorimetric, clipped) and measured back.
                    CmykSpace::Icc(p) => match p.from_srgb(srgb, Intent::RelativeColorimetric, false).and_then(|cmyk| p.to_lab(&cmyk)) {
                        Some(back) => delta_e2000(src, back),
                        None => 0.0,
                    },
                }
            }
            _ => 0.0,
        }
    }

    /// Gamut warning: can this colour be printed in the working CMYK space?
    pub fn out_of_gamut(&self, c: &Color) -> bool {
        self.gamut_error(c) > GAMUT_THRESHOLD
    }

    /// Soft-proof one display sRGB colour.
    pub fn proof_srgb(&self, srgb: [f32; 3], proof: &ProofSetup) -> [f32; 3] {
        let srgb = srgb.map(|v| v.clamp(0.0, 1.0));
        match &proof.target {
            ProofTarget::Srgb | ProofTarget::MonitorRgb => srgb,
            ProofTarget::LegacyMacRgb => srgb.map(|v| lab::linear_to_srgb(v.powf(1.8))),
            ProofTarget::Protanopia => simulate_cvd(srgb, &PROTANOPIA),
            ProofTarget::Deuteranopia => simulate_cvd(srgb, &DEUTERANOPIA),
            ProofTarget::WorkingCmyk => {
                let cmyk = self.srgb_to_cmyk(srgb, proof.intent);
                self.cmyk_to_srgb(cmyk, proof.simulate_paper)
            }
            ProofTarget::Cmyk(name) => match cmyk_space(name) {
                Ok(sp) => {
                    let cmyk = Self::srgb_to_cmyk_in(&sp, srgb, proof.intent, self.settings.bpc);
                    Self::cmyk_to_srgb_in(&sp, cmyk, proof.simulate_paper, self.settings.bpc)
                }
                Err(_) => srgb,
            },
        }
    }

    /// Display sRGB of CMYK inks in the proof's CMYK space (the working space for RGB targets).
    pub fn proof_cmyk_to_srgb(&self, cmyk: [f32; 4], proof: &ProofSetup) -> [f32; 3] {
        match &proof.target {
            ProofTarget::Cmyk(name) => match cmyk_space(name) {
                Ok(sp) => Self::cmyk_to_srgb_in(&sp, cmyk, proof.simulate_paper, self.settings.bpc),
                Err(_) => self.cmyk_to_srgb(cmyk, proof.simulate_paper),
            },
            _ => self.cmyk_to_srgb(cmyk, proof.simulate_paper),
        }
    }

    /// `c`, a colour in `src`'s spaces, in this context's spaces with the same colour model (an
    /// RGB colour stays RGB, CMYK stays CMYK, grey is unchanged). Identical spaces return `c`.
    pub fn convert_from(&self, src: &Cms, c: &Color, intent: Intent) -> Color {
        let opts = craft_cms::TransformOptions { intent: intent.into(), bpc: self.settings.bpc, precise_float: true };
        match *c {
            Color::Gray { .. } => *c,
            Color::Rgb { r, g, b } => {
                if same_rgb(&src.rgb, &self.rgb) {
                    return *c;
                }
                let rgb = [r, g, b];
                let [r, g, b] = through_icc(rgb_icc(&src.rgb), rgb_icc(&self.rgb), &rgb, opts)
                    .and_then(|v| <[f32; 3]>::try_from(v).ok())
                    .unwrap_or_else(|| self.srgb_to_rgb(src.rgb_to_srgb(rgb)));
                Color::Rgb { r, g, b }
            }
            Color::Cmyk { c: cy, m, y, k } => {
                if same_cmyk(&src.cmyk, &self.cmyk) {
                    return *c;
                }
                let cmyk = [cy, m, y, k];
                let icc = match (&src.cmyk, &self.cmyk) {
                    (CmykSpace::Icc(a), CmykSpace::Icc(b)) => through_icc(a.profile(), b.profile(), &cmyk, opts).and_then(|v| cmyk4(Some(v))),
                    _ => None,
                };
                let [c, m, y, k] = icc.unwrap_or_else(|| self.lab_to_cmyk(src.cmyk_to_lab(cmyk), intent));
                Color::Cmyk { c, m, y, k }
            }
        }
    }

    /// A cached 3-D lookup table implementing [`Cms::proof_srgb`] for 8-bit pixels.
    pub fn proof_lut(&self, proof: &ProofSetup) -> Arc<ProofLut> {
        let key = format!("{:?}|{:?}|{:?}|{}", self.settings, proof.target, proof.intent, proof.simulate_paper);
        let mut cache = PROOF_CACHE.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, l)) = cache.iter().find(|(k, _)| *k == key) {
            return l.clone();
        }
        let lut = Arc::new(ProofLut::build(|rgb| self.proof_srgb(rgb, proof)));
        if cache.len() >= 8 {
            cache.remove(0);
        }
        cache.push((key, lut.clone()));
        lut
    }
}

fn rgb_icc(space: &RgbSpace) -> &craft_cms::Profile {
    match space {
        RgbSpace::Srgb => craft_cms::Builtin::Srgb.profile(),
        RgbSpace::Icc(p) => p.profile(),
    }
}

/// One colour through the cached transform `src` → `dst`; `None` when it can't be built or
/// evaluated, or gives a value that isn't finite. Outputs are clamped to 0..1.
fn through_icc(src: &craft_cms::Profile, dst: &craft_cms::Profile, v: &[f32], opts: craft_cms::TransformOptions) -> Option<Vec<f32>> {
    let x = craft_cms::cached(src, dst, opts).ok()?;
    if x.inputs() != v.len() {
        return None;
    }
    let input: Vec<f32> = v.iter().map(|v| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 }).collect();
    let mut out = vec![0.0f32; x.outputs()];
    x.eval(&input, &mut out).ok()?;
    out.iter().all(|o| o.is_finite()).then(|| out.into_iter().map(|o| o.clamp(0.0, 1.0)).collect())
}

static PROOF_CACHE: Mutex<Vec<(String, Arc<ProofLut>)>> = Mutex::new(Vec::new());

fn clear_proof_cache() {
    PROOF_CACHE.lock().unwrap_or_else(PoisonError::into_inner).clear();
}

fn cmyk4(v: Option<Vec<f32>>) -> Option<[f32; 4]> {
    match v?.as_slice() {
        &[c, m, y, k] => Some([c, m, y, k]),
        _ => None,
    }
}

pub(crate) fn naive_cmyk_to_rgb([c, m, y, k]: [f32; 4]) -> [f32; 3] {
    [(1.0 - c) * (1.0 - k), (1.0 - m) * (1.0 - k), (1.0 - y) * (1.0 - k)]
}

pub(crate) fn naive_rgb_to_cmyk([r, g, b]: [f32; 3]) -> [f32; 4] {
    let k = 1.0 - r.max(g).max(b);
    if k >= 1.0 {
        return [0.0, 0.0, 0.0, 1.0];
    }
    [(1.0 - r - k) / (1.0 - k), (1.0 - g - k) / (1.0 - k), (1.0 - b - k) / (1.0 - k), k]
}

// Machado, Oliveira & Fernandes (2009) dichromacy simulation matrices (severity 1.0, linear RGB).
const PROTANOPIA: [[f32; 3]; 3] = [[0.152_286, 1.052_583, -0.204_868], [0.114_503, 0.786_281, 0.099_216], [-0.003_882, -0.048_116, 1.051_998]];
const DEUTERANOPIA: [[f32; 3]; 3] = [[0.367_322, 0.860_646, -0.227_968], [0.280_085, 0.672_501, 0.047_413], [-0.011_820, 0.042_940, 0.968_881]];

fn simulate_cvd(srgb: [f32; 3], m: &[[f32; 3]; 3]) -> [f32; 3] {
    lab::mat_mul(m, lab::srgb_linear(srgb)).map(|v| lab::linear_to_srgb(v.clamp(0.0, 1.0)))
}

/// View → Proof Setup target.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "profile", rename_all = "camelCase")]
pub enum ProofTarget {
    /// Working CMYK.
    #[default]
    WorkingCmyk,
    /// A specific CMYK profile (Customize…).
    Cmyk(String),
    /// Legacy Macintosh RGB (Gamma 1.8).
    LegacyMacRgb,
    /// Internet Standard RGB (sRGB).
    Srgb,
    /// Monitor RGB (no simulation).
    MonitorRgb,
    /// Colour blindness — protanopia type.
    Protanopia,
    /// Colour blindness — deuteranopia type.
    Deuteranopia,
}

impl ProofTarget {
    pub fn parse(s: &str) -> Option<Self> {
        if let Some(p) = s.strip_prefix("cmyk:") {
            return Some(ProofTarget::Cmyk(p.to_string()));
        }
        Some(match s {
            "workingCmyk" | "cmyk" => ProofTarget::WorkingCmyk,
            "legacyMacRgb" | "macRgb" => ProofTarget::LegacyMacRgb,
            "srgb" | "sRGB" => ProofTarget::Srgb,
            "monitorRgb" | "monitor" => ProofTarget::MonitorRgb,
            "protanopia" => ProofTarget::Protanopia,
            "deuteranopia" => ProofTarget::Deuteranopia,
            _ => return None,
        })
    }
    pub fn id(&self) -> String {
        match self {
            ProofTarget::WorkingCmyk => "workingCmyk".into(),
            ProofTarget::Cmyk(p) => format!("cmyk:{p}"),
            ProofTarget::LegacyMacRgb => "legacyMacRgb".into(),
            ProofTarget::Srgb => "srgb".into(),
            ProofTarget::MonitorRgb => "monitorRgb".into(),
            ProofTarget::Protanopia => "protanopia".into(),
            ProofTarget::Deuteranopia => "deuteranopia".into(),
        }
    }
    /// Whether the target simulates a CMYK press (separations make sense).
    pub fn is_cmyk(&self) -> bool {
        matches!(self, ProofTarget::WorkingCmyk | ProofTarget::Cmyk(_))
    }
}

/// View → Proof Setup / Proof Colors / Separations Preview state for rendering.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProofSetup {
    pub target: ProofTarget,
    pub intent: Intent,
    /// Simulate Paper Color (absolute colorimetric display of the press).
    #[serde(default)]
    pub simulate_paper: bool,
    /// Separations Preview: names of the visible plates ("Cyan", "Magenta", "Yellow", "Black",
    /// spot swatch names). `None` = normal composite proof.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub separations: Option<Vec<String>>,
}

/// Process plate names in order.
pub const PROCESS_PLATES: [&str; 4] = ["Cyan", "Magenta", "Yellow", "Black"];

const LUT_N: usize = 17;
/// Fixed-point scale of [`ProofLut`]'s integer nodes: 1.0 is `NODE_ONE`.
const NODE_ONE: i64 = 1 << 16;
/// Fixed-point scale of an interpolation weight along one axis.
const FRAC_ONE: i64 = 1 << 12;

/// A 17³ RGB → RGB lookup table with trilinear interpolation.
pub struct ProofLut {
    data: Vec<[f32; 3]>,
    /// `data` in fixed point, not clamped: the integer path clamps after interpolating, as
    /// [`ProofLut::apply8`] does. Bounded so the weighted sums fit an `i64`.
    fixed: Vec<[i32; 3]>,
    /// For each 8-bit channel value: the lower node of its cell and its weight towards the upper
    /// node, out of `FRAC_ONE`.
    cell: [(u8, u16); 256],
}

impl ProofLut {
    pub fn build(f: impl Fn([f32; 3]) -> [f32; 3]) -> Self {
        let n = LUT_N;
        let mut data = Vec::with_capacity(n * n * n);
        for r in 0..n {
            for g in 0..n {
                for b in 0..n {
                    let s = (n - 1) as f32;
                    data.push(f([r as f32 / s, g as f32 / s, b as f32 / s]));
                }
            }
        }
        let limit = (8 * NODE_ONE) as f64;
        let fixed = data.iter().map(|v| v.map(|c| (f64::from(c) * NODE_ONE as f64).round().clamp(-limit, limit) as i32)).collect();
        let cell = std::array::from_fn(|v| {
            // v / 255 on a grid of n - 1 cells: v × (n - 1) / 255, as index and remainder.
            let at = v * (n - 1);
            let i = (at / 255).min(n - 2);
            let rest = (at - i * 255) as i64;
            (i as u8, ((rest * FRAC_ONE + 127) / 255) as u16)
        });
        Self { data, fixed, cell }
    }
    pub fn apply(&self, rgb: [f32; 3]) -> [f32; 3] {
        let n = LUT_N;
        let s = (n - 1) as f32;
        let p = rgb.map(|v| v.clamp(0.0, 1.0) * s);
        let i = p.map(|v| (v.floor() as usize).min(n - 2));
        let t = [p[0] - i[0] as f32, p[1] - i[1] as f32, p[2] - i[2] as f32];
        let at = |r: usize, g: usize, b: usize| self.data[(r * n + g) * n + b];
        let mut out = [0.0f32; 3];
        for (dr, wr) in [(0, 1.0 - t[0]), (1, t[0])] {
            for (dg, wg) in [(0, 1.0 - t[1]), (1, t[1])] {
                for (db, wb) in [(0, 1.0 - t[2]), (1, t[2])] {
                    let w = wr * wg * wb;
                    if w == 0.0 {
                        continue;
                    }
                    let v = at(i[0] + dr, i[1] + dg, i[2] + db);
                    for c in 0..3 {
                        out[c] += w * v[c];
                    }
                }
            }
        }
        out
    }
    pub fn apply8(&self, rgb: [u8; 3]) -> [u8; 3] {
        self.apply(rgb.map(|v| v as f32 / 255.0)).map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
    }

    /// Proof premultiplied RGBA8 pixels in place: each pixel's straight colour through the
    /// table, alpha kept, fully transparent pixels left as they are. Matches [`Self::apply8`]
    /// within 1 per channel, in integer arithmetic, and looks a run of equal pixels up once.
    pub fn apply_premul(&self, pixels: &mut [u8]) {
        let mut last: Option<([u8; 4], [u8; 4])> = None;
        for px in pixels.as_chunks_mut::<4>().0 {
            let input = *px;
            let a = input[3];
            if a == 0 {
                continue;
            }
            if let Some((seen, out)) = last
                && seen == input
            {
                *px = out;
                continue;
            }
            let rgb = if a == 255 {
                [input[0], input[1], input[2]]
            } else {
                // Premultiplied → straight, rounded as the f32 path rounds.
                let k = 255.0 / f32::from(a);
                [input[0], input[1], input[2]].map(|v| (f32::from(v) * k).round().min(255.0) as u8)
            };
            let out = self.lookup8(rgb);
            for c in 0..3 {
                px[c] = ((u32::from(out[c]) * u32::from(a) + 127) / 255) as u8;
            }
            last = Some((input, *px));
        }
    }

    /// [`Self::apply8`] on the fixed-point nodes.
    fn lookup8(&self, rgb: [u8; 3]) -> [u8; 3] {
        let n = LUT_N;
        let [(ir, tr), (ig, tg), (ib, tb)] = rgb.map(|v| self.cell[usize::from(v)]);
        let (ir, ig, ib) = (usize::from(ir), usize::from(ig), usize::from(ib));
        let weights = |t: u16| [FRAC_ONE - i64::from(t), i64::from(t)];
        let (wr, wg, wb) = (weights(tr), weights(tg), weights(tb));
        let mut acc = [0i64; 3];
        for (dr, wr) in wr.into_iter().enumerate() {
            for (dg, wg) in wg.into_iter().enumerate() {
                let wrg = wr * wg;
                if wrg == 0 {
                    continue;
                }
                for (db, wb) in wb.into_iter().enumerate() {
                    let w = wrg * wb;
                    if w == 0 {
                        continue;
                    }
                    let v = self.fixed[((ir + dr) * n + ig + dg) * n + ib + db];
                    for c in 0..3 {
                        acc[c] += w * i64::from(v[c]);
                    }
                }
            }
        }
        // acc is the value × NODE_ONE × FRAC_ONE³: clamped as `apply8` clamps, to 8 bits rounded.
        let one = NODE_ONE * FRAC_ONE * FRAC_ONE * FRAC_ONE;
        acc.map(|v| ((v.clamp(0, one) * 255 + one / 2) / one) as u8)
    }
}

// ---------- the active (process-wide) settings ----------

static ACTIVE: RwLock<Option<Arc<Cms>>> = RwLock::new(None);
static RGB_IS_SRGB: AtomicBool = AtomicBool::new(true);
static CMYK_IS_DEVICE: AtomicBool = AtomicBool::new(false);
static GENERATION: AtomicU64 = AtomicU64::new(0);

/// A number that changes whenever the active settings change or a profile is registered: caches
/// of colour-converted pixels compare it to know when to convert again.
pub fn generation() -> u64 {
    GENERATION.load(Ordering::Relaxed)
}

/// The active colour-management context (Edit → Color Settings).
pub fn active() -> Arc<Cms> {
    if let Some(c) = ACTIVE.read().unwrap_or_else(PoisonError::into_inner).as_ref() {
        return c.clone();
    }
    let mut w = ACTIVE.write().unwrap_or_else(PoisonError::into_inner);
    w.get_or_insert_with(|| Arc::new(Cms::default())).clone()
}

pub fn active_settings() -> ColorSettings {
    active().settings.clone()
}

/// Replace the active settings (fails, leaving them unchanged, if a profile is unknown). They are
/// kept [`ColorSettings::conversion_only`].
pub fn set_active(settings: &ColorSettings) -> Result<(), CmsError> {
    let settings = &settings.conversion_only();
    let cms = Cms::new(settings)?;
    let changed = active().settings != *settings;
    RGB_IS_SRGB.store(cms.rgb_is_srgb(), Ordering::Relaxed);
    CMYK_IS_DEVICE.store(matches!(cms.cmyk, CmykSpace::Device), Ordering::Relaxed);
    *ACTIVE.write().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(cms));
    if changed {
        GENERATION.fetch_add(1, Ordering::Relaxed);
    }
    Ok(())
}

// ---------- the working settings and per-document contexts ----------

static WORKING: RwLock<Option<ColorSettings>> = RwLock::new(None);

/// The working settings (Edit › Color Settings); documents' tags apply on top of them
/// ([`ColorSettings::for_document`]). [`active`] is the context of the document shown.
pub fn working() -> ColorSettings {
    WORKING.read().unwrap_or_else(PoisonError::into_inner).clone().unwrap_or_default()
}

/// Replace the working settings (fails, leaving them unchanged, if a profile is unknown or the
/// RGB policy is Preserve Numbers).
pub fn set_working(settings: &ColorSettings) -> Result<(), CmsError> {
    if settings.rgb_policy == Policy::PreserveNumbers {
        return Err(CmsError::Unsupported("Preserve Numbers applies to CMYK only".into()));
    }
    Cms::new(settings)?;
    *WORKING.write().unwrap_or_else(PoisonError::into_inner) = Some(settings.clone());
    Ok(())
}

static DOCUMENT_CACHE: Mutex<Vec<(ColorSettings, Arc<Cms>)>> = Mutex::new(Vec::new());

fn clear_document_cache() {
    DOCUMENT_CACHE.lock().unwrap_or_else(PoisonError::into_inner).clear();
}

/// The context of a document tagged `d` under the working settings, for code that writes that
/// document (export, print) whichever document is shown.
pub fn for_document(d: &DocProfiles) -> Arc<Cms> {
    let settings = working().for_document(d).0.conversion_only();
    let mut cache = DOCUMENT_CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, c)) = cache.iter().find(|(k, _)| *k == settings) {
        return c.clone();
    }
    let cms = Arc::new(Cms::new(&settings).unwrap_or_else(|e| {
        log::warn!("document colour settings unusable ({e}); using the defaults");
        Cms::default()
    }));
    if cache.len() >= 8 {
        cache.remove(0);
    }
    cache.push((settings, cms.clone()));
    cms
}

/// Fast path for [`Color::to_rgb`]: RGB colours need no conversion while the working space is sRGB.
pub(crate) fn rgb_is_srgb() -> bool {
    RGB_IS_SRGB.load(Ordering::Relaxed)
}
pub(crate) fn cmyk_is_device() -> bool {
    CMYK_IS_DEVICE.load(Ordering::Relaxed)
}

#[cfg(test)]
mod tests;
