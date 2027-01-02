//! Unicode Mojikumi rules shared by composition and preflight.
//!
//! IDML class numbers follow the documented Mojikumi override interchange format;
//! they are not the similarly numbered JLReq classes. Spacing is measured in em.
use crate::{Styles, cjk::MojikumiAki};

#[derive(Clone, Copy, Debug, Default)]
pub struct Aki {
    pub min: f64,
    pub desired: f64,
    pub max: f64,
    pub priority: u8,
    /// Discrete endpoints rather than a continuously floating amount.
    pub discrete: bool,
}
impl Aki {
    fn fixed(value: f64) -> Self {
        Self { min: value, desired: value, max: value, ..Self::default() }
    }
}

/// Built-in base sets. They differ only at line boundaries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Base {
    /// Opening punctuation at line start and closing punctuation at line end take ½ em.
    LineEndHalfEm,
    /// As `LineEndHalfEm`, but closing punctuation at line end keeps its full 1 em.
    LineEndOneEm,
    /// Punctuation keeps its full em at both line boundaries.
    Chinese,
}

/// Resolved table; custom rows override the base preset in document order.
pub struct Rules<'a> {
    base: Base,
    rows: &'a [MojikumiAki],
    assumed_base: bool,
    fixed_ideograph_digit_spacing: bool,
}
/// The built-in set `name` names (with or without IDML's `$ID/`).
fn preset(name: &str) -> Option<Base> {
    match name.trim_start_matches("$ID/") {
        "SimpChineseDefault" | "TradChineseDefault" => Some(Base::Chinese),
        "LineEndAllOneHalfEmEnum" | "kMojikumiDefaultName1" => Some(Base::LineEndHalfEm),
        "LineEndAllOneEmEnum" | "kMojikumiDefaultName10" => Some(Base::LineEndOneEm),
        _ => None,
    }
}

impl<'a> Rules<'a> {
    pub fn resolve(styles: &'a Styles, name: &str) -> Result<Option<Self>, String> {
        if matches!(name, "" | "Nothing" | "None") {
            return Ok(None);
        }
        let key = name.strip_prefix("MojikumiTable/").unwrap_or(name);
        // A built-in set's own name is that set, whatever the document's tables are called: a
        // table that happens to share the name is reached by its `MojikumiTable/` reference.
        let built_in = key == name && preset(name).is_some();
        let table = styles.mojikumi_tables.iter().filter(|_| !built_in).find(|t| t.name == key);
        // A custom table whose base set is missing (IDML leaves `BasedOnMojikumiSet`
        // out when it cannot name the base) or is `Nothing` keeps its rows on the
        // half-em default set.
        let baseless = |t: &crate::cjk::MojikumiTable| matches!(t.based_on.trim_start_matches("$ID/"), "" | "Nothing");
        let assumed_base = table.is_some_and(baseless);
        let base = match table {
            Some(t) if baseless(t) => "LineEndAllOneHalfEmEnum",
            Some(t) => t.based_on.as_str(),
            None => key,
        };
        let Some(base_set) = preset(base) else { return Err(format!("unknown base preset `{base}`")) };
        let rows = table.map_or(&[][..], |t| t.overrides.as_slice());
        for r in rows {
            if !valid_class(r.target_class) || !valid_class(r.side_class) {
                return Err(format!("unsupported character classes {}/{}", r.target_class, r.side_class));
            }
            if ![r.minimum, r.desired, r.maximum].iter().all(|v| v.is_finite() && (-1.0..=100.0).contains(v))
                || r.minimum > r.desired
                || r.desired > r.maximum
                || !(0..=9).contains(&r.priority)
            {
                return Err("invalid spacing range or priority".into());
            }
        }
        Ok(Some(Self { base: base_set, rows, assumed_base, fixed_ideograph_digit_spacing: base.trim_start_matches("$ID/") == "SimpChineseDefault" }))
    }

