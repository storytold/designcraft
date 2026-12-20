# Scenarios

Scripted end-to-end runs of DesignCraft features: one TOML file per acceptance id of a spec. The
runner drives the app, checks each expectation and writes a report with screenshots.

```sh
cargo run --release -p designcraft-ui-egui --example scenario -- scenarios/tables --out /tmp/report --only TBL-P05
```

- Without `--live`, each scenario runs in a fresh app hosted in the runner's process (offscreen
  wgpu, no display, same app code and control handlers as the window).
- `--live PORT` drives a running `designcraft --control PORT` instead. Scenarios then share that
  window, and steps that read the accessibility tree, announcements, cursor or clipboard report
  "not scriptable (live)" until the control protocol has methods for them.
- `--only` takes an id or a prefix and may repeat.
- `--check` only loads the files: it lists each scenario with its problems (an unknown setup, a
  step without exactly one known action) and runs nothing.
- Output: `index.md`, `index.html`, `contact.html` (a thumbnail per scenario, failures first) and
  `shots/`. The exit code is 1 when a scenario failed.

## Writing a scenario from a spec

Take the spec's *Acceptance scenarios* section (or the hand-test checklist). Each numbered step
becomes `scenarios/<area>/<PKG>-S<nn>.toml`, `nn` being the step number:

```toml
id = "TBL-P05-S06"
title = "Shift+arrows grow and shrink a cell selection around the starting cell"
features = ["TBL-143"]            # feature ids, may be empty
observed_by = ["document"]        # document, ui, render, export, a11y, person
setup = "table-5x3"               # a named setup from the folder's _setups*.toml files

[[step]]
caret = { row = 1, col = 0, at = "end" }
[[step]]
key = "Shift+ArrowRight"
[[step]]
expect = { query = "selection", path = "/cells/range", equals = { r0 = 1, c0 = 0, r1 = 1, c1 = 1 } }
```

Optional fields:
- `not_scriptable = "reason"`: the scenario isn't run; the report lists it with the reason. Use
  it when the app lacks an observer the step needs, and name that observer.
- `differs_later = "reason"`: the scenario is written for today's behaviour and the app is
  expected to change it (a library adding a feature). The report marks its line and lists it in
  "Expected to change later".
- `differs_live = "reason"`: the result could differ between the in-process host and a live
  window (real clipboard, real key or IME path, OS windows, a screen reader). The report lists
  these.

Order of preference for what a step observes: the document (engine queries), then the
accessibility tree, then a screenshot for a person. Prefer relational checks (`changed`, `same`,
`greater`) over exact values the app chooses (AGENTS.md rule 28).

## Setups

`_setups.toml` and every `_setups.<name>.toml` of a folder hold its named setups (one file per
package keeps parallel work apart: `_setups.P06.toml`). The runner merges them; a setup name
defined in two files is an error that names both. No `_setups*` file is read as a scenario. Each
setup is an array of step tables:

```toml
[[table-5x3]]
cmd = "file.new"
[[table-5x3]]
cmd = "frame.create"
params = { rect = [72, 72, 432, 400], content = "text" }
save = "frame"
```

A scenario starts from a fresh app with no document, so a setup starts with `file.new`. Place the
caret explicitly (`text.select` on the new frame's story): a new frame does not take it. A step
`use = "other-setup"` runs another setup.

## Steps

Each `[[step]]` has exactly one action. Every action is a control request
(`docs/control-protocol.md`) or one of the runner's observers, so a scenario never depends on
the host.

Actions:
- `request = { method = "ui.set", params = { … } }`: any control request.
- `cmd = "frame.create"`, `params = { … }`: an engine command (`engine.execute`).
- `menu = "Table › Select › Select Cell"`: the menu item at that path (`>` works too; a trailing
  `…` is optional), as choosing it does. Fails when the item doesn't exist.
- `key = "Shift+ArrowRight"`: a key with modifiers `Shift`, `Alt`, `Cmd` (Ctrl off macOS),
  `Ctrl`. Key names are egui's (`ArrowLeft`, `Home`, `PageUp`, `Tab`, `Backspace`, `Delete`,
  `Slash`, `A`). `repeat = n` presses it n times.
- `text = "Intro"`: typed text.
- `tool = "type"`: select a tool.
- `click = [x, y]` (screen points; add `shift`, `alt`, `cmd`, `ctrl`, `button`, `count` to the
  step: the modifier flags are held from the press, as `mods`), `drag = { x, y, toX, toY }`
  (`mods` and `modsAt = [{ step, mods }]` inside change them during the drag), `pointer = {
  events = [ … ] }`: pointer input. `click = { x, y,
  space = "canvas" }` and `drag = { …, space = "canvas" }` take canvas coordinates (the document
  points `ui.pointer` and `table.goToRow` use) and turn them into screen points through the view,
  so real pointer input lands on the same spot of the page whatever the window layout.
