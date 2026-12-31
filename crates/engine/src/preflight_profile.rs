//! Preflight profiles (preset kind `preflight`): which rules a preflight runs, whether each one
//! reports errors or warnings, and the rules' limits.
//!
//! [`RULES`] is the one table of rules: their categories, the issue kinds they report, their
//! defaults and their parameters with ranges. The profile file, `preflight.rules`, the Profile
//! Editor and the checks (`cmd::preflight`) all read it.

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value, json};

use crate::Session;
use crate::presets::{PresetKind, Source};

/// The built-in profile that applies when nothing else does.
pub const BASIC: &str = "[Basic]";
/// The built-in profile for documents that go to a printer.
pub const PRINT_READY: &str = "[Print Ready]";

/// A page side's bounds in a size list, in points: `file.new`'s limits.
const SIDE: (f64, f64) = (1.0, 15552.0);
/// The most page sizes a profile lists: every page is compared with each.
const MAX_SIZES: usize = 200;

/// Whether an issue counts as an error or as a warning.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Severity {
    Error,
    Warning,
}

impl Severity {
    pub fn id(self) -> &'static str {
        match self {
            Severity::Error => "error",
            Severity::Warning => "warning",
        }
    }

    fn from_id(id: &str) -> Option<Self> {
        [Severity::Error, Severity::Warning].into_iter().find(|s| s.id() == id)
    }
}

/// The objects of a profile file that hold the rules.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    Links,
    Color,
    Images,
    Objects,
    Text,
    Document,
}

impl Category {
    pub const ALL: [Category; 6] = [Category::Links, Category::Color, Category::Images, Category::Objects, Category::Text, Category::Document];

    pub fn id(self) -> &'static str {
        match self {
            Category::Links => "links",
            Category::Color => "color",
            Category::Images => "images",
            Category::Objects => "objects",
            Category::Text => "text",
            Category::Document => "document",
        }
    }
}

/// The categories as the Profile Editor and issue lists group them, with their labels.
pub const GROUPS: [(&str, &[Category]); 5] = [
    ("Links", &[Category::Links]),
    ("Color", &[Category::Color]),
    ("Images and Objects", &[Category::Images, Category::Objects]),
    ("Text", &[Category::Text]),
    ("Document", &[Category::Document]),
];

/// A preflight rule: a row of [`RULES`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Rule {
    MissingLinks,
    ModifiedLinks,
    RgbSwatches,
    WhiteOverprint,
    BlendSpace,
    DuplicateSpots,
    InkLimit,
    Registration,
    LowResolution,
    HighResolution,
    LayerOverrides,
    StrokeWeight,
    MissingFonts,
    Overset,
    MissingGlyphs,
    EmptyFrames,
    Hyphenation,
    Typography,
    CrossReferences,
    PageSize,
    PageCount,
    BlankPages,
    Bleed,
    Slug,
}

/// What a rule is and what a profile that doesn't mention it does with it.
#[derive(Debug)]
pub struct RuleDef {
    pub rule: Rule,
    pub category: Category,
    /// The rule's key in its category.
    pub id: &'static str,
    /// English, for the Profile Editor.
    pub label: &'static str,
    /// The `kind`s of the issues it reports.
    pub kinds: &'static [&'static str],
    pub on: bool,
    pub severity: Severity,
    /// Checked while the document is edited; other rules run only in an explicit check
    /// (`preflight.run`).
    pub live: bool,
    pub params: &'static [ParamDef],
}

#[derive(Debug)]
pub struct ParamDef {
    pub id: &'static str,
    /// English, for the Profile Editor.
    pub label: &'static str,
    /// `ppi`, `pt`, `%`, or empty.
    pub unit: &'static str,
    pub kind: ParamKind,
}

#[derive(Debug)]
pub enum ParamKind {
    /// A number from `min` to `max`.
    Number { default: f64, min: f64, max: f64 },
    /// A whole number from `min` to `max`. Without a default it may be left out: no limit.
    Count { default: Option<u32>, min: u32, max: u32 },
    /// One of the options (id, English label); the first is the default.
    Choice { options: &'static [(&'static str, &'static str)] },
    /// A list of page sizes, empty by default.
    Sizes,
}

/// A page size in points.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Size {
    pub width: f64,
    pub height: f64,
}

