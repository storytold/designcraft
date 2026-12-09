//! The CJK sections of Paragraph Style Options and Character Style Options, listed while Show CJK
//! Features is on ([`crate::cjk_features`]): Auto Tate-chu-yoko, Tate-chu-yoko, the four ruby
//! sections, Kenten, Kenten Color, Shatai, Japanese Composition, Grid and Warichu settings. They
//! edit `c.<attr>` and `p.<attr>` fields like the other sections, and OK applies them with the
//! dialog's style edit command. The Ruby dialog (Type › Ruby…) shows the four ruby sections over
//! the selected text and applies them with `type.ruby`.

use designcraft_doc::cjk::Kinsoku;
use designcraft_doc::cjk_settings::KentenKind;
use serde_json::{Value, json};

use super::{CharFields, Dialog};

struct Section {
    id: &'static str,
    label: &'static str,
    /// Absent from Character Style Options.
    para_only: bool,
    /// Listed after Export Tagging.
    after_export: bool,
}

const fn section(id: &'static str, label: &'static str, para_only: bool, after_export: bool) -> Section {
    Section { id, label, para_only, after_export }
}

/// In the order of the reference dialog.
const SECTIONS: &[Section] = &[
    section("cjk.autoTcy", "Auto Tate-chu-yoko Settings", true, false),
    section("cjk.tcy", "Tate-chu-yoko Settings", false, false),
    section("cjk.rubyPlacement", "Ruby Placement and Spacing", false, false),
    section("cjk.rubyFont", "Ruby Font and Size", false, false),
    section("cjk.rubyLonger", "Adjustment When Ruby Is Longer Than Parent", false, false),
    section("cjk.rubyColor", "Ruby Color", false, false),
    section("cjk.kenten", "Kenten Settings", false, false),
    section("cjk.kentenColor", "Kenten Color", false, false),
    section("cjk.shatai", "Shatai", false, false),
    section("cjk.composition", "Japanese Composition Settings", true, false),
    section("cjk.grid", "Grid Settings", true, false),
    section("cjk.warichu", "Warichu Settings", false, true),
];

/// The Ruby dialog's sections, the same panes as in the style dialogs.
pub(super) const RUBY_SECTIONS: &[(&str, &str)] = &[
    ("cjk.rubyPlacement", "Ruby Placement and Spacing"),
    ("cjk.rubyFont", "Ruby Font and Size"),
    ("cjk.rubyLonger", "Adjustment When Ruby Is Longer Than Parent"),
    ("cjk.rubyColor", "Ruby Color"),
];

/// The section list of a style options dialog: `base` with the CJK sections when `cjk` is on.
/// They go before Export Tagging, except Warichu Settings, which follows it; without Export
/// Tagging they all go last.
pub(super) fn sections<'a>(cjk: bool, para: bool, base: &[(&'a str, &'a str)]) -> Vec<(&'a str, &'a str)> {
    if !cjk {
        return base.to_vec();
    }
    let shown = move |after: bool| SECTIONS.iter().filter(move |s| (para || !s.para_only) && s.after_export == after).map(|s| (s.id, s.label));
    let mut out = Vec::with_capacity(base.len() + SECTIONS.len());
    let mut placed = false;
    for s in base {
        if s.0 == "export" && !placed {
            out.extend(shown(false));
            out.push(*s);
            out.extend(shown(true));
            placed = true;
        } else {
            out.push(*s);
        }
    }
    if !placed {
        out.extend(shown(false));
        out.extend(shown(true));
    }
    out
}

pub(super) fn is_section(id: &str) -> bool {
    SECTIONS.iter().any(|s| s.id == id)
}

