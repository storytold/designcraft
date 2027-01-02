# MCP server

`designcraft-cli mcp` is a [Model Context Protocol](https://modelcontextprotocol.io) server that lets Claude and
other agents drive DesignCraft: create documents, lay out frames and text, apply styles, place images, and look at
the result as PNG images. It speaks newline-delimited JSON-RPC 2.0 on stdin/stdout (protocol `2025-06-18`, also
`2025-03-26` and `2024-11-05`); logs go to stderr. The implementation is the `designcraft-mcp` crate.

## Set it up

Install the CLI, then register it with your agent tool as a stdio MCP server. The MCP client starts the server
itself; don't run `designcraft-cli mcp` in a terminal, where it would only wait for input. There are two setups:
the agent works in the DesignCraft window you have open, or in a session of its own without a window.

```sh
cargo install --path apps/designcraft-cli --locked     # copies designcraft-cli into ~/.cargo/bin
```

### In the open DesignCraft window

1. In DesignCraft, open *Preferences › AI Agents* and turn on **Let AI agents use this window** (it is off until you turn
   it on). With the suite's AI-MCP flag on, that page doesn't show the setting: the ArtCraft Launcher's
   *Settings › AI agents* switch lets agents in instead, so turn it on there for DesignCraft. The window then listens on loopback behind a token only you can read, and publishes where in its
   settings folder (`agent-connection.json`, with the token in `agent-control.token` beside it). Turning it off,
   or closing the window, stops it and removes the file. **Allow Agent Control** on the same page (on by default) must stay on; off keeps agents out. **Control Port** picks the port (0: any free port).
2. Register `designcraft-cli mcp` by the absolute path of the installed binary, with `--automation-read-root` and
   `--automation-write-root` set to a folder that holds the window's agent folders (by default
   `Documents/ArtCraft/Agents/DesignCraft`, or a folder above it):

```sh
claude mcp add designcraft -- /absolute/install/root/bin/designcraft-cli mcp --automation-read-root ~/Documents/ArtCraft/Agents/DesignCraft --automation-write-root ~/Documents/ArtCraft/Agents/DesignCraft
```

```json
{
  "mcpServers": {
    "designcraft": {
      "command": "/absolute/install/root/bin/designcraft-cli",
      "args": ["mcp",
               "--automation-read-root", "/home/you/Documents/ArtCraft/Agents/DesignCraft",
               "--automation-write-root", "/home/you/Documents/ArtCraft/Agents/DesignCraft"]
    }
  }
}
```

The server uses the window only while its agent folders (*Preferences › AI Agents*) lie inside these roots: the
window may read its read folder and read and write its write folder, so the read root must hold both and the write
root the write folder. If you point the agent folders elsewhere, the session works headless inside the roots instead,
and says so on stderr.

Before every tool call the server reads `agent-connection.json` and works in the open window, so what the agent
does shows up live; it signs in with a challenge handshake, so the token never crosses the wire, and a file a
crashed window left behind is ignored. Agents in the window open and save files only inside the agent folders,
by default `Documents/ArtCraft/Agents/DesignCraft` (the `agent_folders` tool says which), and can't change the agent settings
themselves. With DesignCraft closed, the server does what *When DesignCraft Is Closed* in *Preferences › AI Agents*
says (shown with the AI-MCP flag; by default it starts DesignCraft, when the app is installed beside the CLI, and waits
for it): start it, work headless in those folders, or answer with an error. `--when-closed launch|headless|error`
overrides that choice for one run; a headless session works inside the roots. While agents may not use the window (Let AI agents use this window off, or
**Allow Agent Control** off), `designcraft-cli mcp` works headless inside the roots. Once a session works
headless it stays headless, so documents don't move under the agent: turning the setting on or opening the window
later doesn't move it, so restart the MCP server (reconnect it in your client) to work in the window. A window started with `designcraft --control PORT` keeps
that channel for the whole run instead and takes no agents this way, and a DesignCraft Nightly window doesn't take agents.

