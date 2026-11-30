# IDML renderer roadmap

- 2026-11-30: added article/photo folder ZIP import to the web editor, including bounded
  TXT, DOCX, HWP 5.x and HWPX body extraction in a timed worker, conservative photo
  association and atomic registration. Common project fonts (TTF/OTF or font ZIPs) now
  snapshot into subsequent analyses and editing jobs by default. Existing IDML package
  ZIPs accept enclosing folders and preserve INDD/PDF/report companions alongside Links
  and Document Fonts. Native renderer behavior and user-authored policy are unchanged.

- 2026-11-25: raised web upload defaults from 128 MiB to 2 GiB, with configurable
  upload, expanded-package (8 GiB), expanded-file (2 GiB) and transfer-time (900 s)
  limits. Removed the proxy's duplicate fixed cap, extended browser upload timeouts,
  and moved container multipart spooling to the work volume. Native rendering is unchanged.

- 2026-11-24: added source-built Docker images for the Python/native backend and React/Caddy
  frontend, same-origin API routing, file-backed API secrets, persistent work/final/TLS volumes,
  local-only HTTP defaults and optional domain HTTPS/external-input overrides. No model provider
  or renderer behavior is changed; public deployment remains an operator action.

- 2026-11-24: implemented the React/TypeScript frontend with project/article/asset/template
  management, explicit photo and ad checklists, user policy versions, model questions and
  structured plan submission, PDF-derived previews and evidence-based review/acceptance.
  Frontend types generate from the backend OpenAPI contract; failed attempts remain selectable
  and unsaved review changes block acceptance. Final ZIPs now include acceptance/attempt
  metadata and a human-readable review report. Native rendering remains unchanged.

- 2026-11-23: organized the web wrapper as root frontend/ and backend/ directories in
  one repository. Backend configuration resolves relative paths against the repository root;
  the future frontend consumes backend/docs/openapi.json without duplicating the Rust engine.

- 2026-11-23: added an isolated FastAPI editorial wrapper under backend, reusing
  the render-wrapper branch's bounded queue. It exposes versioned user policy, source/article/
  photo/template resources, native source graphs, blank-template extraction, interchangeable
  planner input, clarification/revision records, cumulative native edits and PDF-derived previews.
  Explicit photo/ad checklists and immutable job snapshots precede editing; technical checks
  remain separate from recorded PDF/editorial review. No provider, frontend or deployment is
  bundled, and retained Rust/headless/WASM behavior is unchanged.

- 2026-11-22: added bounded per-source article graphs with direct story/thread evidence,
  separately scored cross-story candidates, component geometry and independent publication
  identity. Native analysis adds line/column geometry, rectangular graphic clipping footprints,
  asset-pixel metadata and scoped parent header/override evidence without changing rendering.
  Optional memory/time-bounded PDF evidence separates embedded pixels, transformed quads and
  rectangular-clipped footprints, normalizes subset font prefixes and retains partial rules.
  Comparison diagnostics keep technical overset separate from editorial whitespace/flow review;
  user policy files and approved exceptions are never updated from these observations.

- 2026-11-20: page guides now expose per-graphic frame dimensions/aspect ratios separately
  from imported natural artwork sizes/ratios, retaining crop/fitting evidence even for unmatched
  frames. These remain observations, not required photo sizes. The editing harness records
  article-width alignment and proportional vertical cropping under explicit user photo rules.

- 2026-11-19: IDML arbitrary character breaking now restores Korean syllable breaks on import
  and exports explicit Korean break settings through `AllowArbitraryHyphenation`; paragraph
  and style round-trip regressions cover enabled, disabled and inherited settings.

Current focus: a lightweight headless IDML-to-PNG/PDF renderer for an agent-assisted newspaper
layout workflow. The source is derived from DesignCraft. See [known gaps](docs/gaps.md).

- 2026-11-19: image correspondence now compares placement anchors without requiring matching
  image dimensions; reference photo sizes remain flexible observations. Native analysis retains
  horizontal/vertical separator candidates, including shown inherited parent rules, and bounded
  composed-glyph AABBs. Python guides distinguish frame gaps from signed separator-to-letter
  clearance, preserve same-page/ad-condition evidence and report old/partial geometry as unmeasured.
  Rectangular frame borders are measured per edge, and template bindings retain zero-area
  stroked dividers through painted-bounds membership checks.

- 2026-11-19: added a separate newspaper-wide editorial-policy layer for user-authored rules only.
  Users write one natural-language rule per line in `corpus/editorial-rules.txt`, read by default
  by the Python CLIs. Text rules are preserved for agent review, not automatically translated
  into numeric checks; the checker marks them as requiring manual review. Explicit JSON/JSONC
  inputs remain compatible. Generated reports remain strict JSON.
  It never infers global candidates or drafts from analysis; without user input its policy stays empty.
  It supports explicitly approved global rules, field-level approved page
  exceptions and provenance in effective rules. Both Python builders emit/link this layer;
  `scripts/editorial_policy.py` can add it to an existing library without reanalysis and check
  edited source-format reports. Page-level observations remain separate from user policy.

