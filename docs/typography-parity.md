# Typography and composition parity

> **Last reviewed:** 2026-10-10 · **Last updated:** 2026-12-08 · **Change:** minor (Word Spacing below Minimum: flexible line breaks, an opt-in; the overset rule matches InDesign: the last line's baseline must fit (#180); Optical kerning fitted to InDesign's values, claims qualified, effort total re-added (#2517); Estonian hyphenation; German 2006 hyphenation; Optical Margin Alignment per story with a size in the Story panel, and Ignore Optical Margin in the Paragraph panel menu and paragraph styles, kept through IDML (#947); Type › Reload Fonts reads fonts installed, edited or removed since start-up (#328, #547); Optical kerning from outlines (#181); macOS lists fonts that font services and managers activate; Justification dialog for the selected paragraphs; anchored objects wrap text; Tabs panel listed as present (#343); character stroke behind fill) · **Target:** Adobe InDesign 2026 (21.6)

Typesetting is what InDesign is bought for. A feature can exist and still set text differently
from InDesign: different line breaks, different page count, overset where InDesign fits. This
document tracks both: does the attribute exist, and does it compose like InDesign? Script-specific
detail lives in [cjk-typography.md](cjk-typography.md), [cjk.md](cjk.md) and
[arabic-typography.md](arabic-typography.md). Overall numbers: [target-app-parity.md](target-app-parity.md).

**Dimension score: ~45% ready (estimated), 102–180 h to parity.** Presence is high (76% scored below, nothing absent); fidelity
against InDesign is **unmeasured**, which is the main gap.

## Fidelity: how we'd know

There is no oracle yet. What exists: unit tests of break points and invariants in
`crates/compose/src/tests.rs` (172 tests in the crate), IDML files built by DesignCraft and opened
in InDesign 2026 by hand, and user reports comparing the two (#179, #180, #181, #282–#295).

**Needed (gap 4 in [gaps.md](gaps.md)):** a set of synthetic stories (our own text and fonts:
Source Serif 4, Inter, Shippori Mincho from craft-fonts) covering each row below, set in InDesign
2026 by observation on the owner's Mac (results under `plan/`, never committed), exported as IDML;
DesignCraft opens the IDML and a test compares per paragraph: line count, break positions (by
character offset), last-line width, overset and frame fit. Report the share of paragraphs whose
breaks match exactly. Target for beta: ≥ 90% of Latin body paragraphs identical, 100% fit in the
same frames.

## Checklist

Status: **✓** present and believed close · **~** present, known differences or partial · **✗** missing.
Fidelity: **unmeasured** unless stated.

| Area | InDesign 2026 | DesignCraft | Status | Notes / evidence |
|---|---|---|---|---|
| Paragraph Composer | Adobe's multi-line composer | Knuth–Plass total fit, fitness classes, hyphen penalties; flexible spacing (below) | ~ | with flexible spacing, 89% of a measured document's justified paragraphs break as in InDesign (75% strict); hyphen weights are not yet measured |
| Single-line Composer | greedy | greedy with the same ranges; flexible spacing (below) | ✓ | 97% of a measured document's justified lines break as in InDesign given the same start |
| World-Ready composers | Paragraph / Single-line World-Ready | RTL, Arabic and bidi in the main composer; a World-Ready paragraph attribute, chosen by composer as in InDesign (IDML Composer names), turns them off as the Paragraph and Single-line Composers do; IDML with no Composer on [No paragraph style] imports with it off, so its Arabic and Hebrew text outside a World-Ready style sets left to right, unjoined | ~ | Indic scripts (Devanagari etc.) shape through harfrust but are untested |
| Justification | word/letter spacing, glyph scaling min/desired/max, single-word, last line | all of these | ✓ | a justified line with a tab justifies after the tab (#284); set per paragraph in Type › Justification… and the Paragraph panel menu (#531); Auto Leading (0% to 500%) and Single Word Justification are set there and in Paragraph Style Options › Justification |
| Hyphenation | per-language dictionaries (~40), zone, limits, capitalized, last word, across columns | Liang patterns: English (trained from the public-domain Moby list), Spanish (Bezos), Portuguese (hyph-pt), Norwegian (hyph-no), Danish (hyph-da), Estonian (hyph-et), Greek (hyph-el-monoton), German 2006 (hyph-de-1996), French (hyph-fr), Italian (hyph-it), Dutch (Tutelaers), Croatian (hyph-hr, Marinović) and 11 Indic languages (Thottingal); zone, limits, exceptions in the user dictionary; Hyphenate Across Column off keeps automatic hyphens off the last line of a column or frame; discretionary U+00AD breaks with both composers regardless of automatic hyphenation and replaces pattern points within its word (#1955) | ~ | other languages don't hyphenate (#87 reported "doesn't work") |
| Spelling | per-language dictionaries | each run in its own language through `craft-proof`: English built in, other languages from installed Hunspell dictionaries or the settings folder's `dictionaries` folder; document/user dictionary, Ignore All, right-click suggestions ([spelling.md](spelling.md)) | ~ | no dictionaries beyond English ship with the app |
| Kerning | Metrics, Optical, manual, none | Metrics, Optical (outline-based: the white between each pair, about 0.87 em above the baseline down to the baseline, pulled towards one target per em, fitted to InDesign's Optical values on ten text faces, `crates/compose/src/optical.rs`), manual, none | ~ | Optical approximates Adobe's algorithm (#181): on the ten fitted faces pairs come within about 9/1000 em RMS and 2.5/1000 em on average (faces left out of a refit: 3.4/1000 em on average). The adjustment does not follow the type size, which InDesign's does (small text opens, display text tightens): 9.5 pt text still sets about 1.5% narrower than InDesign's (#1429). Line breaks are not verified: the kerning tests check pair spacing, not how a frame breaks, and the 15 pt Myriad caption from #181 still sets wider than its frame (332.4 pt in 331.65 pt; InDesign 331.5 pt). Display faces and unusual shapes can still differ |
| Tracking, scale, skew, baseline shift | ✓ | ✓ | ✓ | The tracking after the last glyph of a line hangs past the measure when the line would otherwise overflow, as in InDesign (measured for one left-aligned line; aligned lines that fit are not moved; justified lines shrink flush instead). Only positive tracking hangs: negative tracking after the last glyph still takes room away (InDesign needs the glyph's full advance there), a known difference |
| Character fill and stroke | fill, stroke, tint, weight, stroke aligned to centre or outside | fill, stroke, tints, weight, stroke behind fill (screen, PNG, PDF, IDML `StrokeAlignment`) | ~ | text strokes have no join or miter limit settings (#619 for stroke behind fill) |
| OpenType features | ligatures, discretionary, swash, fractions, ordinals, figures, small caps, stylistic sets, positional forms | through harfrust | ✓ | |
| Variable fonts | axes in Character panel | named instances and free axis values; PDF embeds the instance | ✓ | |
| Leading | auto (120%), absolute, leading model | ✓ | ✓ | CJK leading models in cjk-typography.md |
| First baseline | ascent, cap height, x-height, leading, fixed, min | ✓ | ✓ | |
| Frame fit / overset | baseline of the last line must fit | baseline of the last line must fit | ✓ | same (#180) for horizontal frames; type on a path, vertical frames, frames with footnotes and lines with inline or above-line anchored objects still need the descenders to fit |
| Baseline grid | document grid relative to the top of the page or each page's top margin; frame grids relative to the top of the page, top margin, top of frame or top inset | ✓ | ✓ | |
| Vertical justification | top, centre, bottom, justify, paragraph spacing limit | ✓ | ✓ | with Center and Bottom, lines aligned to the baseline grid move by whole grid steps; with Justify only the first and last lines stay on the grid |
| Text in shaped frames | lines follow oval, polygon and freeform frame outlines, one inset from the outline | ✓ | ~ | concave shapes set one slot per line (the widest); vertical justification and paragraph shading use the frame's rectangle (#646) |
| Columns, span / split columns | ✓ | ✓ | ✓ | split columns within a column (#295); text after a span flows below it (#276) |
| Column rules | ✓ | ✓ (screen, PDF, IDML) | ~ | no stroke types or overprint (#274) |
| Balance columns | ✓ | ✓ (IDML `VerticalBalanceColumns`) | ✓ | evens out the columns of the frame the story ends in, after its last column break (#609) |
| Keep options and breaks | keep with next, keep with previous, lines together, start in next column/frame/page/odd/even | ✓ | ✓ | break characters end paragraphs (#285); the line before a break is a last line (#283) |
| Drop caps, nested, line and GREP styles | ✓ | ✓ | ✓ | |
| Bullets and numbering | lists, levels, formats, restart, across stories | ✓ | ~ | numbering expressions from IDML (#298); Convert Bullets/Numbering to Text missing |
| Tabs | left/center/right/decimal/align-on, leaders, right-indent tab | ✓ | ~ | Tabs panel with a ruler over the text column, and a Tabs section in Paragraph Style Options (#343); wrapping of lines with tabs fixed (#282) |
| Paragraph rules, borders, shading | ✓ | ✓ | ✓ | |
| Balance ragged lines | ✓ | ✓ | ✓ | |
| Optical margin alignment | per story with a size, Ignore Optical Margin per paragraph and style | ✓ (hang table of our own, scaled by the story's size; Story panel; IDML `StoryPreference`, `IgnoreEdgeAlignment`) | ~ | hang amounts are ours, InDesign's unknown (#947) |
| Text wrap | bounding box, shape, jump object/column, wrap sides (text on both sides of an object), contour options, on page items and anchored objects | ✓ | ~ | Alpha Channel contours follow the outline of the image's visible pixels, and Detect Edges contours the outline of its pixels darker than 255 minus the threshold over white (an image over 40 megapixels, or one that can't be decoded, follows the frame's path); Image Path contours follow a path saved in a PSD, JPEG or TIFF image (the clipping path, or the one the Path menu names), and the frame's path when the image has no such path |
| Anchored objects | inline, above line, custom | ✓ | ~ | anchored objects in table cells not drawn (#163) |
| Footnotes, endnotes | ✓ | ✓ | ~ | footnotes don't split across columns yet |
| Type on a path | ✓ | ✓ | ✓ | |
| Vertical text (CJK) | ✓ | ✓ | ~ | see cjk.md |
| CJK composition | mojikumi, kinsoku, aki, tsume, ruby, kenten, warichu, frame grid | most; mojikumi tables kept but not applied; ruby group-only; no frame grid | ~ | cjk.md, cjk-typography.md |
| Arabic / Hebrew | kashida, digits, diacritic positioning, RTL stories and tables | ✓ | ~ | vendor justification presets unsupported; list bullets and multi-column RTL (#100) |
| Missing glyphs and fonts | pink highlight, substitution | ✓ | ✓ | |
| Installed fonts | every activated font, picked up as installed or changed | system font folders; on macOS also fonts that font managers and Adobe Fonts activate; user folders not always found; fonts installed, edited or removed while running found by Type › Reload Fonts, not automatically | ~ | #161, #110, #107, #327, #261, #328 |
| Composition highlights | H&J, keeps, custom tracking/kerning, substituted fonts | ✓ | ✓ | |

Measured from the table above (2026-10-29): 37 rows, 19 ✓, 18 ~, 0 ✗, scoring ✓ = 1 and ~ = 0.5:
**76%**. Every row exists in some form; the ~ rows are where InDesign users will see a difference.

## Remaining effort

| Work | Opus 5.5 h |
|---|---|
| Oracle harness (synthetic stories, IDML exchange, comparison metric) | 20–30 |
| Optical kerning: more faces (display, script, CJK-adjacent Latin) in the fit | 2–5 |
| Frame-fit parity beyond the overset rule (which matches InDesign since #180) | 2–5 |
| Fixing composer differences the harness finds (weights, penalties, glyph-scaling order) | 40–70 |
| Hyphenation patterns for the top 15 InDesign languages (permissive sources) | 20–35 |
| Bundled spelling dictionaries beyond English (licence review per language) | 10–20 (+ owner review) |
| Tabs panel, list conversion commands | 8–15 |
| **Total** | **102–180** |

## Word spacing below the Minimum (measured)

InDesign treats a paragraph's Minimum Word Spacing as a preference, not a limit: a justified line
squeezes its word spaces below it (as far as 25–30% of a space) when the alternative is a much
looser line. Measured black-box from InDesign's PDF output of two documents (about 1,600 and
3,000 justified lines, Palatino, hyphenation off and on), against the IDML they were exported with:

- **Single-line Composer:** a line takes as many words (or word parts at hyphenation points) as
  fit at the Minimum. When that line is looser than Desired, it takes one more word or word part
  instead, squeezing below the Minimum, when the squeeze falls short of Desired by less than 0.19
  times as much as the loose line exceeds it. A hyphenation point that fits is used before any
  squeezing. This reproduces 96.8% (unhyphenated) and 97.6% (hyphenated) of the lines, against
  95.1% and 96.2% with the Minimum as a limit.
- **Paragraph Composer:** each line costs ln(spacing ÷ Desired)², four times that when squeezed,
  and the paragraph takes the breaks with the least total. This reproduces 89% of the paragraphs
  (86–90% on held-out halves), against 75% for Knuth–Plass with the Minimum as a limit.

Preferences › Composition › **Word Spacing below Minimum** chooses between *Never (strict)*, the
default for new documents and for documents opened from IDML, and *When it avoids a very loose
line* (flexible spacing), an opt-in. It is saved with the document. Spaces never go below 20% of
their width. A paragraph with CJK text in it (Chinese, Japanese or Korean, alone or mixed with
Latin) keeps the strict rule with any composer, as does every paragraph set with a Japanese
composer: such text breaks between characters, and the measurements cover Latin text only. Laid out by DesignCraft, the measured dictionary document matches 87.3% of InDesign's lines
exactly (72.5% strict). In the hyphenated document most remaining differences are hyphenation
points: InDesign's English dictionary and DesignCraft's agree on about 60% of the hyphenated words.

## Revision history

| Date | Change | Summary |
|---|---|---|
| 2026-10-16 | minor | Word Spacing below Minimum: flexible line breaks for both composers, measured against InDesign output; an opt-in, strict for IDML |
| 2026-10-10 | major | Created: typography checklist (34 rows), fidelity gap and oracle plan |
| 2026-10-10 | minor | Text wrap: wrap sides and contour types |
| 2026-11-04 | minor | Frame fit: the last line's baseline must fit, as in InDesign (#180); checklist recount |
| 2026-12-08 | minor | Kerning row: Optical fitted to InDesign's values on ten faces (#2517); line breaks and size dependence stated as not matching; optical effort lowered to 2–5 h and the Total re-added (105–185 h) |