/// The `type.ruby` parameters for the Ruby dialog's edits: the reading and every `c.ruby*`
/// field, in the command's units (percentages for scales and tints).
pub(super) fn ruby_params(d: &Dialog) -> Value {
    let mut p = serde_json::Map::new();
    p.insert("text".into(), json!(d.s("text")));
    // (attribute, parameter, factor from the model's unit to the parameter's)
    const MAP: &[(&str, &str, f64)] = &[
        ("rubyType", "type", 0.0),
        ("rubyAlignment", "alignment", 0.0),
        ("rubyPosition", "position", 0.0),
        ("rubyXOffset", "xOffset", 1.0),
        ("rubyYOffset", "yOffset", 1.0),
        ("rubyFont", "font", 0.0),
        ("rubyFontStyle", "fontStyle", 0.0),
        ("rubyFontSize", "size", 1.0),
        ("rubyXScale", "xScale", 100.0),
        ("rubyYScale", "yScale", 100.0),
        ("rubyOpenTypePro", "openTypePro", 0.0),
        ("rubyAutoTcyDigits", "autoTcyDigits", 1.0),
        ("rubyAutoTcyIncludeRoman", "autoTcyIncludeRoman", 0.0),
        ("rubyAutoTcyAutoScale", "autoTcyAutoScale", 0.0),
        ("rubyOverhangAmount", "overhang", 0.0),
        ("rubyParentSpacing", "parentSpacing", 0.0),
        ("rubyAutoAlign", "autoAlign", 0.0),
        ("rubyAutoScaling", "autoScaling", 0.0),
        ("rubyAdjustLeading", "adjustLeading", 0.0),
        ("rubyScalingMin", "scalingPercent", 100.0),
        ("rubyFill", "fill", 0.0),
        ("rubyStroke", "stroke", 0.0),
        ("rubyFillTint", "fillTint", 100.0),
        ("rubyStrokeTint", "strokeTint", 100.0),
        ("rubyStrokeWeight", "strokeWeight", 1.0),
        ("rubyOverprintFill", "overprintFill", 0.0),
        ("rubyOverprintStroke", "overprintStroke", 0.0),
    ];
    for (attr, param, factor) in MAP {
        let Some(v) = d.fields.get(&format!("c.{attr}")) else { continue };
        let v = match v.as_f64() {
            Some(x) if *factor != 0.0 => json!(x * factor),
            _ => v.clone(),
        };
        p.insert((*param).into(), v);
    }
    Value::Object(p)
}

/// Kenten Type picks: `None` switches kenten off (keeping the other settings), `Some(kind)`
/// switches them on with that kind. A preset stores its mark as the character too, as
/// `type.kenten` does.
pub(super) fn pick_kenten(d: &mut Dialog, cf: &CharFields, kind: Option<KentenKind>) {
    let Some(kind) = kind else {
        cf.set(d, "kenten", json!(false));
        return;
    };
    cf.set(d, "kenten", json!(true));
    cf.set(d, "kentenKind", json!(kind));
    if let Some(mark) = kind.mark() {
        cf.set(d, "kentenCharacter", json!(mark));
    }
}

/// The built-in kinsoku sets ([`Kinsoku::named`]) and their labels.
const BUILT_IN_KINSOKU: &[(&str, &str)] = &[
    ("HardKinsoku", "Hard Kinsoku"),
    ("SoftKinsoku", "Soft Kinsoku"),
    ("SimplifiedChineseKinsoku", "Simplified Chinese Kinsoku"),
    ("TraditionalChineseKinsoku", "Traditional Chinese Kinsoku"),
    ("KoreanKinsoku", "Korean Kinsoku"),
];

/// The Kinsoku Type menu (how a line that kinsoku leaves too long or too short is set): value and label.
pub(crate) const KINSOKU_TYPES: &[(&str, &str)] = &[
    ("", "Push In First"),
    ("KinsokuPushOutFirst", "Push Out First"),
    ("KinsokuPushOutOnly", "Push Out Only"),
    ("KinsokuPrioritizeAdjustmentAmount", "Prioritize Adjustment Amount"),
];

/// The Grid Alignment menu: `type.gridSettings`' alignment and its label.
pub(crate) const GRID_ALIGNMENTS: &[(&str, &str)] = &[
    ("none", "None"),
    ("emTop", "Em Box Top"),
    ("emCenter", "Em Box Center"),
    ("romanBaseline", "Roman Baseline"),
    ("emBottom", "Em Box Bottom"),
    ("icfTop", "ICF Top"),
    ("icfBottom", "ICF Bottom"),
];

/// The Leading Model menu: value and label. Space below (`akiBelow`) measures the leading from the em box top, space
/// above from its bottom.
pub(crate) const LEADING_MODELS: &[(&str, &str)] = &[
    ("akiBelow", "Em Box Top/Right"),
    ("center", "Em Box Center"),
    ("roman", "Roman Baseline"),
    ("akiAbove", "Em Box Bottom/Left"),
    ("centerDown", "Em Box Center (Down)"),
];