- `focus_label = "name"` or `{ role, name }`: give keyboard focus to the first accessibility node
  that matches, as a screen reader's Focus action does (in-process only; a live window reports
  not scriptable). Use it where a click would also select or act.
- `hover_label = "name"` or `{ role, name }`: move the real pointer to the middle of the first
  accessibility node that matches and wait out the tooltip delay; the `cursor` observer then
  reads the tooltip. `hover = [x, y]` (screen points) or `{ x, y, space = "canvas" }` hovers a point.
- `paste = "text"`: what Cmd/Ctrl+V delivers. `paste = { text = "…", html = "<table>…</table>" }` is
  another application's copy with its HTML flavour beside its text (`ui.paste`); `html` always goes
  with `text`. The paste reads the HTML only with the Type tool selected, a caret in a text frame
  outside table cells, clipboard handling not "Text Only", and a `text` that holds a TAB and a line break.
- `clipboard_set = "text"` or `{ text, html }`: another application's copy (`ui.clipboard.set`). Edit › Paste and the
  other Paste commands run afterwards read it, until a Copy or Cut replaces it. What a Copy or Cut
  under control wrote is read with `expect = { query = "ui.clipboard.get", path = "/text", … }`.
- `dialog_open = "id"`, `dialog_set = { field, value }`, `dialog_confirm = true`,
  `dialog_cancel = true`.
- `caret = { row, col, at = "start" | "end" }`: the caret in a table cell (`story` and `table`
  optional; default: the table the selection is in).
- `caret_paragraph = { story, index, at = "start" | "end" }`: the caret at the start or end of a
  story paragraph, by index (`story.get`'s text split at "\n"; offsets are UTF-8 bytes, and a table
  anchor counts 3). Read `index` from a query (`table.get`'s `/caption/paragraphs/0/index`) instead
  of writing an offset.
- `select = { rows = [a, b], cols = [a, b] }`: a cell selection (`table.select`).
- `click_label = "OK"` or `{ role = "Button", name = "OK" }`: click the middle of the first
  accessibility node that matches. `fx`, `fy` (default 0.5) click at that fraction of the node's
  bounds instead, for nodes that share their middle with another node (the Stroke panel's proxy
  lines); `hover_label` takes them too.
- `click_in = { rect = [x0, y0, x1, y1], fx = 0.5, fy = 0.5 }`: press and release at that
  fraction of the rect, in document coordinates through the active tool (`ui.pointer`), or on
  screen with `space = "screen"`. The rect usually comes from a saved result
  (`rect = "$row/rowBounds"` after `table.goToRow`).
- `click_cell = { story?, table?, row, col, fx = 0.5, fy = 0.5, dx = 0, dy = 0 }`: press and release at
  a point of a table cell's drawn rect, read from `table.layout` (so merged, unequal or threaded
  cells are exact). `fx`, `fy` are fractions of the rect and `dx`, `dy` points on top of them
  (`fy = 1` is the bottom edge, `fx = 0` the left edge). `story` and `table` default to the table the
  selection is in. `repeated = true` picks the repeated copy of a header or footer cell, `frame`
  (an id) and `nth` choose among the fragments of one cell. `x_of = { …cell… }` takes the x from
  another cell's point (a click over a neighbour's cell at an inner table's row height). The click
  goes through the active tool in canvas space; `real = true` sends real pointer input (`ui.click`),
  so the canvas's own press handling runs. Page and spread offsets are handled: the rect is turned
  into the spread's canvas coordinates.
- `hover_cell = { …cell… }`: moves the real pointer to that point and waits out the tooltip delay
  (as `hover`), so `cursor` reads the icon and tooltip there.
- `drag_cell = { from = { …cell… }, to = { …cell… } | by = [dx, dy], mods?, modsAt? }`: a real drag
  (`ui.drag`) from a cell point to another cell's point or by an offset.
- A `pointer` event may name `cell = { …cell… }` instead of `x`, `y`.
- `fixture = "prices.xlsx"` with `save = "x"`: write a generated input file into
  `$out/fixtures/` and save `{path}` (`path = "$x/path"`). See *Fixtures*.
- `fixture = "prices-v2.xlsx"` with `as = "prices.xlsx"`: the fixture is written under that file
  name in `$out/fixtures/`, overwriting an earlier file of that name. Placing `prices.xlsx`, then
  writing `prices-v2.xlsx` as `prices.xlsx`, changes a linked file on disk for Update Link.
- `screenshot = "caption"`: a screenshot in the report.
- `person = "what to look at"`: a screenshot the owner should judge; the scenario's status is
  `person` when everything scripted passed.
- `snapshot = { name, query, params? }`: keep a query's result for later `changed` / `same` /
  `greater` / `less` checks.
- `expect = { query, params?, find?, path?, <checks> }`: see below.

