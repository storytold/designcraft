# CJK typesetting plan

> **Last reviewed:** 2026-10-10 · **Last updated:** 2026-12-19 · **Change:** minor (grid tracking) · **Target:** Adobe InDesign 2026

Goal: the Chinese, Japanese and Korean typesetting that InDesign offers with its East Asian
feature set (the "Japanese/CJK" feature set, `Feature Set Locale Setting` 257), so that a
DesignCraft document can be set to the standard of a Japanese, Chinese or Korean publisher,
round-trip through IDML, and export correct PDF and EPUB.

It builds on the CJK import and composition described in [cjk-typography.md](cjk-typography.md)
(composite fonts, kinsoku sets, aki, tsume, jidori, hanging punctuation, em alignment and leading
models, kenten characters, tate-chu-yoko offsets, preserved mojikumi tables) and plans what
remains.

## Sources (clean-room)

Behaviour comes from public specifications, not from InDesign's implementation:

- W3C *Requirements for Japanese Text Layout* (JLREQ): character classes, line composition,
  spacing (aki), line breaking (kinsoku), ruby, kenten, warichu, tate-chu-yoko, grids.
- W3C *Requirements for Chinese Text Layout* (CLREQ) and *Korean* (KLREQ): punctuation placement
  for Simplified and Traditional Chinese, Korean word-based line breaking.
- JIS X 4051 (published standard; JLREQ follows it).
- OpenType: `vmtx`/`vhea`/`VORG`, `BASE`, the `vert`/`vrt2`/`vkrn`/`vpal`/`palt`/`halt`/`vhal`,
  `locl`, `ruby`, width (`fwid`/`hwid`/`pwid`/`qwid`/`twid`) and form (`jp78`/`jp83`/`jp90`/`jp04`,
  `trad`, `expt`, `nlck`, `hojo`) features.
- The published IDML specification for attribute names and values.

InDesign itself is only observed black-box (feature names, which options exist); no wording,
presets or tables are copied. Our default mojikumi and kinsoku tables are built from JLREQ.

## Where we are (2026-10)