/// A parameter's value, of its [`ParamKind`].
#[derive(Clone, Debug, PartialEq)]
pub enum ParamValue {
    Number(f64),
    Count(Option<u32>),
    Choice(&'static str),
    Sizes(Vec<Size>),
}

const fn row(rule: Rule, category: Category, id: &'static str, label: &'static str, kinds: &'static [&'static str]) -> RuleDef {
    RuleDef { rule, category, id, label, kinds, on: true, severity: Severity::Warning, live: true, params: &[] }
}

impl RuleDef {
    const fn error(self) -> Self {
        RuleDef { severity: Severity::Error, ..self }
    }
    const fn off(self) -> Self {
        RuleDef { on: false, ..self }
    }
    const fn explicit(self) -> Self {
        RuleDef { live: false, ..self }
    }
    const fn with(self, params: &'static [ParamDef]) -> Self {
        RuleDef { params, ..self }
    }
}

const fn number(id: &'static str, label: &'static str, unit: &'static str, default: f64, min: f64, max: f64) -> ParamDef {
    ParamDef { id, label, unit, kind: ParamKind::Number { default, min, max } }
}

/// Every rule, by category.
pub static RULES: [RuleDef; 24] = [
    row(Rule::MissingLinks, Category::Links, "missing", "Missing links", &["missingLink"]).error(),
    row(Rule::ModifiedLinks, Category::Links, "modified", "Modified links", &["modifiedLink"]),
    row(Rule::RgbSwatches, Category::Color, "rgbSwatches", "RGB swatches in a print document", &["rgbColor"]),
    row(Rule::WhiteOverprint, Category::Color, "whiteOverprint", "White or [Paper] set to overprint", &["whiteOverprint"]),
    row(Rule::BlendSpace, Category::Color, "blendSpace", "Transparency blend space", &["blendSpace"]).error().off().with(&[ParamDef {
        id: "require",
        label: "Required",
        unit: "",
        kind: ParamKind::Choice { options: &[("cmyk", "CMYK"), ("rgb", "RGB")] },
    }]),
    row(Rule::DuplicateSpots, Category::Color, "duplicateSpots", "Duplicate spot inks", &["duplicateSpot"]).off(),
    row(Rule::InkLimit, Category::Color, "inkLimit", "Total ink over a limit", &["inkLimit"])
        .off()
        .explicit()
        .with(&[number("percent", "Limit", "%", 300.0, 0.0, 1000.0)]),
    row(Rule::Registration, Category::Color, "registration", "[Registration] in use", &["registrationUsed"]).off().with(&[number(
        "strokeAllowedUpTo",
        "Strokes allowed up to",
        "pt",
        0.0,
        0.0,
        100.0,
    )]),
    row(Rule::LowResolution, Category::Images, "lowResolution", "Low image resolution", &["lowResolution"])
        .with(&[number(MIN_PPI, "Minimum", "ppi", 150.0, 1.0, 2400.0)]),
    row(Rule::HighResolution, Category::Images, "highResolution", "High image resolution", &["highResolution"])
        .off()
        .with(&[number(MAX_PPI, "Maximum", "ppi", 1200.0, 1.0, 9600.0)]),
    row(Rule::LayerOverrides, Category::Images, "layerOverrides", "Graphic layer visibility changes", &["unsupportedGraphicLayers"]),
    row(Rule::StrokeWeight, Category::Objects, "strokeWeight", "Thin strokes", &["thinStroke"])
        .off()
        .with(&[number("minPt", "Minimum", "pt", 0.25, 0.001, 100.0)]),
    row(Rule::MissingFonts, Category::Text, "missingFonts", "Missing fonts", &["missingFont", "missingFontStyle"]).error(),
    row(Rule::Overset, Category::Text, "overset", "Overset text", &["overset", UNPLACED_STORY]).error(),
    row(Rule::MissingGlyphs, Category::Text, "missingGlyphs", "Missing glyphs", &["missingGlyphs"]).error(),
    row(Rule::EmptyFrames, Category::Text, "emptyFrames", "Empty text frames", &["emptyText"]),
    row(Rule::Hyphenation, Category::Text, "hyphenation", "Hyphenation not available", &["hyphenationUnavailable"]),
    row(Rule::Typography, Category::Text, "typography", "Typography output can't reproduce", &["unsupportedTypography", "rubyKentenExport"]),
    row(Rule::CrossReferences, Category::Text, "crossReferences", "Unresolved cross-references", &["unresolvedCrossRef"]).error().off(),
    row(Rule::PageSize, Category::Document, "pageSize", "Page size", &["pageSize"]).error().off().with(&[
        ParamDef { id: "sizes", label: "Allowed sizes", unit: "pt", kind: ParamKind::Sizes },
        number("tolerance", "Tolerance", "pt", 0.5, 0.0, 10.0),
        ParamDef {
            id: "orientation",
            label: "Orientation",
            unit: "",
            kind: ParamKind::Choice { options: &[("any", "Any"), ("portrait", "Portrait"), ("landscape", "Landscape")] },
        },
    ]),
    row(Rule::PageCount, Category::Document, "pageCount", "Page count", &["pageCount"]).error().off().with(&[
        ParamDef { id: "min", label: "Minimum", unit: "", kind: ParamKind::Count { default: Some(1), min: 1, max: 9999 } },
        ParamDef { id: "max", label: "Maximum", unit: "", kind: ParamKind::Count { default: None, min: 1, max: 9999 } },
        ParamDef { id: "parity", label: "Pages", unit: "", kind: ParamKind::Choice { options: &[("any", "Any"), ("even", "Even"), ("odd", "Odd")] } },
    ]),
    row(Rule::BlankPages, Category::Document, "blankPages", "Blank pages", &["blankPage"]).off(),
    row(Rule::Bleed, Category::Document, "bleed", "Bleed", &["bleed"]).error().off().with(&[number("minPt", "Minimum", "pt", 9.0, 0.0, 720.0)]),
    row(Rule::Slug, Category::Document, "slug", "Slug", &["slug"]).off().with(&[number("minPt", "Minimum", "pt", 0.0, 0.0, 720.0)]),
];