    /// True when the table names no base set and the default one was used.
    pub fn assumed_base(&self) -> bool {
        self.assumed_base
    }

    fn override_pair(&self, left: i16, right: i16) -> Option<&MojikumiAki> {
        self.rows
            .iter()
            .rev()
            .find(|r| if r.after { r.target_class == left && r.side_class == right } else { r.target_class == right && r.side_class == left })
    }

    /// Preset spacing restores only blank removed from shaped punctuation bodies.
    /// Explicit custom rows retain their requested dimensions.
    pub fn pair_with_bodies(&self, left: i16, right: i16, after_left: f64, before_right: f64) -> Aki {
        let mut aki = self.pair(left, right);
        if self.override_pair(left, right).is_none() {
            let missing = if matches!(left, 22 | 23) {
                leading(right) - before_right
            } else if right == 22 {
                trailing(left) - after_left
            } else if self.base != Base::Chinese && closing_bracket(left) && middle_dot(right) {
                leading(right) - before_right
            } else if self.base != Base::Chinese && middle_dot(left) && opening(right) {
                trailing(left) - after_left
            } else {
                trailing(left).max(leading(right)) - after_left.max(before_right)
            }
            .max(0.0);
            aki.min = (aki.min - missing).max(0.0);
            aki.desired = (aki.desired - missing).max(0.0);
            aki.max = (aki.max - missing).max(0.0);
        }
        aki
    }

    pub fn pair(&self, left: i16, right: i16) -> Aki {
        if let Some(row) = self.override_pair(left, right) {
            return Aki {
                min: row.minimum,
                desired: row.desired,
                max: row.maximum,
                priority: if row.priority == 0 { 10 } else { row.priority as u8 },
                discrete: row.does_not_float,
            };
        }
        // Boundaries: Chinese keeps full punctuation; the Japanese line-end sets
        // trim opening punctuation at line start, and the half-em set also trims
        // closing punctuation at line end.
        if matches!(left, 22 | 23) {
            return Aki::fixed(if self.base == Base::Chinese { leading(right) } else { 0.0 });
        }
        if right == 22 {
            return Aki::fixed(if self.base == Base::LineEndHalfEm { 0.0 } else { trailing(left) });
        }
        // Consecutive punctuation in the Japanese sets (JLREQ 3.1.4): opening brackets together,
        // and closing brackets, commas and full stops together, touch. A middle dot (・：；) after
        // a closing bracket or before an opening one keeps only its own quarter em. Other
        // neighbours keep the larger blank, so a closing bracket and an opening one are half an
        // em apart. The Chinese sets keep the larger blank throughout.
        let closing = |c| matches!(c, 2 | 6 | 21 | 28..=31);
        if self.base != Base::Chinese {
            if (opening(left) && opening(right)) || (closing(left) && closing(right)) {
                return Aki::default();
            }
            if (closing_bracket(left) && middle_dot(right)) || (middle_dot(left) && opening(right)) {
                return Aki { min: 0.0, desired: 0.25, max: 0.25, priority: 1, discrete: false };
            }
        }
        let punctuation = trailing(left).max(leading(right));
        if punctuation > 0.0 {
            // The Japanese sets take a line in at the quarter ems of middle dots (・：；) first, then
            // at the half ems of brackets and commas, and don't reduce the space after a full stop
            // (JLREQ 3.8.3). ！？ share the first tier: JLREQ sets them solid (Table 1) and
            // gives the quarter em only as an alternative (3.1.6), so reducing it first returns
            // to that default. The tier follows the character classes, not the blank's size. The
            // Chinese sets reduce all punctuation blanks together.
            let japanese = self.base != Base::Chinese;
            // After: closing brackets (2, 28 」, 29 ）), full stops (6 。, 31 ．) and commas
            // (21 、, 30 ，). Before: opening brackets (1, 26 「, 27 （).
            let bracket_or_comma = matches!(left, 2 | 6 | 21 | 28..=31) || matches!(right, 1 | 26 | 27);
            // Full stops: 6 。 and 31 ．.
            let full_stop = matches!(left, 6 | 31);
            return Aki {
                min: if japanese && full_stop { punctuation } else { 0.0 },
                desired: punctuation,
                max: punctuation,
                priority: if japanese && bracket_or_comma { 2 } else { 1 },
                discrete: false,
            };
        }
        // Prefixed abbreviations (class 8: ￥ ＄ ...) are set solid against a following half-width
        // digit, postfixed ones (class 9: ％ ℃ ...) against a preceding one: JLREQ Table 1 leaves
        // the pairs cl-12 / cl-24 and cl-24 / cl-13 blank (solid), and 3.1.11 adds no spacing
        // between them in line adjustment. The members are those of JLREQ Annex A.12, A.13 and A.24
        // (the classes here are this crate's, not JLREQ's). An ideograph keeps its quarter em from a
        // digit (cl-19 / cl-24 in Table 1). A custom table's row for the pair is applied first.
        if (left == 8 && right == 25) || (left == 25 && right == 9) {
            return Aki::default();
        }
        // Simplified Chinese fixes the ideograph/half-width digit gap at its
        // natural quarter em. Justification can open the intervening ideographs
        // instead. CLREQ §6.3 allows a fixed Han/Western spacing style.
        if self.fixed_ideograph_digit_spacing && matches!((left, right), (12, 25) | (25, 12)) {
            return Aki::fixed(0.25);
        }
        let roman = |c| matches!(c, 18 | 25);
        let ideograph = |c| matches!(c, 3 | 7..=9 | 11 | 12 | 24 | 33);
        if (roman(left) && ideograph(right)) || (ideograph(left) && roman(right)) {
            return Aki { min: 0.0, desired: 0.25, max: 0.5, priority: 3, discrete: false };
        }
        if ideograph(left) && ideograph(right) {
            return Aki { min: 0.0, desired: 0.0, max: 0.25, priority: 10, discrete: false };
        }
        Aki::default()
    }
}