| Area | State |
|---|---|
| Vertical text, upright CJK, rotated Latin | done: story direction per story (frames of a thread agree; IDML `StoryOrientation`); glyphs turned by transforms; arrow keys follow the vertical lines |
| Vertical metrics and shaping | done: upright runs shaped top to bottom (`vert`; `vkrn`/`vpal` when asked) with `vmtx`/`VORG` advances and origins, centred on the ideographic em box (`BASE`, else OS/2); turned runs shaped horizontally, without `vrt2`; Horizontal Kana (`hkna`) takes the vertical kana (`vkna`) in upright runs. Default location of variable fonts only (no `VVAR`) |
| Kinsoku | named (hard, soft, Chinese, Korean) and custom kinsoku sets, bunri-kinshi, rensuuji, hanging punctuation (regular, force); without a set, fixed no-start / no-end lists and a break anywhere between CJK characters; kinsoku type (push in / push out priorities) kept but not applied |
| Korean line breaking | at spaces (Hangul everywhere, hanja in Korean text); per-paragraph character-based breaking (`koreanCharBreaks`); DesignCraft-only, not in IDML; no automatic hyphens in a paragraph with at least as many Hangul letters as ASCII Latin ones, whatever its language setting, and none invented inside a space-delimited token holding Hangul, kana or Han or reading as an address (URL, e-mail, domain, rooted or drive path) (#1688) |
| Mojikumi | applied in composition: the built-in base sets (line end half-width, line end one em, Simplified and Traditional Chinese) and the document's tables with their override rows, kept through IDML; the Mojikumi Set menu offers the built-in sets and the document's; Preflight notes tables it can't apply. In the Japanese sets consecutive punctuation closes up (JLREQ 3.1.4: 」。, 「『 touch; 」・ a quarter em, 」「 half an em apart). Still open: 、・ and ・・ take the sum of both blanks in JLREQ (Table 1 notes) |
| Aki, tsume, jidori | done ([cjk-typography.md](cjk-typography.md)) |
| Character alignment, leading model | em box top / centre / bottom, ICF top / bottom (`BASE` `icft`/`icfb`, else the em box inset by 5%), roman baseline; aki above / below, centre (centre down as centre); under aki below a line's leading is the space to the line below it; with the Japanese composers (`Composer::Japanese`, `JapaneseSingleLine`, IDML `HL Composer J` / `HL Single J`), the others set lines baseline to baseline on the Roman baseline |
| Tate-chu-yoko | manual, with offsets; auto tate-chu-yoko of short digit runs (with roman letters when asked) in vertical text, narrowed to fit the em (`type.autoTateChuYoko`, IDML `AutoTcy`, `AutoTcyIncludeRoman`); manual groups of 3+ digits overflow the em; mojikumi spaces a group as one ideograph |
| Ruby | group and per-character (jukugo) ruby; alignment (shoulder, centre, end, justify, JIS 1-2-1, equal aki, 1 ruby-character aki); above/right or below/left with offsets; font, size (½ by default), scales, OpenType `ruby` glyphs, auto tate-chu-yoko of digits; overhang onto kana and punctuation; parent spacing and automatic narrowing when the ruby is longer; flush with the line edge (a group stays on the line of each neighbour its ruby overhangs, so the reserved spacing holds at line edges); set beyond kenten on the same side; fill, stroke, tint, weight, and overprint in Overprint Preview; every setting through `type.ruby` and IDML; Ruby Adjusts Leading (`rubyAdjustLeading`, a DesignCraft setting without an IDML counterpart) makes the line grow by the room the ruby needs above or below in horizontal text, otherwise ruby never changes leading; PDF export writes the overprint |
| Kenten | the kinds and a custom mark (up to 8 characters) in its own font; size, x/y scale, distance, above/right or below/left, centred or at the character's start; fill, stroke, tints, weight, and overprint in Overprint Preview (`type.kenten`, IDML `Kenten*`). The character set (input mode) is kept, not converted; PDF export writes the overprint |
| Shatai | magnification, angle, adjust rotation and adjust tsume on screen, in PDF, outlines and type on a path (`type.shatai`, IDML `Shatai*`) |
| Rotate roman, roman word break | half-width characters upright in vertical text (`type.rotateRoman`, IDML `RotateSingleByteCharacters`); breaks between Latin, Greek or Cyrillic letters without a hyphen (`type.romanWordBreak`, IDML `AllowArbitraryHyphenation`) |
| Grid alignment | against the baseline grid: roman baseline, em box top / centre / bottom, ICF top / bottom; first line only; gyoudori (auto or N grid lines) and paragraph gyoudori (`type.gridSettings`, IDML `GridAlignment`, `GridGyoudori`, `ParagraphGyoudori`). In a frame grid story (`Story.frame_grid`) the grid's rows replace the baseline grid: each reference sits on its place in the row (top, centre, bottom, the cell's roman baseline; ICF Top/Bottom put the em box edge on the cell's ICF), a line takes the first band of rows whose reference is at or below its natural one, and auto gyoudori takes the rows its em box needs. Under an Ascent or Em Box Height first baseline the first line starts with its em box at the frame top, so it is on the first row whatever the face's ascender; a first-baseline minimum larger than that moves it to a lower row. A line's place in the row doesn't change which rows the next paragraph can take, whatever its own reference. An empty paragraph takes the rows its paragraph mark's em box needs. Vertical justification moves grid-aligned lines by whole rows (Top, Center, Bottom); Justify keeps the first and last lines on rows and spreads the lines between them evenly, off the rows. With Bottom and Justify the last line takes the last row that holds its em box, so its descenders may hang below the frame (InDesign, observed); lines off the rows keep them inside, as in a plain frame. The columns under a spanning paragraph and the sub-columns of split paragraphs all start after the rows of the line above them. Horizontal frames only; vertical frames have no baseline grid or frame grid rows, and type on a path in a frame grid story follows neither grid. Drop caps don't follow the rows yet. Differences from InDesign (observed): it compares a first-baseline minimum with the row's bottom edge, here the line's reference point is compared (up to 0.12 em apart); with gyoudori given it moves the first block down by half rows for a minimum and keeps a Fixed first line on the first row, here the block takes the first rows whatever the first baseline. Grid tracking (paragraph `cjkGridTracking`, IDML `CjkGridTracking`) grows each full-width character's em by the grid's character aki, with the glyph centred and the line's first and last glyphs on its edges, so text at the grid's size lands on the cells; a tate-chu-yoko group is tracked as one character, and tracking and letter spacing stay as they are; the symbols a Japanese face sets full-width (※ … ① ★ ○ → Ⅱ) are tracked, Latin, half-width kana and the dash U+2014 are not; mojikumi aki grow with the em; no effect outside a frame grid. A punctuation mark set half-width takes half the aki, as in InDesign, but its ink can sit up to a quarter of the aki from where InDesign puts it. No commands, IDML or display of frame grids yet |
| Composite fonts | done: model, `style.compositeFont.*`, shaping, IDML, font list, replace and Preflight; no dialog |
| Languages | Japanese, Korean, Simplified and Traditional Chinese reach the shaper (`locl`), font fallback, line breaking and typographer's quotes; IDML language names are kept as written; locale codes (`ja_JP`, `ko-KR`, `de_DE_2006`) are their language and region, and Chinese is also recognised in its common spellings ("Simplified Chinese", "Chinese (Traditional)", `zh_CN`, `zh-Hant`) |
| Missing glyphs | as in InDesign: characters the applied font lacks are drawn as its missing-glyph box (screen and PDF; an empty one shows as a drawn box on screen and prints as nothing) and listed by Preflight; the document setting Draw Missing Glyphs from Fallback Fonts (Preferences › Composition, off in new documents and IDML imports, on in documents saved before it existed) draws them from fallback fonts instead |
| Font menus | Western families first, then Japanese, Simplified Chinese, Traditional Chinese and Korean groups (from the font's `meta` languages, CJK family names, OS/2 code pages, else its coverage); CJK families under their native names unless Preferences › Type › Show Font Names in English; the order is recalled from InDesign, not observed |
| CJK fonts | Japanese faces (Shippori Mincho first) from the optional craft-fonts build input, in the font menus for users to apply; fallback by language (with fallback fonts on) (Japanese: the craft-fonts faces, then system fonts; Simplified and Traditional Chinese, Korean: system fonts); document fonts: the fonts of a `Document Fonts` folder beside an opened file belong to that document (composition, export, font menus), ahead of installed fonts of the same name, and are forgotten when it closes; Package copies every font file that draws text, fallback fonts included (licence permitting). Font files stay in memory for the session (reopening a document reuses them); on the web they come with a package folder or zip handed over |
| Interface | Preferences › Type › Show CJK Features (`cjkFeatures`; until set, on for a Japanese, Chinese or Korean interface) shows the CJK-only menu items (Type › Tate-Chu-Yoko, Ruby…, Kenten, Warichu); layout, IDML and commands work either way |
| Measurement units | Q (級) and H (歯) are 0.25 mm units in `geom::units`: parsed as `13Q`, `22H` or `12ha` (any case), converted, formatted (`13 Q`, `22.5 H`) and round-tripped, and Preferences lists both. With Show CJK Features the ruler menus offer H (歯) only, as the Japanese edition's ruler list does (#1357); 級 (Q) is a text-size unit, not a ruler unit. The English menus stay as #1074 left them, and a document already in Q or H keeps its unit. The Japanese interface names the units (級, 歯, ポイント, ミリメートル…). Length-typed text fields still read a bare number in points (#1359) |
| Everything else below | missing |

Known bugs to fix first:

- A justified CJK line has no stretch except Single Word Justification.

## Architecture

### Character classes

A `cjk::class_of(char, &Context) -> Class` in `designcraft-compose` with the JLREQ classes
(opening brackets, closing brackets, hyphens, dividing punctuation, middle dots, full stops,
commas, inseparable characters, iteration marks, prolonged sound mark, small kana, prefixed and
postfixed abbreviations, full-width ideographic space, hiragana, katakana, math symbols and
operators, ideographs, Western characters, numerals, ruby bases, warichu brackets, …). Language
and the paragraph's punctuation style decide the ambiguous ones (e.g. Chinese full-width
punctuation centred vs corner-placed).

### Spacing: mojikumi

A *mojikumi set* is a table indexed by (class before, class after) giving the space between them
as a min/optimum/max triple in em fractions, plus line-start and line-end rules. Sets are
document resources (`Styles::mojikumi_tables`, read from and written to IDML with their override
rows), referenced by name from the paragraph's `mojikumi`, and applied in composition. We
ship a few built-in sets derived from JLREQ (no line-start indent, one-em indent, half-width
punctuation, full-width punctuation…), all original data, for the IDML built-in names.

Shaping keeps the glyphs' own advances; mojikumi is applied after shaping as *aki* glue between
glyphs: a full-width bracket's empty half becomes negative aki (compression) and the composer
can widen or narrow each gap within its range. This keeps `palt`-style proportional fonts
working (tsume removes the side bearings before mojikumi runs).

### Line breaking: kinsoku and the Japanese composer

- Kinsoku sets (`doc::cjk::Kinsoku`: characters not allowed at line start, at line end, that may
  hang, and inseparable pairs), the paragraph's set, hanging (none / regular / force),
  bunri-kinshi and rensuuji are in place: they constrain breaks in both breakers. Remaining: the
  built-in hard and soft sets from JLREQ's classes (today's named sets are common punctuation
  lists), and the kinsoku type (push in first / push out first / push out only / prioritise the
  adjustment amount), which needs the Japanese composer's push-in and push-out candidates.