Without both roots, `designcraft-cli mcp` refuses to start and asks for both flags, whatever *Preferences › AI Agents*
or the ArtCraft Launcher's switch says. If agents are shut out during a session, its calls answer with an error
instead of working in a session without folders.

### In the open window, by its agent port

`designcraft-cli mcp --connect PORT` works in the window that takes agents on `PORT` (*Preferences › AI Agents ›
Control Port*, set to a fixed port), inside the agent folders that window keeps them to, so it needs no roots of its
own. It finds the window and its token as plain `mcp` does, and the window holds every call to its agent folders the
same way. With `--automation-read-root` and `--automation-write-root` as well, the window's agent folders must lie
inside them.

```sh
claude mcp add designcraft -- /absolute/install/root/bin/designcraft-cli mcp --connect 7979
```

It refuses to start, and says why, when no window takes agents on that port: agents may not use the window (Let
AI agents use this window or **Allow Agent Control** off), the window takes them on another port, or the app on
that port was started with `designcraft --control PORT`, which keeps agents inside no folders. It doesn't fall
back to a headless session, and it doesn't look for the window again: if the window quits, calls answer with an
error until you restart the MCP server.

### Headless, confined to folders

```json
{
  "mcpServers": {
    "designcraft": {
      "command": "designcraft-cli",
      "args": ["mcp", "--headless",
               "--automation-read-root", "/work/project",
               "--automation-write-root", "/work/project/out"]
    }
  }
}
```

