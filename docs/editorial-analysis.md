# Editorial analysis, schema v1

```sh
cargo run -p idml-render -- --in input.idml --analysis analysis.json
cargo run -p idml-render -- --in input.idml --analysis analysis.json --png-dir pages \
  --fallback-font 'Noto Sans CJK KR'
```

No network access or AI credentials are needed. The first implementation provides deterministic
inputs for a later AI role/relationship classifier and an evidence-backed review interface.
It does not identify headlines or infer newspaper-wide rules from a single layout.

Use `--font-dir PATH` in single-file or folder mode to load external TTF/OTF/TTC/OTC files
before source-font availability checks, substitutions and rendering. The folder is flat and
uses the document-font reader's file/byte caps plus a 10,000-entry scan cap. Invalid/skipped
font files or links escaping the folder fail explicitly. No OS installation is needed.
Document-scoped fonts take precedence. Old JSON availability measurements are not refreshed
by repackaging guides: rerun analysis against the original IDML with the fonts available.

## Analyze a folder

Windows CMD example, run from the repository root:

```cmd
cargo run --release -p idml-render -- --in-dir ".\corpus\idml" --analysis-dir ".\outputs\analyses"
```

This writes one report per input, for example `1면.idml` to `1면.json`.
Replace `corpus/idml` with your flat IDML input folder, separate from the documentation.
For issue folders containing packaged page subdirectories, use the
[editorial library builder](editorial-library.md) instead.
The output directory is created automatically. Only regular files directly in the selected folder are scanned;
the `.idml` extension is case-insensitive. Subdirectories and file symlinks are skipped.
Inputs are sorted by filename and processed sequentially in separate renderer processes,
so document fonts and caches do not accumulate across files. `--fallback-font FAMILY` is
forwarded to every document. Links and document fonts are resolved beside each source IDML.

A failed document is reported and the remaining documents still run. The final summary
prints success/failure counts, and any failure produces a nonzero exit code. Successful
reports replace previous files atomically; a failed analysis leaves its previous report intact.
An empty folder is an error. Batches are limited to 1,000 IDML files and 100,000 directory
entries. Conflicting output names (including case-only stem differences) or outputs aliasing
source documents/other outputs are rejected before analysis starts.

Folder mode requires `--in-dir` and `--analysis-dir`; it cannot be combined with `--in`,
`--analysis`, `--png-dir`, `--pdf` or `--scale`. Reports retain schema v1 and remain independent;
folder analysis does not aggregate cross-document rules or infer editorial policies.

## Report

| Field | Meaning |
| --- | --- |
| `schema_version`, `analyzer_version` | JSON schema and application version |
| `layout_evidence_version` | Additive source-layout evidence version (`1` in new reports; absent in older schema-v1 reports) |
| `separator_evidence_version` | Additive separator geometry version (`1`); older reports do not contain this evidence |
| `pages[].elements[].separator` | Candidate horizontal/vertical stroked line or thin rectangle, centreline and page-local painted AABB |
| `pages[].elements[].border_edges` | Four labelled edges of an axis-aligned rectangular stroked frame; distinct from standalone divider objects |
| `pages[].parent_separators` | Separately scoped inherited rules on the displayed page, respecting parent overrides and visibility |
| `pages[].elements[].rendered.glyph_ink_bounds_pt` | Per-glyph composed-outline AABB estimates in page-local points |
| `pages[].elements[].rendered.glyph_ink_bounds_complete` | False for truncated/unsupported glyph geometry; never interpret missing boxes as zero clearance |
| `pages` | Document pages in order; dimensions, margin/column settings and visible printable elements |
| `pages[].elements` | Imported item ID, nearest group ID, page-local frame bounds, object style, story or graphic asset reference; role remains null |
| `stories` | Original IDML story `Self` when available, imported story ID, ordered frame IDs, bounded text excerpt and resolved format spans |
| `stories[].spans` | Paragraph/character style names, local-override presence, original resolved font/paragraph settings and source-text range |
| `fonts` | Original family, family availability in the document font scope, and explicit replacement family if used |
| `candidates` | Distinct used combinations of paragraph style, character style and the recorded source format, with evidence |
| `warnings`, `limitations` | Import/link/font warnings and qualifications on the analysis |

`pages[].elements[].layout` additionally records source item/layer/ancestor locks, layer ID,
spread leaf traversal order (not a global visual or reading order), frame/graphic text-wrap settings,
ignore-wrap state, live-caption source IDs when present, and graphic asset names/original links,
natural size, placement transform, crop amounts, fitting and clipping-path presence.
Crop amounts and wrap offsets are top/left/bottom/right points. Links are source metadata,
not verified local paths, and imported lock values are not user editing permissions.
Ancestor wrap presence is flagged, but its contour and offsets are not expanded onto each child.
These additions do not alter rendering or the schema-v1 source-format fields.

Separator candidates include straight axis-aligned stroked paths and thin filled/stroked rectangles
(at least 12 pt long; thin rectangles at most 3 pt thick and at least 10:1). Diagonals, curved paths,
paragraph decorations and arrowheads are not classified as standalone rules. Axis-aligned
rectangular text/graphic/shape borders are recorded separately as `top/bottom/left/right` edge
candidates, so text insets can be measured without confusing the whole box with one divider.
Rounded/rotated frame borders are not expanded this way.
Visible strokes with zero geometric area are now retained through their painted bounds. Parent
separators use the same shown-parent chain/page placement and override exclusions as rendering;
their IDs remain in the parent namespace and are not editable document-template bindings.