- The Japanese composers (`Composer::Japanese`, `Composer::JapaneseSingleLine`) break lines as
  the Western ones do. In `breaker::items` they are to emit:
  - boxes per glyph,
  - mojikumi glue between glyphs with priority tiers (compress punctuation first, then
    expand inter-ideograph space, then Western/CJK spacing, then letter-spacing),
  - kinsoku penalties (infinite inside prohibited pairs; push-in candidates scored by
    compression needed),
  - hanging punctuation as zero-width boxes allowed past the measure.
  Knuth–Plass already takes tiered stretch (`TIER_COST`), so this plugs into `kp_pass`.
  The spacing the mojikumi table allows to be closed up is taken first, at no cost: a line that
  fits by squeezing within the table is not a tight line. This covers the table's shrink between
  characters, at the line start and at the line end, up to the squeeze the line can take. Between
  characters, glyphs with a locked advance do not count, nor does a gap on a word space (an
  ideographic space set as one included): its shrink is not in the line's shrink. The squeeze is
  not free under push out first or only (InDesign 20.4.1 ends the line before the character there,
  even where the line could close up to take it in), nor in a paragraph without CJK text, whose
  breaks the kinsoku type leaves alone. It is not yet limited to punctuation (whether InDesign
  does so is unverified).
- Justification in `layout_line` distributes by the same tiers; the last line follows the
  paragraph's last-line alignment; CJK lines justify by default (JLREQ).