/// The `overset` rule's kind that stays a warning whatever the rule's severity: text that was
/// never placed is not text a reader misses.
pub const UNPLACED_STORY: &str = "unplacedStory";
const MIN_PPI: &str = "minPpi";
const MAX_PPI: &str = "maxPpi";

impl Rule {
    /// The rule's row of [`RULES`].
    pub fn def(self) -> &'static RuleDef {
        RULES.iter().find(|d| d.rule == self).unwrap_or(&RULES[0])
    }

    /// The rule `id` of category `category`, as profile files name them.
    pub fn from_ids(category: &str, id: &str) -> Option<Rule> {
        RULES.iter().find(|d| d.category.id() == category && d.id == id).map(|d| d.rule)
    }
}

impl ParamKind {
    pub fn default_value(&self) -> ParamValue {
        match self {
            ParamKind::Number { default, .. } => ParamValue::Number(*default),
            ParamKind::Count { default, .. } => ParamValue::Count(*default),
            ParamKind::Choice { options } => ParamValue::Choice(options.first().map_or("", |o| o.0)),
            ParamKind::Sizes => ParamValue::Sizes(Vec::new()),
        }
    }

    /// `v` as a value of this parameter, in its range; the error says what it must be.
    fn read(&self, v: &Value) -> Result<ParamValue, String> {
        let finite = |v: &Value| v.as_f64().filter(|n| n.is_finite());
        match self {
            ParamKind::Number { .. } => finite(v).map(|n| self.clamped(ParamValue::Number(n))).ok_or_else(|| "must be a number".into()),
            ParamKind::Count { default: None, .. } if v.is_null() => Ok(ParamValue::Count(None)),
            ParamKind::Count { .. } => {
                let whole = finite(v).filter(|n| n.fract() == 0.0).ok_or("must be a whole number")?;
                // The cast saturates; the clamp then puts it in the range.
                Ok(self.clamped(ParamValue::Count(Some(whole as u32))))
            }
            ParamKind::Choice { options } => {
                let found = v.as_str().and_then(|s| options.iter().find(|o| o.0 == s));
                found.map(|o| ParamValue::Choice(o.0)).ok_or_else(|| {
                    let ids: Vec<&str> = options.iter().map(|o| o.0).collect();
                    format!("must be one of {}", ids.join(", "))
                })
            }
            ParamKind::Sizes => {
                let sizes: Vec<Size> = serde_json::from_value(v.clone()).map_err(|_| "must be a list of {width, height}")?;
                if sizes.len() > MAX_SIZES {
                    return Err(format!("lists more than {MAX_SIZES} sizes"));
                }
                if sizes.iter().any(|s| !(s.width.is_finite() && s.height.is_finite())) {
                    return Err("must be a list of {width, height}".into());
                }
                Ok(self.clamped(ParamValue::Sizes(sizes)))
            }
        }
    }