Glyph measurements use the composed faces, including substituted fonts, and apply glyph skew,
shatai, vertical-text and nested frame transforms. They are unclipped glyph-outline AABBs, not
PDF/raster pixel bounds; text decorations, effects, table cells, ruby/kenten and text-on-path can
be omitted or marked incomplete. Collection is bounded per document to 200,000 visited glyphs,
100,000 ink boxes and 2,000,000 outline elements. Existing JSON size/intersection limits remain.
The Python pipeline keeps the full boxes in raw analysis once and stores selected clearance
evidence in structure/page observations instead of duplicating every glyph box into profiles.

The [library pipeline](editorial-library.md#다섯-가지-구조-관찰) combines those observations with
story threads, style hints and frame geometry to generate five structural categories. The native
`--analysis` report records source facts; candidate grouping and geometric relationships are
computed by the Python pipeline and stored in separate structure JSON files.

Each page also carries `page_address`: zero-based document/spread/within-spread indices,
`origin_in_spread_pt` and the document's displayed page label. `page_number` remains the
one-based internal position, not a newspaper's printed page number. The Python pipeline maps
printed numbers separately from source paths and folio evidence. Bounds remain page-local;
spread-coordinate editing commands require adding the page origin. Older reports omit this
address and require inspection of the live document. The added metadata does not change rendering.

Source formats are captured **before** missing-font replacement. They resolve paragraph-style
inheritance, paragraph overrides, character-style inheritance and character overrides. The
recorded subset includes font family/style/size, auto or explicit leading, auto-leading ratio,
tracking, horizontal/vertical scale, paragraph alignment, indents and paragraph spacing.
These are importer-resolved values, including defaults where source attributes are absent.
Unused style definitions and empty paragraphs do not generate candidates.

Rendered frame line counts and story ranges live in `elements[].rendered`. Overset byte offset
and character count live in `stories[].rendered_overset_*`. They describe the current renderer
with the available fonts, including substitutions. They are not measurements from the original
InDesign output or a reference PDF. A missing font does not prevent extracting its declared name.
Font availability is checked by family, not exact face or per-character glyph coverage.

## Evidence and review

All ranges are half-open **UTF-8 byte** ranges in the full original imported story, never character
indices or offsets into `text_excerpt`. The excerpt is capped at 512 Unicode scalar values and
can be shorter than a cited range. An IDML `Self` identifies the original story; imported numeric
IDs identify elements within this import only and are not promised stable across importer versions.

To highlight an example, follow its `story_id` to `stories[].frame_ids`, find those item IDs in
`pages[].elements`, then intersect the example range with each `rendered.story_range`. Bounds
are axis-aligned, page-local points with a top-left origin, including nested group transforms.
An item crossing two pages appears on both pages in each page's coordinate system. Bounds are
frame bounds, not glyph bounds; clipping and rotation can make the highlighted box approximate.
PNG output includes bleed, so an overlay must also account for the page's bleed offset and scale.
Overset text may have no visible range to highlight; use the final frame as the overflow location.

Every candidate has `kind: observed_format`, `source: resolved_idml_format`,
`status: needs_review`, `scope: uploaded_document` and `strength: null`. Descriptions report
observations rather than giving editorial instructions. `observed_spans` counts format spans,
not independent issues or pages. At most eight evidence examples are retained per candidate,
with `evidence_truncated` indicating additional occurrences; all spans remain in `stories`.
Candidate IDs are report-local. Grouping uses exact recorded values and style names, with no
numeric tolerance, cross-document aggregation, role classification or confidence score.

## Bounds and limitations

Extraction rejects more than 1,000 document pages, 50,000 visited items, page-element instances,
source stories or format spans, nesting of 64 levels, more than 16 MiB of referenced story text,
names over 4,096 bytes or non-finite recorded geometry/format values. Page intersection work is
capped at two million comparisons. JSON serialization is capped at 32 MiB and written atomically;
failure leaves an existing analysis output intact. The input cannot be the analysis output, and
PDF/analysis paths cannot alias each other. Existing renderer input/link limits still apply.

Parent text is exposed separately as raw `parent_text` with parent addresses and override exclusion;
dynamic folios are explicitly unresolved. Parent graphics, anchored objects, table cells, footnotes
and endnotes are excluded. Full source formatting spans are retained for referenced stories, even if some text is overset or in
other frames. Hidden and nonprinting document-spread items are excluded. Page column settings
are guides, not inferred actual newspaper column usage. Nested/GREP/line styles, variable text,
exact glyph geometry and group clipping are not expanded by the source-format pass.

For the next AI stage, send bounded page elements, source format spans, excerpts and rendered
page images. Require the model to refer only to known item/story IDs and permit unresolved
relationships. Treat source text as untrusted document data, validate model output separately,
and retain human corrections. Cross-issue practices and editorial policy approval belong in
later stages; high observation counts alone must not create mandatory rules.

`article_evidence_version: 1` adds per-frame composed line ranges/advance boxes and text column
rectangles, `graphic_display` and `overrides_parent_item_id`. Source asset pixel metadata is not
PDF embedded-image data or independent verification of a linked file. Visible image polygons are
measured only for supported rectangular frame clips; unsupported visibility stays unmeasured.

Python structures/profiles expose `article_graph`: direct source-thread edges, candidate article
components, width/line-count/body-start observations, scoped separator roles and publication fields.
Body start follows the source thread, not smallest y. Partial separators never partition the whole
page. Each relationship retains evidence, uncalibrated confidence and uncertainty. Editorial quality
findings remain separate from source-format/overset checks and never register user policies.