- A justified Japanese or Chinese line with no word space, set without a mojikumi table, is rated
  by the space it leaves, so the Knuth–Plass composer takes the fuller line instead of treating a
  line with nothing to stretch as hopeless. Lines with a mojikumi table, a word space or Hangul
  keep the tiered rating: the table limits what the characters take, and layout puts what the
  mojikumi and letter spacing cannot take into the word spaces.
- Korean: the Japanese composer with word-based breaking (spaces) by default; per-paragraph
  option for character-based breaking.

### Vertical text, properly

- Read `vmtx`, `vhea`, `VORG` and the ideographic em box (`BASE` `ideo`/`idtp`, else OS/2 typo
  metrics). `FontFace` gets `v_advance(gid)`, `v_origin(gid)` and `em_box()`.
- Shape upright runs with direction `TopToBottom` so `vert`, `vkrn` and `vpal` apply and the
  shaper reports vertical advances; rotated (Latin) runs stay horizontal and turn as a whole.
  `vrt2` only for runs that are rotated, never with an extra turn.
- Glyph placement in vertical lines uses the vertical origin, not a guessed centre.
- Story direction per story (IDML `StoryOrientation`); frames of one story agree.
- Arrow keys and carets follow the vertical line direction.

### Annotations and inline structures

All set after line layout like today's ruby, but able to affect line height:

- **Ruby Adjusts Leading**: done. The line's leading grows by the room the ruby needs above (or below) the parent, so a large, offset or below ruby no longer overlaps the neighbouring line; the setting is off by default, native to DesignCraft (IDML has no counterpart) and horizontal text only. Every other ruby setting is in the table above.
- **Warichu**: an inline run set in 2+ smaller lines inside one line height, with size, line
  spacing, alignment and breaking rules. Type › Warichu (`type.warichu`) does this after the
  line is broken: the run is scaled and stacked, and the rest of that line closes up. It does
  not pull more characters onto the line. The first small line keeps at least
  `WarichuCharsBeforeBreak` glyphs and the last at least `WarichuCharsAfterBreak`; the glyphs
  are split so those lines are as close in width as the minimums allow. Line spacing of 0 keeps
  the baselines one small em apart, a positive value adds to that em, and a negative value
  tightens it down to a shared baseline. The caret, the selection, and hit testing follow the
  small line the character sits on, and Up and Down move between those lines before leaving the
  parent line. Underlines follow the small baseline. Right-to-left and tate-chu-yoko runs are
  left as body text. IDML reads and writes `Warichu`, `WarichuLines`, `WarichuSize`,
  `WarichuLineSpacing`, `WarichuAlignment`, `WarichuCharsBeforeBreak` and
  `WarichuCharsAfterBreak`.
- **Tate-chu-yoko**: scale-to-fit-em for manual groups, rensuji (offsets and automatic TCY are
  there).
- **Character rotation**.
- **Leading model**: centre down as its own model.

Jidori, tsume, aki before and after, em-box alignment and the other leading models are in place
([cjk-typography.md](cjk-typography.md)).

### Grids

- **Layout grid** (per page / parent): character size, characters per line, lines per column,
  columns and gutter, origin; drawn like the baseline grid; snap target.
- **Frame grids**: text frames that show a character grid (horizontal or vertical), with a
  character count, named grids as document resources (font, size, scale, aki between characters
  and lines, alignment, view options), grid alignment of paragraphs (em-box centre, ICF top/bottom,
  roman baseline, gyoudori: lines spanning N grid lines), grid tracking.
- Frame Grid tools (horizontal and vertical) and Object › Frame Type (text frame ↔ frame grid).

### Fonts

- **Composite fonts** (a named font made of a base font plus fonts for character sets, with size,
  baseline, x/y scale and centre adjustments) are resolved before shaping, read from and written
  to IDML and listed, replaced and preflighted by their member fonts; PDF embeds the member fonts.
  Remaining: the Composite Fonts dialog, and the predefined character classes (kanji, kana,
  full-width symbols, punctuation, Latin, numerals) beside custom sets.
- **Missing glyphs**: InDesign doesn't substitute fonts per character: a character the applied
  font lacks shows as the font's missing-glyph box, prints that way and is a Preflight error.
  DesignCraft does the same, with a document setting (Draw Missing Glyphs from Fallback Fonts)
  that draws such characters from fallback fonts instead.
