# Known gaps

- Web uploads default to 2 GiB per file, 8 GiB expanded per package and 2 GiB per
  expanded file; operators can adjust these and the 900-second transfer deadline
  through environment variables. Extraction still limits packages to 512 entries and
  refuses outer ZIP64 layouts. Upload spooling, original and extracted copies require
  adequate work-volume disk space; native parser/render budgets remain separate.

- Article/photo ZIP import supports TXT (UTF-8, BOM-marked UTF-16 or CP949), DOCX,
  HWP 5.x and HWPX body text with PNG/JPEG photo files. It does not reconstruct document
  formatting, table layout, equations or embedded artwork; photos must be separate files.
  HWP 3.x, encrypted/distribution/DRM HWP files and PDF OCR are unsupported. Titles start
  from filenames; reporter, subtitle and captions require review. Photo association uses
  the nearest manuscript folder or matching filenames, never semantic ownership; ambiguous
  photos stay unassigned and are reported. Imports are atomic, limited to 64 manuscripts,
  16 MiB per manuscript, 200,000 characters per article and 2,000,000 characters per ZIP.
  Parsing runs in a 60-second child process with bounded archive/XML/HWP expansion;
  POSIX memory/CPU limits do not provide an equivalent Windows OS sandbox.

- Source/template packages accept exactly one IDML at the root or inside an enclosing
  package folder, plus Links, Document Fonts and INDD/PDF/TXT/IDLK companions. INDD-only
  and multiple-IDML packages are rejected explicitly. Font ZIPs accept up to 128 TTF/OTF
  files plus licence documents. Project-wide fonts are snapshotted by default for new
  analyses/extractions/edits; existing jobs retain their fonts. An explicit API font list
  overrides the default. Fonts are scoped to the newspaper project, not other projects.

- [Docker/Caddy configuration](../deploy/README.md) provides a single-tenant deployment scaffold.
  Public DNS, certificate issuance, off-host backups, retention and volume capacity management
  remain operator responsibilities. Container limits do not replace a per-document sandbox.

- The local [web frontend](../frontend/README.md) now covers the automatic-layout/revision/PDF
  review workflow. Without a provider adapter, users submit structured plans; there is no freeform
  drag-and-drop editing canvas. Review verdicts are user-authored evidence, not independent
  certification. Counts of in-progress/review jobs explicitly refer to loaded records; lists
  support loading more. PDF display relies on the browser's viewer, with PDF-derived PNGs and
  authenticated downloads also available. The shared API token is held in memory and must be
  reentered after a reload. Account/organization auth remains outside this work.

- The optional [editorial HTTP wrapper](../backend/README.md) is a single-tenant local
  service with a shared Bearer token, not an OS sandbox or deployed multi-user application.
  No model is configured by default: jobs await structured plans, and provider adapters must
  enforce network deadlines. It analyzes source IDML observations/graphs; cross-issue guide
  aggregation remains in the existing scripts. PDF OCR is not implemented.
  Native preflight and source-text preservation cannot certify natural-language policy or
  visual quality; the API records a user's PDF review evidence separately. Template names and
  registered ad slots govern editable areas; unlabelled/parent-page ads need template review.
  Newly selected photos embed, but legacy linked template assets are not automatically
  collected into the final ZIP. Fonts remain external inputs. No renderer changes are made.

- Image size/ratio observations use page-local frame AABBs and imported natural artwork sizes;
  rotated frame dimensions and exact visible pixel crops are not reconstructed. Native rectangular,
  ungrouped frame clips now expose geometric visible footprints separately from transformed artwork.
  Group/custom/rounded clips remain unmeasured. Article photo
  ownership, body-edge alignment and preservation of subjects during cropping still require
  editing/PDF review. Historical ratios do not become required ratios for new photos.

- Separator detection covers straight axis-aligned stroked paths and thin rectangles, with
  separately scoped displayed parent-rule instances. Curves, diagonals, paragraph decorations,
  parent text and rounded/rotated frame borders remain outside this evidence. Axis-aligned
  rectangular frame borders are scoped separately by edge. Letter gaps use composed,
  unclipped glyph-outline AABBs and the available fonts, not raster/PDF pixels. Geometry budgets
  and unsupported text features leave explicit partial/unmeasured states. Old reports must be
  reanalyzed for painted rules and glyph distances. Image anchors can correspond despite changed
  size; this is a placement candidate, not semantic photo ownership or a required image size.

- IDML has one `AllowArbitraryHyphenation` switch for arbitrary character breaking. Import
  applies it to both Roman words and Korean syllables. Export prioritizes an explicit Korean
  setting over the Roman setting; independently conflicting per-script controls cannot be
  represented separately in this shared IDML property. Unset values retain style inheritance.

- The newspaper-wide [editorial-policy layer](editorial-policy.md) accepts user-authored rules
  only; no global candidates or drafts are generated from analysis and missing policy inputs
  leave it empty. Approved user entries apply with approved field-level page exceptions.
  Its checker compares page properties and exact source paragraph/character style pairs, verifying
  source-format values, not glyph rendering, font/style availability, assets or PDF quality;
  shared/unlocalized stories and unobserved styles remain incomplete. IDML changes and current-job
  user exceptions are handled by the editing agent, not applied automatically by the renderer.
  Primary user input is one natural-language rule per line in `corpus/editorial-rules.txt`.
  Text rules require agent editing/PDF verification and are reported as manual-review items,
  never automatically certified by the format checker. Text inputs are limited to 256 KiB,
  512 active lines and 4096 characters per rule. Explicit JSON/JSONC inputs remain compatible.