    /// `v` within the parameter's range.
    fn clamped(&self, v: ParamValue) -> ParamValue {
        match (self, v) {
            (ParamKind::Number { default, min, max }, ParamValue::Number(n)) => {
                ParamValue::Number(if n.is_finite() { n.clamp(*min, *max) } else { *default })
            }
            (ParamKind::Count { min, max, .. }, ParamValue::Count(n)) => ParamValue::Count(n.map(|n| n.clamp(*min, *max))),
            (ParamKind::Sizes, ParamValue::Sizes(sizes)) => {
                let side = |v: f64| if v.is_finite() { v.clamp(SIDE.0, SIDE.1) } else { SIDE.0 };
                ParamValue::Sizes(sizes.into_iter().map(|s| Size { width: side(s.width), height: side(s.height) }).collect())
            }
            (_, v) => v,
        }
    }
}

impl ParamValue {
    /// The value as profile files hold it; `None` for a limit that is not set. Whole numbers are
    /// written without a fraction.
    fn to_json(&self) -> Option<Value> {
        match self {
            ParamValue::Number(n) => Some(number_json(*n)),
            ParamValue::Count(n) => n.map(|n| json!(n)),
            ParamValue::Choice(id) => Some(json!(id)),
            ParamValue::Sizes(sizes) => {
                Some(sizes.iter().map(|s| json!({"width": number_json(s.width), "height": number_json(s.height)})).collect::<Vec<_>>().into())
            }
        }
    }
}

fn number_json(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() < 1e9 { json!(n as i64) } else { json!(n) }
}

/// A rule as a profile sets it. `params` are in the order of [`RuleDef::params`].
#[derive(Clone, Debug, PartialEq)]
struct Setting {
    on: bool,
    severity: Severity,
    params: Vec<ParamValue>,
}

impl Setting {
    fn default_of(def: &RuleDef) -> Self {
        Setting { on: def.on, severity: def.severity, params: def.params.iter().map(|p| p.kind.default_value()).collect() }
    }

    /// `v`, the object a profile file holds for rule `def`: keys it leaves out take the defaults,
    /// keys the rule doesn't have are ignored.
    fn read(def: &RuleDef, v: &Value) -> Result<Self, String> {
        let at = format!("{}.{}", def.category.id(), def.id);
        let map = v.as_object().ok_or_else(|| format!("`{at}` must be an object"))?;
        let mut out = Setting::default_of(def);
        if let Some(on) = map.get("on") {
            out.on = on.as_bool().ok_or_else(|| format!("`{at}.on` must be true or false"))?;
        }
        if let Some(severity) = map.get("severity") {
            out.severity = severity.as_str().and_then(Severity::from_id).ok_or_else(|| format!("`{at}.severity` must be error or warning"))?;
        }
        for (p, slot) in def.params.iter().zip(&mut out.params) {
            if let Some(v) = map.get(p.id) {
                *slot = p.kind.read(v).map_err(|why| format!("`{at}.{}` {why}", p.id))?;
            }
        }
        Ok(out)
    }

    fn to_json(&self, def: &RuleDef) -> Value {
        let mut map = Map::new();
        map.insert("on".into(), json!(self.on));
        map.insert("severity".into(), json!(self.severity.id()));
        for (p, v) in def.params.iter().zip(&self.params) {
            if let Some(v) = v.to_json() {
                map.insert(p.id.into(), v);
            }
        }
        Value::Object(map)
    }
}

/// A preflight profile. As JSON: `description`, and an object per category with its rules by id,
/// each `{on, severity, …parameters}`.
#[derive(Clone, Debug, PartialEq)]
pub struct PreflightProfile {
    pub description: String,
    /// Every rule of [`RULES`].
    rules: BTreeMap<Rule, Setting>,
}