- **Language-aware fallback** (when that setting is on): Japanese, Simplified Chinese, Traditional
  Chinese and Korean each have their own fallback chain of system fonts (Japanese: the craft-fonts
  Japanese faces first); `locl` follows the character language (IDML language names).
- **No CJK fonts in the repo.** CJK fonts are large (15–25 MB each even subset) and documents
  should name the fonts they use. The Japanese UI and document faces come from the optional
  craft-fonts build input when DesignCraft is built with it (release builds are).
- **Document fonts**: fonts in a `Document Fonts` folder beside an opened `.designcraft` or
  `.idml` file are available to that document only, ahead of system fonts, and unloaded when it
  closes. File › Package copies the document's fonts into the package's `Document Fonts` folder
  (font licences permitting: OS/2 `fsType` restricted-licence fonts are listed, not copied), so a
  packaged CJK document opens with its fonts on another machine. On the web, which can't look beside a file, the package comes whole: File › Open Package Folder… or a dropped package folder, a zipped package through Open… or a drop, or Find Font's Choose the Document's Folder… for a document opened by itself (`file.openPackage`, `font.loadDocumentFonts`).

### Editing and output

- Find/Change: kana-sensitive and width-sensitive matching; full/half-width and
  hiragana/katakana conversion (Type › Change Case).
- Numbering styles: kanji, full-width, circled, parenthesised.
- Typographer's quotes per language (Simplified/Traditional Chinese, Korean).
- Character count (Info panel) by CJK conventions.
- EPUB/HTML: `writing-mode: vertical-rl`, `<ruby>`, `text-combine-upright`, `text-emphasis`.
- PDF: correct `ActualText` for ruby/warichu; vertical glyph placement as above.
- IDML: every attribute below, import and export, round-trip tested.

## Feature set (UI)

Preferences › Type gets a *Feature Set* choice (Western, CJK). CJK shows the East Asian
controls in the Character and Paragraph panels, styles dialogs and menus (Kinsoku, Mojikumi,
Composite Fonts, Named Grids, Layout Grid), makes the Japanese composer the default for new
documents and offers the frame grid tools. Western hides them; documents keep their settings
either way (opening a CJK document in Western mode loses nothing). Every feature stays reachable
as a command regardless of the feature set (agents, MCP).

## IDML attributes to support

Already read and written: `KentenKind`, `KentenCustomCharacter`, `KentenFont`, `KentenFontStyle`,
`KentenFontSize`, `KentenXScale`, `KentenYScale`, `KentenPlacement`, `KentenPosition`,
`KentenAlignment`, `KentenCharacterSet`, `KentenFillColor`, `KentenStrokeColor`, `KentenTint`,
`KentenStrokeTint`, `KentenWeight`, `KentenOverprintFill`, `KentenOverprintStroke`,
`ShataiMagnification`, `ShataiDegreeAngle`, `ShataiAdjustRotation`, `ShataiAdjustTsume`,
`RubyFlag` (written as `1`), `RubyString`, `RubyType`, `RubyAlignment`, `RubyPosition`,
`RubyXOffset`, `RubyYOffset`, `RubyFont`, `RubyFontStyle`, `RubyFontSize`, `RubyXScale`,
`RubyYScale`, `RubyOpenTypePro`, `RubyAutoTcyDigits`, `RubyAutoTcyIncludeRoman`,
`RubyAutoTcyAutoScale`, `RubyOverhang`, `RubyParentOverhangAmount`, `RubyParentSpacing`,
`RubyAutoAlign`, `RubyAutoScaling`, `RubyParentScalingPercent`, `RubyFill`, `RubyStroke`,
`RubyTint`, `RubyStrokeTint`, `RubyWeight`, `RubyOverprintFill`, `RubyOverprintStroke`;
paragraph `AutoTcy`, `AutoTcyIncludeRoman`, `RotateSingleByteCharacters`,
`AllowArbitraryHyphenation`, `GridAlignment`, `GridAlignFirstLineOnly`, `GridGyoudori`,
`ParagraphGyoudori`; the `Warichu*` attributes;
`Tatechuyoko`, `TatechuyokoXOffset`, `TatechuyokoYOffset`, `Jidori`, `Tsume`, `LeadingAki`,
`TrailingAki`, `CharacterAlignment`, `LeadingModel`, `GlyphForm`, `OTFProportionalMetrics`,
`OTFHVKana`, `OTFRomanItalics`; paragraph `KinsokuSet`, `KinsokuType`, `KinsokuHangType`,
`BunriKinshi`, `Rensuuji`, `MojikumiTable`, `TreatIdeographicSpaceAsSpace`; resources
`KinsokuTable`, `MojikumiTable`, `CompositeFont`, `StoryPreference` direction; paragraph
`CjkGridTracking`.

