# IDML renderer — instructions for agents

This repository is a Rust headless IDML-to-PNG/PDF renderer derived from DesignCraft. Read
[ROADMAP.md](ROADMAP.md) and [docs/gaps.md](docs/gaps.md) at the start of each session.

- Preserve no-panic and clean-room behavior and respect asset attribution and licences. Input is hostile:
  bound allocations and recursion, use checked arithmetic, and report failures.
- Retain licence, copyright, attribution and legal notices when removing obsolete files.
- Keep the native renderer headless and preserve WASM compatibility of the retained libraries.
- Fonts are optional external build inputs from `storytold/craft-fonts`; do not add font files to
  this repository. Existing bundled Latin fonts are retained and attributed in ASSETS.md.
- Run `cargo xtask ci` before committing. This checks formatting, PDF dependencies, clippy, tests,
  asset attribution, dependency layers and the retained WASM-safe libraries.
- For rendering changes, test the affected behavior and compare representative output. Real
  proprietary documents and their images stay outside the repository.
- Update ROADMAP.md and docs/gaps.md when renderer behavior or its known limits change.
- Global editorial rules and page overrides are user-authored only. Never infer, recommend,
  draft or register global rules from analysis observations. With no explicit user policy,
  leave the global policy empty. Keep page-level observations separate from user rules.
- Users write one natural-language rule per line in `corpus/editorial-rules.txt`; blank lines
  and lines beginning with `#` are ignored. Read the current file before editing and preserve
  each instruction in the job's policy snapshot. Verify text rules during editing/PDF review
  and record evidence; the source-format checker cannot certify natural-language instructions.
- Keep analysis/editing caches, logs, intermediate exports, trial runs and duplicate results in
  repository-root `tmp/`. Use `--output tmp/<task>` for experiments and retries. Reserve `outputs/`
  for completed analysis deliverables and `test/output/` for requested final edited documents.
  Do not copy page guides/templates into `test/`; generated ad-template working catalogs belong
  in `tmp/ad-templates/`. Run Python checks with `-X pycache_prefix=tmp/pycache`.
  Keep Cargo's existing `target/` build directory and same-directory atomic pointer writes.