/// The Hanging Type menu: value and label.
pub(crate) const KINSOKU_HANGS: &[(&str, &str)] = &[("none", "None"), ("regular", "Standard"), ("force", "Force")];

/// A paragraph's kinsoku type as [`KINSOKU_TYPES`] has it: Push In First is also the empty value.
pub(crate) fn kinsoku_type_value(v: &str) -> &str {
    if v == "KinsokuPushInFirst" { "" } else { v }
}

/// The label of kinsoku set `name` in `language`: None for the empty set, a built-in set's translated name, else the
/// set's own.
pub(crate) fn kinsoku_label(language: &str, name: &str) -> String {
    if name.is_empty() {
        return crate::i18n::tr(language, "None").to_string();
    }
    BUILT_IN_KINSOKU.iter().find(|k| k.0 == name).map_or_else(|| name.to_owned(), |k| crate::i18n::tr(language, k.1).to_string())
}

/// The Mojikumi Set menu of [`mojikumi_sets`] with its labels in `language`.
pub(crate) fn mojikumi_menu(language: &str, doc: &designcraft_doc::Document, current: &str) -> Vec<(String, String)> {
    mojikumi_sets(doc, current)
        .into_iter()
        .map(|(v, l)| {
            let label = if l.is_empty() {
                crate::i18n::tr(language, "None").to_string()
            } else if mojikumi_built_in(&v) {
                crate::i18n::tr(language, &l).to_string()
            } else {
                l
            };
            (v, label)
        })
        .collect()
}

/// The Kinsoku Set menu: no kinsoku, the built-in sets, then every other named set the document's
/// paragraph styles and paragraphs use (the model keeps each set by value, not in a list).
pub(crate) fn kinsoku_sets(doc: &designcraft_doc::Document) -> Vec<Kinsoku> {
    let mut sets = vec![Kinsoku::default()];
    sets.extend(BUILT_IN_KINSOKU.iter().filter_map(|(name, _)| Kinsoku::named(name)));
    let used = doc.styles.paragraph.iter().map(|s| &s.para.kinsoku).chain(doc.stories.values().flat_map(|s| s.paras.iter().map(|p| &p.para.kinsoku)));
    for k in used.flatten().flatten() {
        if !k.name.is_empty() && !sets.iter().any(|s| s.name == k.name) {
            sets.push(k.clone());
        }
    }
    sets
}

/// The built-in mojikumi sets (`designcraft_doc::mojikumi::Rules`) and their labels.
const BUILT_IN_MOJIKUMI: &[(&str, &str)] = &[
    ("LineEndAllOneHalfEmEnum", "Half-Width Line-End Punctuation"),
    ("LineEndAllOneEmEnum", "Full-Width Line-End Punctuation"),
    ("SimpChineseDefault", "Simplified Chinese Punctuation"),
    ("TradChineseDefault", "Traditional Chinese Punctuation"),
];

/// A paragraph's mojikumi value as the menu has it: IDML's names for "no mojikumi set" are the
/// empty value, and its other names for a built-in set are that set.
pub(crate) fn mojikumi_value(v: &str) -> &str {
    match v.trim_start_matches("$ID/") {
        "Nothing" | "None" => "",
        "kMojikumiDefaultName1" => "LineEndAllOneHalfEmEnum",
        "kMojikumiDefaultName10" => "LineEndAllOneEmEnum",
        name if BUILT_IN_MOJIKUMI.iter().any(|b| b.0 == name) => name,
        _ => v,
    }
}

/// The Mojikumi Set menu as (value, label): none (empty label), the built-in sets (labels to
/// translate), the document's sets, and the `current` value when it names a set the document
/// doesn't define (kept as imported).
pub(super) fn mojikumi_sets(doc: &designcraft_doc::Document, current: &str) -> Vec<(String, String)> {
    let mut out = vec![(String::new(), String::new())];
    out.extend(BUILT_IN_MOJIKUMI.iter().map(|(value, label)| ((*value).to_owned(), (*label).to_owned())));
    for t in &doc.styles.mojikumi_tables {
        let v = format!("MojikumiTable/{}", t.name);
        if !out.iter().any(|o| o.0 == v) {
            out.push((v, t.name.clone()));
        }
    }
    let current = mojikumi_value(current);
    if !current.is_empty() && !out.iter().any(|o| o.0 == current) {
        out.push((current.to_string(), current.trim_start_matches("MojikumiTable/").trim_start_matches("$ID/").to_string()));
    }
    out
}

