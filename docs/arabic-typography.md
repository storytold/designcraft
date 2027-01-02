# Arabic import and composition

> **Last reviewed:** 2026-11-08 · **Last updated:** 2027-01-02 · **Change:** minor (Zero Width Non-Joiner in Insert Special Character, with a shortcut) · **Target:** Adobe InDesign 2026

Task: AR1. These changes repair verified gaps in the existing typesetting pipeline.
They do not claim full InDesign or vendor-specific Naskh composition parity.

## Architecture

Portable character controls live in `doc::arabic` and the inherited attribute
model. Story column direction and table column direction are independent of
paragraph direction. The IDML adapter translates serialized values at the boundary.
The font layer resolves script/direction runs and passes language and surrounding
text to the OpenType shaper. The composer retains complete cluster text for
paragraph-level bidi resolution, then applies line-level ordering and placement.
The renderer continues to consume placed glyphs without Arabic-specific policy.

Existing `type.char`, `type.para` and `table.options` commands edit the controls.
`story.setDirection` edits column flow with history and cache invalidation;
`story.get` reports it. Table cell indices remain logical even when their visual
positions are reversed. Physical left/right insertion commands account for direction.

## Implemented rules

| Area | Behavior |
| --- | --- |
| Mixed scripts | Separate Hebrew/Arabic script runs, resolved shaping direction, language tags and OpenType joining features |
| Style boundaries | Pre/post shaping context preserves joining when a character style changes within an Arabic word |
| Font fallback | Combining marks and join controls stay with the preceding base face |
| Bidirectional layout | Full paragraph context, cluster contents and Unicode controls survive line breaking; per-line UAX #9 ordering keeps marks attached, including lines with tab leaders |
| Character direction | Imported default/LTR/RTL overrides participate in bidi resolution; single-character punctuation mirroring is corrected against final paragraph levels |
| Digits | European, Arabic-Indic and Persian conversion in both directions, contextual defaults, language-sensitive native digits, original UTF-8 source ranges retained |
| Diacritics | Font GDEF classification and OpenType mark anchors; explicit X/Y offsets affect marks only, in thousandths of an em |
| Positional forms | Explicit isolated/initial/medial/final OpenType feature selection; automatic forms remain the default |
| Kashidas | Paragraph and character switches, actual font coverage, shaper-approved insertion boundaries (in AAT fonts, which the shaper gives none, joins between letters of one shaping run that join, judged by a ligature's last letter), nonjoiner protection, whole-cluster movement to keep marks attached |
| Story direction | Independent right-to-left column flow, including span-column bounds |
| Table direction | Right-to-left cell placement, merged spans, physical edge styles/borders, hit testing and left/right column insertion |
| Serialization | Character controls, paragraph policy/width values, story/table directions survive native data and IDML round trips |
| Interface | Preferences › Type › Show Right-to-Left Features (`rtlFeatures`; until set, on for a right-to-left interface) shows Paragraph Direction buttons right after alignment in the Control panel (¶), the Paragraph panel and Properties › Paragraph, Paragraph Direction in Paragraph Style Options › Indents and Spacing, Binding as two buttons in New Document (`file.new {binding}`), Document Setup and Properties › Document, and the Table panel's Direction. The paragraph direction buttons also show, whatever the preference, for a paragraph that is right to left or holds right-to-left letters, and Type › Insert Special Character › Other has the Left-to-Right and Right-to-Left Marks and the Zero Width Non-Joiner (⇧⌘2). The Paragraph panel menu's direction items are shown in every interface. It hides interface only; layout, IDML and commands work either way |

## Remaining limitations

- Vendor-specific Arabic/Naskh justification policies and Paragraph Kashida Width
  presets are preserved but not reproduced. Preflight reports their use.
  Automatic elongation still uses bounded, scaled tatweel insertion rather than
  full line reshaping or a vendor allocation algorithm.
- Loose/Medium/Tight/OpenType-from-baseline diacritic presets are preserved and
  reported. Composition uses font anchors and explicit offsets instead.
- Script-specific stretched alternates, contextual swash policies, complete RTL
  tab-stop semantics and re-shaping at emergency intra-word line breaks require
  further compatibility work. Tracking and arbitrary metric changes within a
  cursive word can still open joining gaps.
- A font must contain the required glyphs and appropriate OpenType tables. This
  change neither embeds proprietary fonts nor makes missing-font errors disappear.
- CJK compatibility boundaries remain documented in `cjk-typography.md`.

## Verification and sources

Regression tests cover independent IDML XML, round trips, forced line breaks,
character overrides, original byte ranges, mark placement, style-boundary joining,
kashida controls, story/table flow, merged cells, command validation and undo.
Font-dependent tests use available fonts; no proprietary font or user document
is committed. Synthetic Arabic documents provide visual smoke checks.

The AR1 validation run passed all six `cargo xtask ci` gates and 616 tests
(with two existing ignored tests). WASM checks used the installed Rust standard
library sources via `-Z build-std=std,panic_abort`, because a prebuilt WASM standard
library was unavailable. The synthetic Arabic proof was exported to IDML and
reopened in the desktop app: preflight reported zero errors and zero warnings.
The original Chinese IDML was also reopened; its four Mojikumi/kinsoku-priority
compatibility warnings remain, along with separate font/link/overset findings.

- [Unicode UAX #9](https://www.unicode.org/reports/tr9/) defines paragraph resolution
  and line-level bidirectional ordering.
- [Adobe Middle Eastern scripting guide](https://developer.adobe.com/indesign/uxp/resources/recipes/rtl/)
  documents the distinct direction, digit, kashida and diacritic controls.
- [Diacritic position enumeration](https://developer.adobe.com/indesign/uxp/dom/api/d/diacritic-position-options/)
  and [positional forms](https://developer.adobe.com/indesign/uxp/dom/api/p/positional-forms/)
  identify serialized options; their presence alone does not establish visual parity.

## Revision history

| Date | Change | Summary |
|---|---|---|
| 2027-01-02 | minor | Interface row: Zero Width Non-Joiner and its shortcut (#5111) |
| 2026-12-15 | minor | Interface row: paragraph direction for right-to-left text, direction marks |
| 2026-11-08 | minor | Kashidas: AAT fonts (the macOS system Arabic fonts) take them at joins between joining letters (#2391) |
| 2026-11-07 | minor | Interface row: Show Right-to-Left Features |
| 2026-10-10 | trivial | Reviewed in the full re-measure; status line and this table added; summarized in [typography-parity.md](typography-parity.md) and [localization-parity.md](localization-parity.md) |
| 2026-10-07 | major | Created: AR1: Arabic import and composition |