- 2026-11-19: Python builders stage analysis and guide bundles under repository `tmp/`;
  failed/blocked and byte-identical retry results remain there. Completed distinct bundles
  publish by directory rename; diagnostic exports/logs and Python bytecode stay in `tmp/`.
  The local ad-template generator lives in `scripts/build_ad_templates.py`, reads
  `outputs/editorial-library/` by default (override with `--library`), and writes to `tmp/ad-templates/`.

- 2026-11-19: the local `test/` editing harness can materialize a conservative ad-template
  catalog from same-page original observations: one ad-free editing option plus combinations
  repeated in at least two independent issues and 20% of analyzed issues, capped at four by default. It does not enumerate
  unobserved combinations. Blank unlocked frames are adapted, freed ad space gains column
  frames, and each IDML is reopened/rendered and checked; rare layouts remain observations.

- 2026-11-19: added advertising metadata candidates, source-hash-scoped reviewed ad item
  selections and clipped AABB union coverage relative to the trim page. Profiles/guides retain
  ad presence/unknown state, regions and placement conditions; geometry recurrence and page
  recommendations separate incompatible ad footprints. A blank template represents one
  reference condition; advertising copy is excluded from fixed-text preservation candidates.

- 2026-11-19: added explicit `--font-dir` inputs to local CLI run/script, renderer single/batch
  analysis and Python analysis/template pipelines. Bounded external font loading avoids OS
  installation and sandbox-redirected user-font paths; document fonts retain precedence.

- 2026-11-18: replaced the default whole-newspaper handoff with preserved source/page
  observations, explicit printed-page identity mapping and guides scoped to the same printed
  page number across issues. Field-level common values, simultaneous variants, duplicate-aware
  support and reference-backed template candidates retain provenance. Native analysis adds
  page/spread addresses; blank single-page IDML template export verifies geometry and reopen,
  preserves source sessions, and distinguishes source ids from exported ids. `test/` is reserved
  for the future agent harness; no LLM or layout-quality claim is part of extraction.

- 2026-11-18: integrated the supplied DesignCraft command-line editor into `cli/` as a root
  workspace member. It shares the existing rendering/analysis libraries and root lock file;
  editing engine, tools, MCP and interchange dependencies live once under `crates/`.
  Layer guide locks survive editing and IDML round trips. Desktop/web applications and
  their separate workspace are excluded from the retained product.

- 2026-11-15: removed the unused desktop contributor data and obsolete review and test-runner settings.
- 2026-11-15: replaced the desktop-focused workspace with the rendering application and its
  document, typography, image, IDML and PDF dependencies. Desktop, web, editing engine and
  unrelated interchange crates were removed.
- 2026-11-15: the headless path reproduced all three pages of the supplied IDML byte-for-byte
  against the earlier DesignCraft rendering when using the same font substitute. The reference
  PDF still differs: the supplied package lacks an image and two text frames overflow.
- 2026-11-17: added `--analysis` JSON output with original resolved text formats, page-local
  element bounds, story/thread evidence, source-font availability, separate rendered line/overset
  measurements and review-only format candidates. This is the deterministic input for a later
  AI role/relationship pass, not a learned editorial policy engine. See [analysis](docs/editorial-analysis.md).
- 2026-11-17: added bounded folder analysis with `--in-dir` / `--analysis-dir`, per-file JSON
  reports, sequential isolated renderer processes, failure continuation and final counts.
- 2026-11-18: added a standalone Python issue/page library builder for IDML or analysis JSON,
  with scoped provenance, duplicate-aware format observations, page similarity and bounded
  per-page LLM briefs without a predefined page taxonomy. See [library](docs/editorial-library.md).
- 2026-11-18: separated local newspaper packages from documentation into the Git-ignored corpus,
  added a documentation index, removed the superseded initial handoff and relocated the retained
  brand licence to `licenses/brand/` without changing its contents.
- 2026-11-18: connected the library pipeline to a single Markdown editing handoff with
  scoped IDs, complete candidate variants, page summaries and representative evidence;
  existing outputs can be repackaged without IDML analysis, optionally for one target page.
- 2026-11-18: added bounded source lock/wrap/graphic evidence and five-category structural
  extraction: article candidates, source-thread order, image/caption candidates, AABB overlaps
  and missing/overset state. Library profiles, structure JSON and Markdown retain evidence,
  unresolved semantics, old-report availability and comparison-limit flags.
- Next: validate on Linux with installed Korean fonts; improve linked artwork and typography
  fidelity; evaluate page-scoped rules and template fidelity through the separate future editing harness.