The server runs its own in-process engine, without a window, whatever the app's settings say. A file a command opens by path must lie inside a read
root, and one it writes inside a write root; each flag may be given more than once. Fixed paths that are not agent
input, such as the installed fonts `file.package` copies, are not checked
([Confining file access](#confining-file-access)). If the MCP client can't find `designcraft-cli` on `PATH`, put
the absolute path to the installed binary in `command` ([below](#register-it)).

## Register it

### From source (development)

With Rust and Cargo installed, run this from the repository root:

```sh
cargo install --path apps/designcraft-cli --locked
```

Cargo copies the executable into its installation root's `bin` directory, normally
`~/.cargo/bin` (Windows `%USERPROFILE%\.cargo\bin`). If you set `CARGO_INSTALL_ROOT`,
Cargo's `install.root` configuration, or `CARGO_HOME`, use that installation's `bin`
directory instead. Unlike a symlink into `target/release`, this copy survives
`cargo clean`. Repeat the install command after source changes to update it.

Ensure that directory is on `PATH`. For a default install in a POSIX shell:

```sh
export PATH="$HOME/.cargo/bin:$PATH"
designcraft-cli --help
```

Persist the PATH setting in your shell configuration (on Windows, add the directory
to your user Path). The **MCP client process** must inherit that PATH too; restart
the client after changing it. A GUI-launched client may not read shell configuration.
If it still reports `ENOENT` or "executable not found", use the absolute path to the
installed binary in its registration instead of the bare name.

### Registering it by hand

Register the CLI by its name with the arguments from [Set it up](#set-it-up) (`mcp` with both roots for the open window, `mcp --connect PORT` for the window by its agent port, `mcp --headless` with both roots for a session of its own), for example from a command line:

```sh
claude mcp add designcraft -- designcraft-cli mcp --headless --automation-read-root /work/project --automation-write-root /work/project/out
```

`designcraft-cli mcp --connect PORT` takes no roots: it works inside the agent folders of the window that takes agents
on that port ([above](#in-the-open-window-by-its-agent-port)), and refuses to start when no window keeps agents to
folders there. A window started with `designcraft --control PORT` keeps agents inside none, so `mcp --connect`
refuses it; `designcraft-cli script --connect` and `designcraft-cli app` still drive such a window from a terminal.

If the client cannot find the CLI on PATH, substitute the absolute installed path
(not a path under `target/`), for example:

```sh
claude mcp add designcraft -- /absolute/install/root/bin/designcraft-cli mcp --headless --automation-read-root DIR --automation-write-root DIR
```

### From an installed release

The release packages ship `designcraft-cli` alongside the desktop app, so no build is needed:

| Install | CLI |
|---|---|
| Windows (MSI) | `%LOCALAPPDATA%\Programs\ArtCraft\DesignCraft\designcraft-cli.exe` by default (`C:\Program Files\ArtCraft\DesignCraft\designcraft-cli.exe` for an all-users install, under `Program Files (x86)` instead for the 32-bit build, or wherever you installed it otherwise), not on `PATH` |
| Linux (deb, rpm) | `/usr/bin/designcraft-cli` |
| macOS (DMG) | `/Applications/DesignCraft.app/Contents/MacOS/designcraft-cli` after installing the app; the separate CLI ZIP is also available |

```sh
# Windows (PowerShell), default install folder
claude mcp add designcraft -- "$env:LOCALAPPDATA\Programs\ArtCraft\DesignCraft\designcraft-cli.exe" mcp --headless --automation-read-root DIR --automation-write-root DIR
# macOS, app installed in Applications
claude mcp add designcraft -- "/Applications/DesignCraft.app/Contents/MacOS/designcraft-cli" mcp --headless --automation-read-root DIR --automation-write-root DIR
# Linux, or the separate CLI unzipped onto PATH
claude mcp add designcraft -- designcraft-cli mcp --headless --automation-read-root DIR --automation-write-root DIR
```

The bundled macOS CLI can also run headless jobs directly, without an MCP client or a window:

```sh
"/Applications/DesignCraft.app/Contents/MacOS/designcraft-cli" --version
"/Applications/DesignCraft.app/Contents/MacOS/designcraft-cli" commands frame.create
```

If the app lives elsewhere, use its actual path. Updating the app updates its bundled CLI; moving
it requires updating any saved command or MCP configuration path. Removing the app removes this
CLI too. An independently installed CLI is unaffected, and the DMG adds nothing to `PATH`.

## Confining file access

```sh
designcraft-cli mcp --automation-read-root /work/project --automation-write-root /work/project/out
designcraft-cli mcp --automation-read-root /work/project --automation-read-root /work/shared-assets \
  --automation-write-root /work/project/out --automation-write-root /tmp/scratch
```

```json
{"mcpServers": {"designcraft": {"command": "designcraft-cli",
  "args": ["mcp", "--automation-read-root", "/work/project", "--automation-write-root", "/work/project/out"]}}}
```

The two flags (VectorCraft, PhotoCraft and the other Craft apps take the same ones, so one client
config works across the suite) keep the agent to the folders you give it:

- Every file a command reads must lie inside a **read root**: `open_document`, `file.open`,
  `file.openIdml`, `place_image` and `file.place` / `place.load` / `media.options` with a `path`,
  `links.relink`, `links.relinkFolder`, `links.findMissing` with `dirs` (and every file its search reads), `color.loadProfile`, `swatch.load`, `library.open`,
  `book.open`, `book.replace`, `data.source.select`, `data.merge` and `file.importXml` / `xml.loadDtd` with a `path`,
  and `file.recovery.list` / `file.recovery.open` with a `dir`. A DesignCraft document names more
  files than the agent does: linked images, data sources, book chapters, the `Document Fonts` folder
  beside a document, an IDML package's linked images and the files an image cell of a merge names.
  Those are read through the same checks, so a path in a document that leads outside the read roots
  reads as a file that isn't there.
- Every file a command writes must lie inside a **write root**: `save_document`, `export_png`,
  `render_page` with a `path`, `file.save`, `file.saveAs`, `file.saveACopy`, `file.exportPdf`,
  `file.exportPng`, `file.exportJpeg`, `file.exportEpub`, `file.exportFixedEpub`, `file.exportHtml`, `file.exportText`, `file.exportXml`,
  `file.exportIdml`, `file.printBooklet`, `snippet.export`, `swatch.save`, `library.new` and the
  library's saves, `book.new`, `book.add` and `book.replace` with `convertTo`, `book.save`,
  `book.saveAs`, `book.paginate`, `book.syncStyles`, `book.exportPdf`,
  `file.package`, `links.copyTo` and `file.recovery.save` / `file.recovery.open` with a `dir`
  (reopening removes the entries it read). `file.package` and `links.copyTo` check their folder
  before they create anything.
- `book.paginate` and `book.syncStyles` rewrite a book's chapters, so they also refuse, before
  writing anything, while a chapter they may rewrite lies outside the book's own folder (links
  resolved), unless given `{"allowOutside": true}`. `book.outsideFolder` lists those chapters to
  ask about first (#1597). Consent only allows chapters outside the book's folder: a chapter outside every write root is
  still refused. The chapters are listed by the file an update would write (links resolved).
- Book changes (`book.add`, `book.remove`, `book.move`, `book.replace`, `book.styleSource`, `book.syncOptions`)
  stay in the session until `book.save` writes the book file, and `book.close`, `book.open` and `book.new` refuse
  unsaved changes unless given `{"discard": true}`.
- `book.paginate`, `book.syncStyles`, `book.refreshToc` and an Entire Book `toc.generate` or `toc.update` refuse, before
  writing any chapter, when another session changed the book file since this one read or saved it. Reopen the book, or replace
  the file with `book.save` `{"overwrite": true}`, then run the command again. With `replaces`, the SHA-256 of the file as
  you read it, that overwrite replaces only that version or the one this session last read or saved, compared just before
  the file is replaced; it needs read access to the file. A book file that can't be compared (a path the roots refuse, for example) is refused too: write
  the book to another file with `book.saveAs`. The commands for a table of contents also refuse when the book file is
  missing (deleted, or its folder missing): write it again with `book.save`, or to another file
  with `book.saveAs` when that fails.
- Each flag may be given more than once (#1552): a path inside any of the read roots may be read,
  one inside any of the write roots written, so one session can read a project folder and a shared
  assets folder, or write to an output folder and a scratch folder, without widening a root to
  their common parent (which the roots don't grant). A folder given twice counts once.
- Read and write access are separate. Give the same folder to both flags for both. Without both
  flags `mcp` refuses to start, whatever the window's agent settings are; only `mcp --connect PORT`
  starts without them, inside the agent folders of the window that takes agents on that port
  ([In the open window, by its agent port](#in-the-open-window-by-its-agent-port)).
- A path is made absolute against the server's working directory, then its links are followed: a
  file (or folder) link that leads out of the roots is outside them. For a file that doesn't exist yet,
  its nearest existing folder's links are followed and the rest must be plain names, so `..` below a
  folder that doesn't exist is refused, as is a link that leads nowhere (writing through it would
  create its target). The result is compared with each root by whole folder names: `/work2/x` is not
  inside `/work`. On Windows case is ignored, and device names (`CON`, `NUL`, `COM1`, `COM¹`, including before a colon) are refused.
  A network path (`\\server\share\...`, `\\?\UNC\...`, WebDAV's `\\host@SSL\share\...`), a device path (`\\.\...`) or a
  verbatim path that isn't a disk (a volume by its `\\?\Volume{…}` name is local) is refused by its name before anything looks it up, since looking it up would
  contact that host, unless a root is on the same server and share (or the same verbatim prefix). A link whose
  target is one of those is refused from the link's text, before it is followed. A \\?\ path with a `..` in it is refused, since Windows opens such a path as written and would follow a link before the `..`. On Windows a name that ends in a period or a space, in a path or as a link's target, is refused too, since Windows trims it where it looks a name up.
- A refused path is an ordinary tool error the agent can read and correct, for example
  `automation path rejected: outside the write root /work/project/out: /etc/x.designcraft` (with
  several, `outside the write roots /work/project/out, /tmp/scratch: ...`) or
  `automation filesystem access is not granted: write authority is absent: /work/project/out/x.designcraft`.
- The roots must be existing folders; a missing one stops the server with an error. Each flag takes
  one folder per use (`--flag <dir>` or `--flag=<dir>`) and may be used again for more.

With the flags a headless session works inside exactly the roots it
was given, and the open window is used only while its agent folders lie inside them ([In the open DesignCraft
window](#in-the-open-designcraft-window)); the window keeps its agents to those folders. A window started with `designcraft --control` is not confined. `--sample` is the operator's own
choice, is opened before the roots apply, and makes the session headless.

What the roots do not cover: commands that take no path still read and change the open document,
and `inspect_document` returns it. The system font scan, the installed fonts that `file.package`
copies, and the app's own recovery folder are fixed paths, not agent input, and are not checked. A
`Document Fonts` folder and each font file in it are checked before they are opened, so a link that
leads out of the read root is skipped with a note. `file.print` hands a PDF to the system's print
spooler, which is not a path the agent names.
Anything that reads or writes a path goes through one place in the engine (the `io` module). The
crates below the engine have no file access of their own: the IDML import and the font folders take
a reader or an access check from the engine, and ICC profiles arrive as bytes. A test scans the
source of every crate for the file system, however it is imported or spelled, and lists the few
files it excludes and why.

The checks hold for every thread of the server process. A path is checked, then opened: another
program that swaps a link in between can still win that race, so the roots keep an agent to the
files it was given rather than guarding against other software on the computer.

## Modes

| | Headless (`mcp --headless`, or `mcp` while agents may not use the window, Let AI agents use this window or Allow Agent Control off, or while its agent folders lie outside the roots) | Connected (`mcp` with Let AI agents use this window and Allow Agent Control both on and the window's agent folders inside the roots) |
|---|---|---|
| Engine | In-process `designcraft_engine::Session`, starts with an empty Letter document (`--sample` opens the sample magazine) | The app's session, through its loopback control channel ([control-protocol.md](control-protocol.md)) |
| Rendering | `designcraft-render` (CPU) | The app's renderer |
| Window tools (`screenshot`, `click`, `drag`, `menu_list`, `ui_inspect`, `ui_set`, `dialog_*`) | Return an error explaining how to connect | Work |
| UI-only commands via `execute` (`view.*`, `window.*`, `help.*`, `edit.dynamicSpelling`, `links.findMissingDialog`, `links.relinkExtensionDialog`, `links.searchChosenFolder`, and `app.*` except `app.links`) | Error | Work |

In connected mode every tool maps to a control-channel method (`engine.execute`, `ui.render`, `ui.pointer`, …), so
what the agent does shows up live in the window. A failed request is not resent: the operation may have completed,
so inspect the document before retrying. The next request re-establishes the connection.

## Table targets

Table IDs can repeat across stories. For `execute` commands that target an existing table, supply `story` with `table`
when an ID repeats. An ambiguous table-only request returns an error. Supplied `story` and `table` values must be
nonnegative integers; `null` and values of other types return an error.

## Coordinates

Points (1/72 in; 72 / 25.4 pt = 1 mm), y down, in **spread** space: on a single-page spread the page's top-left is (0, 0); on a facing
spread the right page starts at x = page width. All command length parameters — including `width`, `height`, `gutter`, `margins`, `bleed` and `slug` on `file.new` / `new_document` — are in points; `units` on `file.new` sets the document's ruler units only. `inspect_document` lists page bounds per spread. Page indices in
`render_page` / `export_png` are 0-based. Commands that create items take `spread`: a body spread index, or
`{"kind": "parent", "index": 0}` for a parent spread (its index in `parents` of `inspect_document`); any other
value is an error. `pointer` events in connected mode may use `"space": "screen"` (egui points,
see `ui_inspect` → `canvasRect`).

## Text offsets

Positions in a story's text are **UTF-8 byte offsets**, not character counts: `anchor` / `focus` of `text.select`,
`start` / `end` of `story.replaceRange` and of `find.find` matches, the `pos` that `text.placeCaret`, `text.insert`
and `text.move` return, a story's `length` in `get_story` and `inspect_document`, its `overset` position in
`get_story`, and `from` / `to` of `story.marks` and the `pos`, `start` and `end` it returns.
A character outside ASCII takes 2 to 4 bytes (é 2, — and は 3), so the story `はただ商店` has length 15
and its second character starts at 3. An offset inside a character snaps back to the start of that character, except
in `story.replaceRange` and `story.marks`. In `story.replaceRange` an offset inside a character, an `end` past the end of the story or a `start` after `end`
is an error that gives the story length in bytes, and the story is left unchanged. With `cell` (`{table, row, col}`),
`story.replaceRange` offsets are bytes of that table cell's text. In `story.marks`, `from` and `to`
select the characters that start at or after `from` and before `to`. A `find.find` or `find.next` match
that has a `cell` (`{table, row, col}`) is in that table cell's text, and its `start` / `end` count from the start of
the cell.

## Tables without a selection

A table command acts on the selected cells or on the table that holds the insertion point. A command whose params list
`story?` and `table?` also runs when nothing in a table is selected, or the selection is one it can't act on, if the
call passes `table` (the id that `table.insert` and `table.get` return) and, optionally, `story`. A `table` that is not
in the document, or not in the given `story`, is an error, and so is a `story` that is not a non-negative integer. The
Table menu items stay disabled while nothing in a table is selected.

`table.get` returns the table model. `table.layout` returns where the table is drawn: each row and cell placed in a
frame, with its page, its rect on that page, the fill and edge strokes as drawn, whether a cell's content doesn't fit,
and the rows that didn't fit in any frame.

## Booklets

`file.bookletPlan` shows how `file.printBooklet` would impose the pages, without writing a file: the pages on each printer
spread, their position on the sheet and any `conflicts`. Check it first, for example with
`{"type": "perfectBound", "signatureSize": 16, "spaceBetween": 24, "creep": -6, "pages": "1-2, 27-28; 3-26"}`, then run
`file.printBooklet` with the same parameters and a `path` in a write root, or `print: true` for a printer. The plan takes no
`path`. `designcraft-cli describe file.bookletPlan` lists the parameters.

## Linked files

Every link action runs headless through `execute`: `links.list`, `links.summary` (the missing and modified links, and
how many are still being checked, the facts the window's warnings show), `links.relink` with `asset`, `item` (one placed
graphic, an id from `links.list`'s `uses`) or `story` and optional `findOthers`, `links.relinkFolder` (also with
`extension`), `links.findMissing {dirs?}`, `links.update`, `links.unlink`, `links.embed` and `links.unembed`. Exports never
ask about links headless; their results keep their `warnings`. Details: [linked-artwork.md](linked-artwork.md).

```text
execute          {"command": "links.summary", "params": {}}
execute          {"command": "links.findMissing", "params": {"dirs": ["/work/project/art"]}}
```

## Text and image fitting

Hyphenation is on by default for new text (`hyphenate: true`). To turn it off, select the text or a text frame,
then call `execute`:

```text
execute          {"command": "type.para", "params": {"attrs": {"hyphenate": false}}}
```

With a text selection, this formats the selected paragraphs; with selected text frames, it formats their whole stories.

`object.textFrameOptions` (columns, inset spacing, vertical justification and the rest of Text Frame Options) acts on
the selected frames or on the `ids` the call passes. With the Type tool and no frame selected, it acts on the frame that
shows the insertion point, or on every frame that holds part of the selected text, not on the other frames of the
thread. With the insertion point in a footnote or a table cell, it acts on the frame that shows the footnote or the
cell. An empty `ids`, or an `ids` that is not a list of object ids, is an error. Options a frame already has leave the document unchanged and add no undo step.

```text
execute          {"command": "object.textFrameOptions", "params": {"verticalJustification": "center", "inset": 6}}
```

Use `execute` with `object.fit` to fit a selected graphic frame (or pass `ids`):

| `mode` | What it does |
|---|---|
| `fillProportionally` | Preserves aspect ratio, covers the frame and clips overflow. |
| `fitProportionally` | Preserves aspect ratio, shows the whole image and may leave empty space. |
| `fitContentToFrame` | Stretches the content to the frame's width and height. |
| `centerContent` | Keeps the current size and positions content at the fitting alignment (center by default). |
| `fitFrameToContent` | Resizes the frame to the content's bounds. |

## Tools

| Tool | What it does |
|---|---|
| `list_commands` | Every command (id, label, menu path, shortcut, params, enabled), with `filter` / `enabledOnly` |
| `execute` | Run any command: `{command, params}`. A params key the command doesn't take is a JSON-RPC `-32602` (invalid params) error naming it, as is an argument a tool doesn't take; `batch` checks every step before running the first |
| `batch` | Run `commands: [{command, params}]` (or `script` text, one `command.id {json}` per line) in order, stopping at the first error (reports `failedIndex`); `"$N.path"` parameters use earlier results ([agents.md](agents.md)) |
| `inspect_document` | Pages, spreads, items (ids, bounds, fill, story), stories (overset), layers, styles, swatches, selection; optional `page` (0-based) and/or `ids` filter to only matching pages, items and their stories |
| `get_story` | Text, frames, paragraphs, lines, overset of a story (`story` or text `frame`) |
| `set_story_text` | Replace a story's text (`\n` = new paragraph) |
| `new_document` | `file.new` (preset, intent, units [ruler units only], width, height, pages, startPage, facingPages, binding, columns, gutter, margins, bleed, slug, title, primaryTextFrame — all sizes in pt) or `sample: true` |
| `open_document` / `save_document` | Native `.designcraft` files |
| `place_image` | Image from `path` or `base64` into `frame`, the selected frame, or a new frame at x, y, width |
| `render_page` | Render a page → MCP image content (PNG, base64); optional `path` to also save it |
| `export_png` | Write a page as PNG (or JPEG by extension) |
| `screenshot` | Whole app window → image content (connected only; with `path` the PNG is also kept there; without it the image comes back in the reply, or, where the app can't send it inline, goes through a private temporary file that is read back and then removed, ignoring a failed removal) |
| `agent_folders` | Where this session opens and saves files: `read_folder` and `write_folder`, or `unrestricted` for a session without folders |
| `select_tool` | Activate a tool (`selection`, `type`, `rectangleFrame`, `line`, …) |
| `pointer` | Mouse gesture events (`down`/`drag`/`up`/`move`/`doubleclick`) for the active tool, optional `tool` |
| `key` | Key press with modifiers (headless: active tool → command shortcuts → tool shortcuts) |
| `type_text` | Type at the text insertion point (or into the focused dialog field in the app) |
| `ime` | Input method events at the Type tool's caret: `preedit` (marked text in place, `active` = converting clause in characters), `commit` (typed as one step) |
| `click` / `drag` | Real pointer input at screen points (connected only) |
| `menu_list`, `ui_inspect`, `ui_set` | Menu tree, UI state, change UI state (connected only). `ui_set` sets the interface theme with `theme`, `appearanceMode`, `contrast`, `motion` (`scope: "suite"` or `"app"`; without it, theme and mode go to DesignCraft's own choice while it has one, else to the suite; see the control protocol's Interface theme), `ui_inspect` → `appearance` reports it. `ui_inspect` also reports whether the view shows hidden spreads (`showHiddenSpreads`). Through `execute`, `view.showHiddenSpreads {show?}` shows or hides them, and `view.goToPage {page, reveal}` goes to a page on one: `reveal` is `"show"` or `"unhide"`, and without it the page is refused |
| `dialog_set` / `dialog_confirm` / `dialog_cancel` | Fill in and close the open dialog (connected only) |

Tool failures come back as results with `isError: true` and a message the model can act on; protocol errors use
JSON-RPC error codes. Resources: `designcraft://document` (document.inspect) and `designcraft://commands`.

Every input schema is closed (`additionalProperties: false`), and the server checks keys at every level it lists
them: a misspelt key in a `batch` step, a `pointer` event or `mods` is a `-32602` error naming its path, e.g.
``unknown argument `commands[0].parms` for `batch` ``. Command `params` are checked against the command's own
description, as above. A `script` step written as JSON takes only `command` and `params`.

Every tool carries all four MCP hints. The read-only tools (`list_commands`, `inspect_document`, `get_story`,
`menu_list`, `ui_inspect`, `agent_folders`) are idempotent and not destructive. `new_document`, `open_document`, `select_tool`,
`ui_set` and `dialog_cancel` change state without destroying any; the other tools that edit or write may.
`set_story_text`, `save_document`, `export_png`, `render_page`, `screenshot`, `select_tool`, `ui_set`,
`dialog_set` and `dialog_cancel` are idempotent. A panic that escapes outside a command (rendering, inspection,
the connection to the app) is reported as a tool error and the server keeps running. Exports complete
synchronously, so there is no progress or cancellation to report.

At a text insertion point, `edit.pasteInPlace` accepts a nonempty `text` string. Omit `text` to use the
session's clipboard in MCP. Pass `plainText: true` to insert supplied text using the destination formatting.
The desktop app's Paste in Place menu item and shortcut keep the formatting of a DesignCraft copy
still on the system clipboard.

## Example

```text
new_document     {"preset": "A4", "margins": 36}
execute          {"command": "frame.create", "params": {"rect": [36, 36, 559, 200], "content": "text", "text": "Hello"}}
                 → {"id": 8, "story": 9}
set_story_text   {"story": 9, "text": "Summer Fair\nSaturday in the park"}
execute          {"command": "type.char", "params": {"size": 28}}
place_image      {"path": "/tmp/photo.jpg", "x": 36, "y": 220, "width": 523}
render_page      {"page": 0}       → PNG image
```

A text or graphic frame that `frame.create` makes takes the document's default object style: the
default text frame style for a text frame (its fill, stroke, corners, effects, Text Frame General
Options and paragraph style) and the default graphic frame style for a graphic frame. An unassigned
frame (`content: "unassigned"`) takes the document's fill and stroke for new objects instead. An image placed
into a new frame (`file.place`, `place_image`, the loaded place cursor, a grid or a contact sheet)
also takes the default graphic frame style, and so does a video or sound file that `file.place`
places into a new frame. An image placed into an existing frame keeps
that frame's own formatting.

Or with the Type tool, the way a user would:

```text
pointer    {"tool": "type", "events": [{"kind": "down", "x": 72, "y": 72}, {"kind": "drag", "x": 300, "y": 200}, {"kind": "up", "x": 300, "y": 200}]}
type_text  {"text": "Hello"}
key        {"key": "Enter"}
key        {"key": "Escape"}
```

## Community links

`app.links` returns the ArtCraft Discord (https://discord.gg/artcraft), the website (https://getartcraft.com), DesignCraft's app page (https://getartcraft.com/apps/designcraft), its GitHub repository (https://github.com/storytold/designcraft) and the issue tracker. In the running app, the UI commands `help.discord`, `help.appPage`, `help.github`, `help.issues`, `help.website`, `help.app {app}` open them in the browser and `help.about {tab?}` shows the About window (tabs `about`, `contributors`, `models`). The server's `serverInfo.websiteUrl` is the app page.