- Python bundle publication stages work in repository `tmp/` and requires a final output on
  the same filesystem. Byte-identical retries reuse the latest bundle (comparison bounded to
  20,000 entries, 256 MiB per file and 2 GiB total); semantically equivalent files with different
  serialization/ZIP timestamps are not deduplicated. Old final snapshots and their linked input
  dependencies are not migrated automatically. Cargo continues using its existing `target/`.

- Advertising detection uses item/object-style labels and graphic asset/link names as reviewable
  hints. Unlabelled ads and parent-page content can be missed; no match means unknown, not absent.
  `--ad-map` provides complete user-reviewed item selections per source hash/internal page.
  Coverage is clipped frame-AABB union over the trim page (at most 512 ad regions), not exact
  visible artwork or article capacity. Rotation/clipping, margins, headers and padding remain
  unresolved. Geometry variants separate ad footprints, while style observations still retain
  all same-page source formats; automatic editorial/ad typography ownership is not certified.
  The library extractor's default template belongs to its reference condition; alternative
  conditions point to source observations. The local `test/` harness additionally generates an
  ad-free option and recurring ad-layout IDML variants (at least two independent issues and
  20% of analyzed issues, at
  most four default templates); it does not enumerate every possible ad combination.
  Its adaptation handles blank unlocked document-page frames and retains source styles;
  unlabelled/parent-page ads, overlapping ad components and finished article layout need review.

- Native CLI/renderer can load a shared external font folder with `--font-dir` (also forwarded
  by Python builders). Windows sandbox `LOCALAPPDATA` redirection can hide user-installed fonts;
  an explicit folder avoids that lookup. Loading fonts does not enforce editorial format rules
  or restore previously substituted output; reanalyze original sources to refresh availability.

- Korean substitute fonts do not have the original fonts' metrics. The supplied newspaper example
  still reports 25 characters of overset text with Apple SD Gothic Neo; other substitutes can
  produce different line breaks and more overset.
- Missing linked files are warned about, not recovered. Package them beside the IDML or in `Links`.
- Import and output are not guaranteed to reproduce every IDML feature. Placed PDFs with non-default
  crop boxes and some parent-page overset cases need additional work and regression tests.
- Linux deployment, performance and real-document fidelity have not been measured yet.
- The retained shared CI workflow has not yet been verified on the new fork. Local checks run
  with `cargo xtask ci`.
- `designcraft-cli` provides command/script-based IDML editing and export through its own
  headless engine. It does not automate Adobe InDesign or save INDD. A complete LLM-driven
  render–review–edit loop is not implemented, and real-document editing fidelity is unmeasured.
- Editorial analysis extracts source formats and bounded layout evidence. The Python pipeline
  adds story-based article units, source thread order, photo/caption/article candidates,
  AABB overlap/wrap observations and missing/overset state. Semantic ownership, cross-story
  reading order, crop intent and user editing permissions remain unresolved.
  Candidates require review and have no assigned policy strength. Explicit approved policies
  can now be supplied separately; this does not automatically approve the extracted candidates.
  Native folder analysis writes independent reports only. The
  [Python library builder](editorial-library.md) now groups preserved observations by printed
  page number, retains common fields and all variants, and produces separate guides and
  blank IDML template candidates. Path-order/auxiliary-page identity mapping, short fixed-text
  detection and geometric correspondence remain reviewable assumptions. Only identical input
  copies are deduplicated; copied templates and issue labels may still bias recurrence.
  A reference layout is not an inferred universal layout. Source-story formats whose frames
  cannot all be localized to a page are retained without page-rule assignment.
  Blank template export uses the supported native IDML model, retains parent-page content,
  and keeps only the initial paragraph/run formatting in cleared stories. Unsupported features
  can still be lost. Cross-page geometry changes block export; automatic semantic article/photo
  ownership and full crop-intent preservation are not certified. New source images/fonts and
  original IDML are still needed. No LLM or agent quality evaluation runs during extraction.
  A complete asset-inclusive editing ZIP and the future `test/` harness are not implemented.
  The old combined Markdown is an explicit legacy option, not the default guide.
- Analysis v1 exposes displayed parent text as scoped raw source excerpts, honoring overrides;
  dynamic folios/variables are not resolved as document-page text. Parent graphics, anchored objects,
  table-cell and note content remain excluded. It
  reports visible printable document-spread leaves and full source stories for their text frames;
  group clipping and exact visible glyph bounds are not resolved. Resolved source formats include
  importer defaults and do not expand nested/GREP/line styles or composition-time typography.
  Font checks certify family availability only; rendered measurements are not reference-PDF evidence.

- Article graphs preserve source story order but do not certify one-story/one-article boundaries.
  Cross-story title/subtitle/photo/caption/byline ownership remains a candidate with explicit signals,
  not a calibrated probability. Whitespace, short-column and headline diagnostics need editorial
  review; intended blank space and importance are unresolved, even when technical overset is zero.
- The optional Python PDF adapter requires the bundled pypdf/pdfplumber runtime. It parses in a
  1 GiB worker with time/content/operator budgets. Rectangular page/Form clips are measured;
  curves, compound clips, masks, text clipping and rotated/UserUnit pages remain unmeasured.
  Footprints are geometric, not pixel/alpha ink maps. PDF structure cannot recover IDML parent
  ownership or source threads. Linked asset dimensions come from separate file-header evidence;
  filename-based asset correspondence remains a candidate. Font subset prefixes alone are ignored.