fn opening(c: i16) -> bool {
    matches!(c, 1 | 26 | 27)
}
fn closing_bracket(c: i16) -> bool {
    matches!(c, 2 | 28 | 29)
}
fn middle_dot(c: i16) -> bool {
    matches!(c, 5 | 32)
}

pub fn valid_class(c: i16) -> bool {
    matches!(c, 1..=12 | 18 | 21..=33)
}
/// Natural half-body blank before a full-width punctuation character.
pub fn leading(c: i16) -> f64 {
    match c {
        1 | 26 | 27 => 0.5,
        4 | 5 | 32 => 0.25,
        _ => 0.0,
    }
}
pub fn trailing(c: i16) -> f64 {
    match c {
        2 | 6 | 21 | 28..=31 => 0.5,
        4 | 5 | 32 => 0.25,
        _ => 0.0,
    }
}

/// Unicode classification, independent of font availability and localized names.
pub fn class(c: char) -> i16 {
    match c {
        '「' | '『' | '｢' => 26,
        '（' => 27,
        '〈' | '《' | '【' | '〔' | '〖' | '〘' | '［' | '｛' | '‘' | '“' => 1,
        '」' | '』' | '｣' => 28,
        '）' => 29,
        '〉' | '》' | '】' | '〕' | '〗' | '〙' | '］' | '｝' | '’' | '”' => 2,
        '。' | '｡' => 6,
        '、' | '､' => 21,
        '，' => 30,
        '．' => 31,
        '：' | '；' => 32,
        '・' | '·' => 5,
        '！' | '？' => 4,
        '…' | '‥' | '—' | '―' => 7,
        '￥' | '＄' | '£' | '¥' => 8,
        '％' | '‰' | '℃' | '°' => 9,
        '\u{3000}' => 10,
        'ぁ' | 'ぃ' | 'ぅ' | 'ぇ' | 'ぉ' | 'っ' | 'ゃ' | 'ゅ' | 'ょ' | 'ゎ' | 'ァ' | 'ィ' | 'ゥ' | 'ェ' | 'ォ' | 'ッ' | 'ャ' | 'ュ' | 'ョ' | 'ヮ'
        | 'ー' | '々' | 'ゝ' | 'ゞ' | 'ヽ' | 'ヾ' => 3,
        '\u{3040}'..='\u{309f}' => 11,
        '\u{30a0}'..='\u{30ff}' | '\u{31f0}'..='\u{31ff}' => 33,
        // Characters JLREQ Annex A.19 lists as ideographic characters (cl-19), as full-width forms:
        // they are set like ideographs, with no space against kana and a quarter em against digits and
        // Roman letters. Only these are classified so far; the neighbouring arrows, operators,
        // numerals, enclosed characters and shapes stay as they were until each is checked against
        // the annex. Annex A.27 lists the same code points again as proportional forms (Western
        // characters, cl-27): this classifies by code point and does not tell the two apart.
        '§' | '†' | '※' | '○' | '★' | '①' | 'Ⅱ' => 12,
        '０'..='９' => 24,
        '0'..='9' => 25,
        '\u{2e80}'..='\u{a4cf}' | '\u{ac00}'..='\u{d7af}' | '\u{f900}'..='\u{faff}' | '\u{ff01}'..='\u{ff60}' | '\u{20000}'..='\u{323af}' => 12,
        _ => 18,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cjk::MojikumiTable;

    #[test]
    fn abbreviation_signs_are_set_solid_against_half_width_digits() {
        let styles = Styles::default();
        let rules = Rules::resolve(&styles, "LineEndAllOneHalfEmEnum").unwrap().unwrap();
        let (digit, yen, percent, kanji) = (class('6'), class('￥'), class('％'), class('漢'));
        assert_eq!((digit, yen, percent), (25, 8, 9));
        assert_eq!(rules.pair(yen, digit).desired, 0.0, "￥96");
        assert_eq!(rules.pair(digit, percent).desired, 0.0, "96％");
        assert_eq!(rules.pair(class('＄'), digit).desired, 0.0, "＄96");
        assert_eq!(rules.pair(digit, class('℃')).desired, 0.0, "96℃");
        // An ideograph keeps its quarter em from a digit, on either side.
        assert_eq!(rules.pair(kanji, digit).desired, 0.25);
        assert_eq!(rules.pair(digit, kanji).desired, 0.25);
        // Full-width digits are ideographs (class 24) and already solid against the signs.
        let wide = class('９');
        assert_eq!(wide, 24);
        assert_eq!(rules.pair(yen, wide).desired, 0.0, "￥９");
        assert_eq!(rules.pair(wide, percent).desired, 0.0, "９％");
    }

    #[test]
    fn simplified_chinese_digit_spacing_leaves_other_presets_and_custom_rows_elastic() {
        let mut styles = Styles::default();
        styles.mojikumi_tables.push(MojikumiTable {
            name: "Flexible".into(),
            based_on: "$ID/SimpChineseDefault".into(),
            overrides: vec![MojikumiAki {
                target_class: 12,
                side_class: 25,
                after: true,
                minimum: 0.0,
                desired: 0.25,
                maximum: 0.5,
                priority: 2,
                ..Default::default()
            }],
        });
        let rule = |name| Rules::resolve(&styles, name).unwrap().unwrap();
        for name in ["LineEndAllOneHalfEmEnum", "LineEndAllOneEmEnum", "TradChineseDefault"] {
            for (left, right) in [(12, 25), (25, 12)] {
                let aki = rule(name).pair(left, right);
                assert!(aki.min < aki.desired && aki.desired < aki.max, "{name}");
            }
        }
        for name in ["SimpChineseDefault", "$ID/SimpChineseDefault"] {
            for (left, right) in [(12, 25), (25, 12)] {
                let aki = rule(name).pair(left, right);
                let natural = rule("TradChineseDefault").pair(left, right).desired;
                assert_eq!((aki.min, aki.desired, aki.max), (natural, natural, natural), "{name}");
            }
        }
        let custom = rule("MojikumiTable/Flexible");
        let overridden = custom.pair(12, 25);
        assert!(overridden.min < overridden.desired && overridden.desired < overridden.max);
        let inherited = custom.pair(25, 12);
        assert_eq!((inherited.min, inherited.max), (inherited.desired, inherited.desired));
        let letters = rule("SimpChineseDefault").pair(12, 18);
        assert!(letters.min < letters.desired && letters.desired < letters.max);
    }

    #[test]
    fn a_custom_table_overrides_the_solid_setting_of_abbreviation_signs() {
        let mut styles = Styles::default();
        styles.mojikumi_tables.push(MojikumiTable {
            name: "Yen".into(),
            based_on: "SimpChineseDefault".into(),
            overrides: vec![MojikumiAki {
                target_class: 25,
                side_class: 8,
                after: false,
                minimum: 0.0,
                desired: 0.125,
                maximum: 0.25,
                priority: 2,
                does_not_float: false,
            }],
        });
        let rule = Rules::resolve(&styles, "MojikumiTable/Yen").unwrap().unwrap();
        assert_eq!(rule.pair(8, 25).desired, 0.125, "the table's row wins over the built-in rule");
        // A pair the table does not mention keeps the built-in rule.
        assert_eq!(rule.pair(25, 9).desired, 0.0);
    }

    #[test]
    fn symbols_listed_as_ideographic_characters_are_class_12() {
        let styles = Styles::default();
        let rules = Rules::resolve(&styles, "LineEndAllOneHalfEmEnum").unwrap().unwrap();
        let digit = class('6');
        for c in ['※', '○', '★', '①', 'Ⅱ', '§', '†'] {
            assert_eq!(class(c), 12, "{c}");
            assert_eq!(rules.pair(class(c), class('こ')).desired, 0.0, "{c}こ");
            assert_eq!(rules.pair(class(c), digit).desired, 0.25, "{c}6");
        }
        // The neighbours not classified yet: the minus sign (a Western character in the annex),
        // arrows, operators, enclosed characters and shapes.
        for c in ['\u{2212}', '→', '\u{2211}', '\u{2260}', '\u{2191}', '\u{2461}', '\u{25a1}', '\u{2663}', '¶', '‖', '‡'] {
            assert_ne!(class(c), 12, "{c:?}");
        }
    }

    #[test]
    fn overrides_are_directional_and_unknown_tables_are_not_silently_applied() {
        let mut styles = Styles::default();
        styles.mojikumi_tables.push(MojikumiTable {
            name: "Pair".into(),
            based_on: "SimpChineseDefault".into(),
            overrides: vec![MojikumiAki {
                target_class: 12,
                side_class: 18,
                after: false,
                minimum: 0.1,
                desired: 0.2,
                maximum: 0.3,
                priority: 2,
                does_not_float: false,
            }],
        });
        let rule = Rules::resolve(&styles, "MojikumiTable/Pair").unwrap().unwrap();
        assert_eq!(rule.pair(18, 12).desired, 0.2);
        assert_eq!(rule.pair(12, 18).desired, 0.25);
        assert!(Rules::resolve(&styles, "Unknown").is_err());
        assert!(Rules::resolve(&styles, "Nothing").unwrap().is_none());
        styles.mojikumi_tables[0].overrides[0].minimum = 0.4;
        assert!(Rules::resolve(&styles, "MojikumiTable/Pair").is_err());
    }

    #[test]
    fn chinese_and_half_em_boundaries_differ_and_classes_cover_punctuation() {
        let styles = Styles::default();
        let cn = Rules::resolve(&styles, "SimpChineseDefault").unwrap().unwrap();
        let jp = Rules::resolve(&styles, "LineEndAllOneHalfEmEnum").unwrap().unwrap();
        assert_eq!(cn.pair(22, class('（')).desired, 0.5);
        assert_eq!(jp.pair(22, class('（')).desired, 0.0);
        assert_eq!(cn.pair(class('。'), 22).desired, 0.5);
        assert_eq!(jp.pair(class('。'), 22).desired, 0.0);
        assert_ne!(class('１'), class('1'));
        assert_ne!(class('，'), class('、'));
        assert_ne!(class('「'), class('（'));
    }

    #[test]
    fn consecutive_punctuation_touches_except_closing_before_opening() {
        let styles = Styles::default();
        for set in ["LineEndAllOneHalfEmEnum", "LineEndAllOneEmEnum"] {
            let rules = Rules::resolve(&styles, set).unwrap().unwrap();
            let aki = |a: char, b: char| rules.pair(class(a), class(b)).desired;
            for (a, b) in
                [('」', '。'), ('」', '、'), ('。', '」'), ('、', '」'), ('」', '』'), ('）', '」'), ('，', '）'), ('「', '『'), ('（', '「')]
            {
                assert_eq!(aki(a, b), 0.0, "{set}: {a}{b}");
            }
            for (a, b) in [('」', '「'), ('。', '「'), ('、', '（'), ('」', '漢'), ('漢', '「')] {
                assert_eq!(aki(a, b), 0.5, "{set}: {a}{b}");
            }
            // A middle dot keeps its quarter em beside a bracket (JLREQ 3.1.4, Figure 69 ⑦).
            for (a, b) in [('」', '・'), ('）', '：'), ('』', '；'), ('・', '「'), ('；', '（'), ('：', '〈')] {
                assert_eq!(aki(a, b), 0.25, "{set}: {a}{b}");
            }
            // After a comma or full stop the larger blank stays.
            assert_eq!(aki('、', '・'), 0.5, "{set}: 、・");
        }
        // The Chinese sets are unchanged: the larger blank stays between any two marks.
        for set in ["SimpChineseDefault", "TradChineseDefault"] {
            let rules = Rules::resolve(&styles, set).unwrap().unwrap();
            for (a, b) in [('」', '。'), ('，', '）'), ('「', '『'), ('」', '「'), ('」', '・'), ('・', '「')] {
                assert_eq!(rules.pair(class(a), class(b)).desired, 0.5, "{set}: {a}{b}");
            }
        }
    }

    #[test]
    fn one_em_line_end_set_keeps_closing_punctuation_full_at_line_end_only() {
        let styles = Styles::default();
        let one = Rules::resolve(&styles, "LineEndAllOneEmEnum").unwrap().unwrap();
        let half = Rules::resolve(&styles, "LineEndAllOneHalfEmEnum").unwrap().unwrap();
        assert_eq!(one.pair(class('。'), 22).desired, 0.5);
        assert_eq!(one.pair(class('」'), 22).desired, 0.5);
        assert_eq!(one.pair(22, class('（')).desired, 0.0);
        assert_eq!(one.pair(class('。'), class('一')).desired, half.pair(class('。'), class('一')).desired);
        assert!(Rules::resolve(&styles, "$ID/kMojikumiDefaultName10").unwrap().is_some());
    }

    /// A document table named as a built-in set does not take the built-in set's place: the bare name is the built-in set, and
    /// the table is reached by its `MojikumiTable/` reference.
    #[test]
    fn a_built_in_sets_name_is_that_set_beside_a_document_table_of_the_same_name() {
        let mut styles = Styles::default();
        let table = crate::cjk::MojikumiTable { name: "LineEndAllOneEmEnum".into(), based_on: "SimpChineseDefault".into(), ..Default::default() };
        styles.mojikumi_tables.push(table);
        // The Chinese base keeps an opening bracket's blank at the line start; the line-end sets do not.
        let at_line_start = |name: &str| Rules::resolve(&styles, name).unwrap().unwrap().pair(22, class('（')).desired;
        let built_in = Rules::resolve(&Styles::default(), "LineEndAllOneEmEnum").unwrap().unwrap().pair(22, class('（')).desired;
        assert_eq!(at_line_start("LineEndAllOneEmEnum"), built_in, "the bare name is the built-in set");
        assert_ne!(at_line_start("MojikumiTable/LineEndAllOneEmEnum"), built_in, "the table keeps its own base");
    }

    #[test]
    fn nothing_base_set_behaves_like_a_missing_base_set() {
        let row = MojikumiAki {
            target_class: 12,
            side_class: 18,
            after: true,
            minimum: 0.25,
            desired: 0.75,
            maximum: 1.0,
            priority: 2,
            does_not_float: false,
        };
        let mut styles = Styles::default();
        for (name, based_on) in [("Missing", ""), ("Nothing", "Nothing")] {
            styles.mojikumi_tables.push(MojikumiTable { name: name.into(), based_on: based_on.into(), overrides: vec![row.clone()] });
        }
        let missing = Rules::resolve(&styles, "MojikumiTable/Missing").unwrap().unwrap();
        let nothing = Rules::resolve(&styles, "MojikumiTable/Nothing").unwrap().unwrap();
        assert!(nothing.assumed_base());
        for (l, r) in [(12, 18), (22, class('（')), (class('。'), 22), (12, 12)] {
            let (a, b) = (missing.pair(l, r), nothing.pair(l, r));
            assert_eq!((a.min, a.desired, a.max, a.priority), (b.min, b.desired, b.max, b.priority), "{l}/{r}");
        }
    }

    #[test]
    fn middle_dots_reduce_first_and_a_full_stops_space_never() {
        let styles = Styles::default();
        for set in ["LineEndAllOneHalfEmEnum", "LineEndAllOneEmEnum"] {
            let rules = Rules::resolve(&styles, set).unwrap().unwrap();
            let aki = |a: char, b: char| rules.pair(class(a), class(b));
            // Middle dots' quarter ems, then brackets' and commas' half ems, then wa-ō aki.
            let (dot, after_dot, comma, close, open, wa_ou) =
                (aki('漢', '・'), aki('・', '漢'), aki('、', '漢'), aki('」', '漢'), aki('漢', '「'), aki('漢', 'A'));
            assert!(dot.priority == after_dot.priority && dot.priority < comma.priority, "{set}");
            assert!(comma.priority == close.priority && close.priority == open.priority && open.priority < wa_ou.priority, "{set}");
            assert_eq!((dot.min, comma.min, close.min, open.min), (0.0, 0.0, 0.0, 0.0), "{set}");
            // The tier follows the class: ：；！？ share the middle dots' tier, and a bracket's half
            // em beside one of them stays with the brackets.
            for (a, b) in [('漢', '：'), ('；', '漢'), ('漢', '！'), ('？', '漢')] {
                assert_eq!(aki(a, b).priority, dot.priority, "{set}: {a}{b}");
            }
            assert_eq!(aki('！', '「').priority, open.priority, "{set}: ！「");
            // After a full stop the half em stays, before an opening bracket too.
            for b in ['漢', '「'] {
                let a = aki('。', b);
                assert_eq!((a.min, a.desired), (0.5, 0.5), "{set}: 。{b}");
            }
        }
        // The Chinese sets are unchanged: every punctuation blank reduces together, to nothing.
        for set in ["SimpChineseDefault", "TradChineseDefault"] {
            let rules = Rules::resolve(&styles, set).unwrap().unwrap();
            for (a, b) in [('漢', '・'), ('、', '漢'), ('」', '漢'), ('漢', '「'), ('。', '漢')] {
                let aki = rules.pair(class(a), class(b));
                assert_eq!((aki.min, aki.priority), (0.0, 1), "{set}: {a}{b}");
            }
        }
    }
}