Character: `Rensuji`, `CharacterRotation`.

Paragraph: `Composer` (the Japanese composers), `ScaleAffectsLineHeight`.

Resources: `MojikumiTableSet`, `NamedGrid`, layout grid and frame grid preferences,
`StoryPreference` orientation.

Exact names and enumerations are checked against the IDML specification as each phase lands.

## Phases

Each phase lands as reviewable commits with tests (compose tests for layout, engine tests for
commands, IDML round trips, a rendered sample page) and `cargo xtask ci`.

| # | Phase | Contents | Estimate (agent hours) |
|---|---|---|---|
| 1 | Foundations | language passed to the shaper (`locl`); Simplified/Traditional Chinese and Korean languages; language-aware CJK fallback; document fonts folder; Korean word breaking; `vmtx`/`VORG`/em box and vertical shaping; story-level direction; vertical caret keys | 12–17 |
| 2 | Japanese composer | character classes; mojikumi applied (built-in sets and the document's tables) as aki glue; JLREQ kinsoku sets and kinsoku types (push in / push out); Japanese paragraph and single-line composers; CJK justification and last line; Chinese punctuation styles; IDML | 20–30 |
| 3 | Inline CJK | full ruby, kenten options, warichu, auto TCY and scale-to-fit, rensuji, shatai, character rotation, ICF alignment from the font; IDML | 20–30 |
| 4 | Grids | layout grid, frame grids and tools, named grids, grid alignment and gyoudori, grid tracking, character count; IDML | 20–30 |
| 5 | Fonts | Composite Fonts dialog and predefined character classes; CJK OpenType features in the OpenType menu | 5–8 |
| 6 | Editing and output | kana/width-sensitive Find/Change, width and kana conversion, CJK numbering, quotes, EPUB/HTML vertical text and ruby | 10–15 |
| 7 | Feature set UI | Preferences › Feature Set, panels and dialogs for every attribute, Japanese defaults for new documents, translations | 15–20 |

Total: roughly 100–150 agent hours.

### Phase 1 in detail

1. `CharProps.language` reaches `designcraft_fonts::shape` (harfrust buffer language) and the
   word cache key; tests: a font with `locl` for JAN vs ZHS draws different glyphs for U+76F4.
2. Language list: "Chinese: Simplified", "Chinese: Traditional", "Korean", "Japanese" (IDML
   names), with quotes and spelling/hyphenation off for them.
3. Fallback chains by language in `FontDb::fallback_for` (system fonts per platform; the
   craft-fonts Japanese faces first for Japanese); tests with stand-in fonts and a fake catalog.
4. Document fonts: opening a document loads the fonts in its `Document Fonts` folder for that
   document; Package copies used fonts there (licence permitting) and reports the ones it
   couldn't copy; tests with a synthetic package folder.
5. Korean: `cjk_break_between` doesn't break between Hangul syllables unless the paragraph asks
   for character breaking; test with a Korean sentence.
6. `FontFace::v_advance/v_origin/em_box` from `vmtx`/`vhea`/`VORG`/`BASE`; upright glyphs in
   vertical lines use them; tests against synthetic fonts with and without `vmtx` (without, the
   em box), and Shippori Mincho's tables when built with craft-fonts.
7. Upright runs shaped top-to-bottom (`vert`, `vkrn`, `vpal` apply); `vrt2` never on turned
   runs; test that a full-width comma takes its vertical form and position.
8. Story direction at story level (frames of a story agree; IDML maps both ways); arrow keys move
   along the vertical line.

## Decisions

Each follows what an InDesign user expects.

1. **Feature set gating.** East Asian controls are hidden in the Western feature set and shown in
   the CJK feature set, as in InDesign. Every feature stays reachable as a command either way.
2. **Korean line breaking** is word-based by default (KLREQ), with a per-paragraph option to break
   between syllables.
3. **PDF vertical text** keeps transformed horizontal glyphs (correct-looking, copyable via
   ActualText) rather than vertical CID fonts (`Identity-V`).
4. **No CJK fonts in the repo**; documents carry theirs in `Document Fonts`, scoped to the
   document as in InDesign. DesignCraft embeds Japanese UI and document faces only when built with
   the optional craft-fonts input (release builds are).
5. **Package copies every font that draws text**, fallback fonts included (when the document
   draws missing glyphs from them), so a package reproduces what is on screen.
6. **Korean fallback is serif first** (Myungjo), as Chinese and Japanese fall back to Song and
   Mincho: the serif faces CJK editions of layout software default to.
7. **Language names on IDML import** accept the common spellings of Simplified and Traditional
   Chinese, since the exact names InDesign writes are unconfirmed without a sample file.
8. **Missing glyphs** are drawn as the font's box and reported, as in InDesign; drawing them from
   fallback fonts is a per-document choice, on only for documents saved before it existed.

## Revision history

| Date | Change | Summary |
|---|---|---|
| 2026-12-19 | minor | Grid tracking in frame grids, from InDesign observed black-box |
| 2026-12-18 | trivial | Frame grids: Bottom and Justify end on the last row, descenders below the frame (InDesign, observed) |
| 2026-12-18 | trivial | Frame grids: split sub-columns start after the rows above them; an empty last line of a paragraph-gyoudori block measures from its mark; the first-baseline minimum, Justify and type on a path noted; differences from InDesign for a first-baseline minimum recorded (observed) |
| 2026-11-29 | trivial | Mojikumi spaces a tate-chu-yoko group as one ideograph, from InDesign observed black-box (#2104) |
| 2026-11-28 | trivial | Frame grids: Center leaves the odd free row after the lines (InDesign, observed); an empty paragraph takes its roman baseline and ICF from its mark's face; every column under a spanning paragraph starts after its rows |
| 2026-11-27 | trivial | Frame grids: an empty paragraph takes its mark's rows; vertical justification by whole rows (InDesign, observed) |
| 2026-11-11 | trivial | Frame grids: the first line on the first row, a row kept between paragraphs of different references; drop caps noted |
| 2026-10-29 | minor | Grid alignment: frame grid rows (horizontal), from InDesign observed black-box |
| 2026-10-22 | minor | Measurement units row: H (歯) in the ruler menus with Show CJK Features (Q is a text-size unit), Japanese unit names, parsing/formatting coverage (#1357) |
| 2026-10-22 | minor | Ruby Adjusts Leading: the line grows by the room the ruby needs (off by default, horizontal text, no IDML counterpart) |
| 2026-10-18 | minor | Mojikumi is applied (since #129); consecutive punctuation closes up in the Japanese sets |
| 2026-10-10 | trivial | Reviewed in the full re-measure; status line and this table added; summarized in [typography-parity.md](typography-parity.md) and [localization-parity.md](localization-parity.md) |
| 2026-10-10 | minor | Updated (see git history) |
| 2026-10-06 | major | Created: CJK typesetting plan and status (the Japanese/CJK feature set) |