/// Whether `value` is a built-in mojikumi set, whose label is translated.
pub(super) fn mojikumi_built_in(value: &str) -> bool {
    BUILT_IN_MOJIKUMI.iter().any(|b| b.0 == value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DesignApp;

    /// A document with paragraph style Body on its text and character style Emphasis.
    fn app_with_text() -> DesignApp {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        app.run("style.paragraph.create", json!({"name": "Body"})).unwrap();
        app.run("style.character.create", json!({"name": "Emphasis", "chars": {"fontStyle": "Italic"}})).unwrap();
        let r = app.run("frame.create", json!({"rect": [72, 72, 300, 200], "content": "text", "text": "漢字かな"})).unwrap();
        app.run("text.select", json!({"story": r["story"], "anchor": 0, "focus": 2})).unwrap();
        app.run("style.paragraph.apply", json!({"name": "Body"})).unwrap();
        app
    }

    /// The Mojikumi Set menu offers the built-in sets, each one the composer applies, before the
    /// document's own; a paragraph that has one under IDML's other name shows it as that set.
    #[test]
    fn the_mojikumi_menu_offers_the_built_in_sets() {
        let app = app_with_text();
        let mut doc = (*app.session.active().unwrap().doc).clone();
        doc.styles_mut().mojikumi_tables.push(designcraft_doc::cjk::MojikumiTable { name: "House".into(), ..Default::default() });
        let menu = mojikumi_sets(&doc, "");
        let built_in: Vec<_> = menu.iter().filter(|(v, _)| mojikumi_built_in(v)).collect();
        assert!(built_in.len() >= 2, "{menu:?}");
        for (value, label) in &built_in {
            assert!(matches!(designcraft_doc::mojikumi::Rules::resolve(&doc.styles, value), Ok(Some(_))), "{value} is applied");
            assert!(!label.is_empty() && label != value, "{value} has a name of its own");
        }
        let at = |value: &str| menu.iter().position(|(v, _)| v == value);
        assert!(at("MojikumiTable/House") > at(built_in[built_in.len() - 1].0.as_str()), "the document's sets follow: {menu:?}");
        assert_eq!(menu[0].0, "", "None first");
        // The same set under the name an IDML file may give it is not a second entry.
        let named = mojikumi_sets(&doc, "$ID/kMojikumiDefaultName1");
        assert_eq!(named, menu);
        assert!(mojikumi_built_in(mojikumi_value("$ID/kMojikumiDefaultName1")));
        // A set the document doesn't define is kept, shown by its name.
        assert_eq!(mojikumi_sets(&doc, "MojikumiTable/Gone").last().map(|(v, l)| (v.as_str(), l.as_str())), Some(("MojikumiTable/Gone", "Gone")));
    }

    /// The list model, not painted labels: the section list scrolls, so lower rows may be clipped.
    #[test]
    fn cjk_sections_follow_show_cjk_features() {
        let mut app = app_with_text();
        let base = [("general", "General"), ("export", "Export Tagging")];
        let ids = |app: &DesignApp, para: bool| sections(crate::cjk_features(app), para, &base).into_iter().map(|s| s.0).collect::<Vec<_>>();
        app.run("prefs.set", json!({"cjkFeatures": true})).unwrap();
        let character =
            ["cjk.tcy", "cjk.rubyPlacement", "cjk.rubyFont", "cjk.rubyLonger", "cjk.rubyColor", "cjk.kenten", "cjk.kentenColor", "cjk.shatai"];
        let mut para = vec!["general", "cjk.autoTcy"];
        para.extend(character);
        para.extend(["cjk.composition", "cjk.grid", "export", "cjk.warichu"]);
        assert_eq!(ids(&app, true), para);
        let mut chars = vec!["general"];
        chars.extend(character);
        chars.extend(["export", "cjk.warichu"]);
        assert_eq!(ids(&app, false), chars);
        let mut last = vec!["general"];
        last.extend(character);
        last.push("cjk.warichu");
        assert_eq!(sections(true, false, &[("general", "General")]).into_iter().map(|s| s.0).collect::<Vec<_>>(), last);
        app.run("prefs.set", json!({"cjkFeatures": false})).unwrap();
        assert_eq!(ids(&app, true), ["general", "export"]);
        assert_eq!(ids(&app, false), ["general", "export"]);
    }
}