impl Default for PreflightProfile {
    /// `[Basic]`: the table's defaults.
    fn default() -> Self {
        PreflightProfile { description: String::new(), rules: RULES.iter().map(|d| (d.rule, Setting::default_of(d))).collect() }
    }
}

impl PreflightProfile {
    pub fn on(&self, rule: Rule) -> bool {
        self.rules.get(&rule).is_some_and(|r| r.on)
    }

    pub fn severity(&self, rule: Rule) -> Severity {
        self.rules.get(&rule).map_or(rule.def().severity, |r| r.severity)
    }

    /// The value of parameter `id` of `rule`: its default when the rule has no such parameter set.
    fn param(&self, rule: Rule, id: &str) -> Option<&ParamValue> {
        let at = rule.def().params.iter().position(|p| p.id == id)?;
        self.rules.get(&rule)?.params.get(at)
    }

    /// A number parameter (0 for one the rule doesn't have).
    pub fn number(&self, rule: Rule, id: &str) -> f64 {
        if let Some(ParamValue::Number(n)) = self.param(rule, id) { *n } else { 0.0 }
    }

    /// A whole-number parameter; `None` when it sets no limit.
    pub fn count(&self, rule: Rule, id: &str) -> Option<u32> {
        if let Some(ParamValue::Count(n)) = self.param(rule, id) { *n } else { None }
    }

    /// A choice parameter's option id.
    pub fn choice(&self, rule: Rule, id: &str) -> &'static str {
        if let Some(ParamValue::Choice(o)) = self.param(rule, id) { o } else { "" }
    }

    /// A size list parameter.
    pub fn sizes(&self, rule: Rule, id: &str) -> &[Size] {
        if let Some(ParamValue::Sizes(s)) = self.param(rule, id) { s } else { &[] }
    }

    pub fn set_on(&mut self, rule: Rule, on: bool) {
        if let Some(r) = self.rules.get_mut(&rule) {
            r.on = on;
        }
    }

    pub fn set_severity(&mut self, rule: Rule, severity: Severity) {
        if let Some(r) = self.rules.get_mut(&rule) {
            r.severity = severity;
        }
    }

    /// Sets number parameter `id` of `rule`, clamped to its range.
    pub fn set_number(&mut self, rule: Rule, id: &str, n: f64) {
        self.override_number(rule, id, n);
        self.normalise();
    }

    /// Sets number parameter `id` of `rule` to `n` as it is, also beyond its range: for one check, not for a
    /// profile that is kept.
    pub fn override_number(&mut self, rule: Rule, id: &str, n: f64) {
        let Some(at) = rule.def().params.iter().position(|p| p.id == id) else { return };
        if let Some(slot @ ParamValue::Number(_)) = self.rules.get_mut(&rule).and_then(|r| r.params.get_mut(at)) {
            *slot = ParamValue::Number(n);
        }
    }

    /// How many rules are on, of how many.
    pub fn rules_on(&self) -> (usize, usize) {
        (self.rules.values().filter(|r| r.on).count(), self.rules.len())
    }

    /// Puts every parameter in its range and the limits that belong together in order: the
    /// highest resolution allowed is not below the lowest while both are checked, nor the page
    /// count's maximum below its minimum.
    fn normalise(&mut self) {
        for (rule, setting) in &mut self.rules {
            for (p, v) in rule.def().params.iter().zip(&mut setting.params) {
                *v = p.kind.clamped(std::mem::replace(v, ParamValue::Count(None)));
            }
        }
        let both = self.on(Rule::LowResolution) && self.on(Rule::HighResolution);
        let lowest = if both { self.number(Rule::LowResolution, MIN_PPI) } else { 0.0 };
        if let Some(ParamValue::Number(highest)) = self.rules.get_mut(&Rule::HighResolution).and_then(|r| r.params.first_mut()) {
            *highest = highest.max(lowest);
        }
        let fewest = self.count(Rule::PageCount, "min");
        if let Some(ParamValue::Count(Some(most))) = self.rules.get_mut(&Rule::PageCount).and_then(|r| r.params.get_mut(1)) {
            *most = (*most).max(fewest.unwrap_or(1));
        }
    }

    /// The rules by category, as profile files hold them.
    pub fn rules_json(&self) -> Map<String, Value> {
        let mut out = Map::new();
        for category in Category::ALL {
            let rules = RULES.iter().filter(|d| d.category == category);
            let map: Map<String, Value> =
                rules.filter_map(|d| self.rules.get(&d.rule).map(|setting| (d.id.to_owned(), setting.to_json(d)))).collect();
            out.insert(category.id().into(), Value::Object(map));
        }
        out
    }

    fn from_json(v: &Value) -> Result<Self, String> {
        let map = v.as_object().ok_or("a preflight profile must be an object")?;
        let mut out = Self::default();
        if let Some(description) = map.get("description") {
            description.as_str().ok_or("`description` must be text")?.clone_into(&mut out.description);
        }
        for category in Category::ALL {
            let Some(rules) = map.get(category.id()) else { continue };
            let rules = rules.as_object().ok_or_else(|| format!("`{}` must be an object", category.id()))?;
            for def in RULES.iter().filter(|d| d.category == category) {
                if let Some(v) = rules.get(def.id) {
                    out.rules.insert(def.rule, Setting::read(def, v)?);
                }
            }
        }
        out.normalise();
        Ok(out)
    }
}