Any action step may also carry:
- `save = "name"`: keep its result. Later steps use it as `"$name"` or `"$name/json/pointer"`
  anywhere in their values (`story = "$frame/story"`). `"$out"` and `"$out/…"` are the run's
  output folder: export there (`params = { path = "$out/book.epub" }`).
- `expect_error = "text"`: the action must fail with an error containing that text.
- `note = "…"`: ignored by the runner.

## Expectations

`query` names what to read:
- `cell_rect` with `params = { story?, table?, row, col, repeated?, frame?, nth? }`: the cell's
  drawn rect on the spread as `{x0, y0, x1, y1}` (canvas coordinates), from `table.layout`. Take a
  `snapshot` of one cell and compare another with `greater` / `less` on `/x1` and so on for
  "inside", "past" and "wider than" relations.
- `selection`: `document.inspect`'s `selection` (`text`: `{story, anchor, focus, frame, cell}`;
  `cells`: `{story, table, range: {r0, c0, r1, c1}}`).
- `document`: all of `document.inspect`.
- A control method (`ui.inspect`, `document.inspect`, any `ui.*`, `engine.*`, `app.*`).
- Any other name is an engine query run with `params` (`table.get`, `story.get`, `links.list`).
  A name that is a command, not a registered query (`table.goToRow`, used for `rowBounds`), works
  the same way: the runner runs it through `engine.execute`, so it has its effect (a `snapshot`
  runs it too). A `document.*` name the control protocol doesn't know (`document.history`) is
  run as an engine command in the same way.
- `save = "name"` inside an `expect` keeps its whole query result for later `$name/pointer`
  references (the way a step's `save` does).
- `saved = "name"` instead of `query`: checks the result kept earlier by a step's `save`
  (`path` and the checks as usual), without running anything: `expect = { saved = "r", path =
  "/warnings", contains = "…" }` after `save = "r"` on a `file.place`.
- Observers: `a11y` (the accessibility tree: `role`, `name`, `value`, `description`, `enabled`,
  `checked`, `selected`, `focused`, `bounds`; `find = { role, name, name_contains, … }` picks
  the first matching node, or null), `announcements` (live-region messages since the last read;
  reading clears them, and the setup's are cleared before the steps), `cursor` (`{icon,
  tooltip}`), `clipboard` (the texts the app copied, oldest first).
- Export readers, run by the runner on a file: `zip_entry` with `params = { path, entry? }` (an
  entry's text; `entry` may be the end of the name, `"chapter-1.xhtml"`; without it, the list of
  entry names) and `pdf_text` with `params = { path, page? }` (the text by `pdftotext -layout`,
  of one 1-based page if given; without poppler's pdftotext the scenario is not scriptable).

`path` is a JSON pointer into the result (`/cells/3/text`); empty means the whole result. Checks
(several may be given; all must hold):
- `equals`, `not_equals`: numbers compare by value, equal within 0.00001 (the engine stores many
  values as f32: a tint of 0.2 reads back as 0.20000000298).
- `contains`, `not_contains`: a substring of a string; for an array, an element that matches
  (objects match when they have the given keys with those values); for an object, those keys.
- A check that compares or searches a value (`equals`, `not_equals`, `contains`, `not_contains`,
  `same`, `greater`, `less`) fails with "nothing at that path" when the path resolves to nothing, so
  a misspelt path can't pass. To assert absence, use `exists = false`.
- `exists = true | false`: the path holds a non-null value.
- `length = n`: of an array, string or object.
- `changed = "snap"`, `same = "snap"`: against the same path in a snapshot.
- `greater`, `less`: a number, or a snapshot name; by more than that same 0.00001.
- `error = "text"`: the query itself must fail with that text.

## Fixtures

Input files are generated, never checked in (AGENTS.md rule 24): `fixtures.rs` in the runner
writes them from its own data as raw OOXML and ODF XML (provenance: `ASSETS.md`). Its module
comment shows each file's cells.

- `prices.xlsx`: sheets `Sheet1` (three rows of text) and `Prices` (a merged title A1:B1, a header
  row, then dates, € prices, long decimals, an ID column formatted as Text with `00123` as text
  and 42 as a number, a bold cell with a yellow fill, a hidden row, the defined name `Table1`
  over A2:D4, and a small PNG anchored at the empty cell G3).
- `prices-v2.xlsx`: the same with one price changed and a row added (for Update Link).
- `prices.ods`: the same data as an OpenDocument spreadsheet (no picture, no hidden row).
- `table2x2.docx`: a paragraph and a 2 × 2 table.

## Statuses

- **met**: every step ran and every expectation held.
- **failed**: an action failed or an expectation didn't hold. The report shows the step, what
  was expected and what was found, and the final screenshot. The scenario stops there.
- **not scriptable**: marked so in the file, or a step needs an observer this driver lacks.
- **person**: all scripted checks passed and a `person` step waits for the owner.