impl Serialize for PreflightProfile {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = self.rules_json();
        if !self.description.is_empty() {
            map.insert("description".into(), json!(self.description));
        }
        map.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for PreflightProfile {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::from_json(&Value::deserialize(deserializer)?).map_err(serde::de::Error::custom)
    }
}

impl PresetKind for PreflightProfile {
    const ID: &'static str = "preflight";
    const LABEL: &'static str = "Preflight Profiles";
    const MAX_USER: usize = 200;
    const TRAVELS: bool = true;
    const ONE_IN_DOCUMENT: bool = true;

    fn builtins() -> Vec<(String, Self)> {
        let mut print = Self::default();
        print.set_number(Rule::LowResolution, MIN_PPI, 300.0);
        print.set_number(Rule::HighResolution, MAX_PPI, 2400.0);
        for rule in [Rule::HighResolution, Rule::DuplicateSpots, Rule::Registration, Rule::Bleed, Rule::BlendSpace] {
            print.set_on(rule, true);
        }
        vec![(BASIC.to_owned(), Self::default()), (PRINT_READY.to_owned(), print)]
    }

    fn check(&mut self) -> Result<(), String> {
        self.normalise();
        Ok(())
    }

    fn moved(s: &mut Session, source: Source, from: &str, to: Option<&str>) {
        crate::cmd::preflight::moved(s, source, from, to);
    }

    fn summary(&self) -> Vec<(&'static str, String)> {
        let (on, all) = self.rules_on();
        let mut out = vec![("Rules", format!("{on} of {all} rules on"))];
        if self.on(Rule::LowResolution) {
            out.push(("Low image resolution", format!("images below {} ppi", self.number(Rule::LowResolution, MIN_PPI))));
        }
        if !self.description.is_empty() {
            out.push(("Description", self.description.clone()));
        }
        out
    }
}

/// [`RULES`] as `preflight.rules` answers it.
pub fn rules_table() -> Value {
    let param = |p: &ParamDef| {
        let mut v = json!({"id": p.id, "label": p.label});
        if !p.unit.is_empty() {
            v["unit"] = json!(p.unit);
        }
        match &p.kind {
            ParamKind::Number { min, max, .. } => {
                v["type"] = json!("number");
                v["min"] = number_json(*min);
                v["max"] = number_json(*max);
            }
            ParamKind::Count { min, max, .. } => {
                v["type"] = json!("integer");
                v["min"] = json!(min);
                v["max"] = json!(max);
            }
            ParamKind::Choice { options } => {
                v["type"] = json!("choice");
                v["options"] = options.iter().map(|o| json!(o.0)).collect::<Vec<_>>().into();
            }
            ParamKind::Sizes => v["type"] = json!("sizes"),
        }
        v["default"] = p.kind.default_value().to_json().unwrap_or(Value::Null);
        v
    };
    let rule = |d: &RuleDef| {
        json!({
            "id": d.id, "category": d.category.id(), "label": d.label, "kinds": d.kinds, "on": d.on, "severity": d.severity.id(),
            "live": d.live, "params": d.params.iter().map(param).collect::<Vec<_>>(),
        })
    };
    RULES.iter().map(rule).collect::<Vec<_>>().into()
}
