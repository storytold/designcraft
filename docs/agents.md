# Driving DesignCraft from agents and scripts

Every user-visible action in DesignCraft is a command (`crates/engine/src/cmd`), and every command is reachable
three ways — pick whichever fits the agent:

| Surface | Use it when | Entry point |
|---|---|---|
| **CLI** | One-shot jobs, shell pipelines, CI: build or edit a document and export it | `designcraft-cli run`, `script`, `app`, `describe`, `commands` |
| **MCP** | Claude and other MCP clients; images of pages and the window come back as content. A stdio server the MCP client starts: in the open window once *Preferences › AI Agents › Let AI agents use this window* is on (with the suite's AI-MCP flag, the ArtCraft Launcher's *Settings › AI agents* switch), or headless, with the files it opens and saves inside the folders you give it | `designcraft-cli mcp` (open window) or `designcraft-cli mcp --headless --automation-read-root DIR --automation-write-root DIR` ([mcp.md](mcp.md#set-it-up)) |
| **Control channel** | Your own client driving the running app (JSON lines over TCP) | `designcraft --control 7979` ([control-protocol.md](control-protocol.md)) |

## Command line

`designcraft-cli` follows [RFC-0018](https://github.com/storytold/craft-contrib/blob/main/rfcs/0018-cli-conventions.md)
(command-line conventions), and `designcraft-cli --help` and `<subcommand> --help` are the reference for every flag; this page
shows what they are for. Exit status: 0 success, 1 a command failed, 2 a usage error (an unknown or repeated flag, a bad
value, flags a subcommand doesn't take, all checked before any file is touched), and 128 plus the signal number when a
signal ends the process. Errors are `error: <message>` on stderr; results are on stdout. `--version`/`-V` work on every
subcommand, and there is no `version` subcommand. The only text a program is meant to read is already JSON, so there is
no `--json` flag. The Linux packages (deb, rpm and tar.gz) and the FreeBSD package install `designcraft-cli`'s man pages
and its bash, zsh and fish completions; the macOS and Windows downloads do not carry them (RFC-0018 leaves those platforms
out of scope).

## Discover commands

```sh
designcraft-cli commands footnote        # every command whose id/label/menu mentions "footnote"
designcraft-cli describe xref.insert     # label, menu path, shortcut and parameters of one command
```

Parameters are documented on each command (`params`), e.g. `{anchor? | paragraph?: text to find | story? + para?, format?}`. All numeric lengths and coordinates are in points (72 pt = 1 in, 72 / 25.4 pt = 1 mm); `units` on `file.new` sets the document's ruler units only.

## Scripts: several commands, later ones using earlier results

A script is one command per line (`command.id {json params}`; `#` comments), JSON lines, or a JSON array of
`{command, params}`, in UTF-8 with or without a byte order mark. A parameter string `"$N.path"` becomes that value
of step N's result: N is the 0-based step index (comments and blank lines are not steps, `$last` is the previous
step) and the path goes through result fields and array indices (`"$1.story"`, `"$3.ids.0"`); `"${N.path}"`
interpolates inside longer strings. Any other string starting with `$` stays as written (`"$1-$2"`, `"$5 off"`), and
`$$` writes a literal `$` anywhere (`"$$1"` passes `$1`, a GREP group). In text parameters `\n` starts a new paragraph and `\u2028` is a forced line
break (`\u000b`, Word's line break, is read as one too). Most commands ignore parameters they don't know instead of rejecting them, so check names with `describe`.
`designcraft-cli script --help` prints this reference.

```sh
cat > page.dcs <<'DCS'
frame.create {"rect": [72, 72, 540, 300], "content": "text", "text": "Results of the survey"}
text.select  {"story": "$0.story", "anchor": 0, "focus": 0}
footnote.insert {"text": "Survey run in 2026."}
frame.create {"rect": [72, 320, 540, 500], "content": "text", "text": "See ."}
text.select  {"story": "$3.story", "anchor": 4, "focus": 4}
xref.insert  {"paragraph": "Results", "format": "Paragraph Text & Page Number"}
DCS
designcraft-cli script page.dcs --save page.designcraft --export page.pdf --export page.png
designcraft-cli script page.dcs --connect 7979      # the same steps, live in the running app
```

The result is JSON: `{"completed": n, "results": [...]}`, plus `failedIndex` / `failedCommand` / `error` when a step
fails (the exit status is non-zero; `--keep-going` records errors and continues). `run --cmd ID=JSON` accepts the
same references, and MCP's `batch` tool takes `commands` or `script` text with them.

`run` works through its arguments in order. `--page`, `--scale` and `--pdf-options` apply to the `--export` /
`--all-pages` that follow them, so one run can write several sizes
(`run --sample --scale 0.5 --export small.png --scale 2 --export large.png`); one with no export after it is an error.

`--export` writes the file type its extension names: `.png` or `.jpg` (a page), `.pdf`, `.designcraft`, `.idml`,
`.epub`, `.html`, and `.rtf` or `.txt` (the story being edited or of the selected frame). A name with no extension
is a PNG of the page; another extension is an error, and nothing runs.

## Table of contents bookmarks

`toc.generate` accepts `createBookmarks: true` to generate page-level PDF bookmarks from the
included paragraph styles and their levels. `toc.update` refreshes their titles, hierarchy and
destinations. Refresh keeps the generated outline at its previous position, preserving manual
bookmarks before and after it; disabling the option removes only the generated
bookmarks. Without `createBookmarks`, `toc.generate` takes the setting of the TOC style it names,
else of the TOC it regenerates, which is off for a new TOC, so a script that makes a new TOC gets
no bookmarks unless it passes `createBookmarks: true`. The Table of Contents dialog differs: its
Create PDF Bookmarks option is on by default for a new TOC, and for an existing one it shows the
saved setting. With several TOCs, the generated outline holds the bookmarks of each TOC that
creates them, in the order the TOCs were made.

## Several tables of contents and TOC styles

A document holds any number of TOCs, for example contents and a list of figures.
`toc.style.save {name, …}` saves TOC settings under a name, `toc.style.delete {name}` removes one
(TOCs made from it keep their settings), and `toc.styles` lists them. `toc.generate {style}` starts
from a saved style. With `replace` (the default) it regenerates the TOC made from the same style
(or, without `style`, from none), preferring the one the selection is in, else it makes a new
frame. `toc.update` regenerates the TOC the
selection is in, else every TOC.

## Color themes

`color.extractTheme {id?}` previews up to five RGB colours from a placed raster image (or the selected image).
`swatch.addColorTheme {colors, name?}` adds that palette as a colour group in one undo step.
Extraction samples the whole source image on a bounded grid, weights partial transparency, and ignores fully transparent pixels.
The image must contain at most 16 million pixels. PDF/SVG graphics are unsupported. This is local median-cut extraction,
not Adobe's palette algorithm. In the UI, click an image with the Color Theme Tool (Shift+I), or choose Color Theme…
in the Swatches panel menu with one image selected. Cancel keeps the document unchanged.

## PDF/X validation

`designcraft-cli validate-pdf FILE.pdf` uses the document's declared PDF/X standard. Use
`--standard x4` or `--standard x1a` to select a check explicitly. The JSON report includes
`standard`, `valid`, `issues` and `warnings`. With automatic selection, an unreadable PDF or a
missing or unsupported declaration produces `standard: null`, `valid: false` and an issue
explaining why no check ran. These cases and failed checks exit non-zero.

PDF/X-4 checks cover PDF version, output intent and profile, Info and XMP
identification, image interpolation, encryption, trim boxes, Type 3 fonts, device RGB under a CMYK
output intent, and unembedded fonts drawing visible text (including placed PDF forms). Render
mode 3 (invisible OCR text) is exempt from the font-embedding check. PDF/X-4 export reports these
issues as warnings; it does not embed or outline placed fonts. These checks are not a complete
external PDF/X certification.

## Data merge

`data.source.select {path, sheet?}` links a CSV/TSV/`.xlsx` file to the document (`data.source.update` re-reads it,
`data.source.remove` drops it); `data.fields` lists its fields. `data.placeholder.add {field, role?, story?, at?, end?, item?}`
marks text or a frame as a field (`role`: text, image, qr, hyperlink). An image field (a `@` column) inserted at a text
insertion point, or typed there as `<<name>>`, merges as an inline image at its natural size, scaled down to fit the
frame. The merge writes only text into a table cell or a note: an image field inserted there is refused unless `role`
is `text`, and its `<<name>>` marker, inserted or typed, merges as the path. A QR field (a `#` column) or `role: "qr"`
at a text insertion point is refused; bind it to a frame with `item` instead. A field inserted at the insertion point
puts the caret after its marker. An image
path is absolute or relative to the data file's folder, then the document's; a path that starts with one separator
(`\Photos\a.jpg`) is tried from the drive's root first. `data.options` sets records, tiling and image fitting;
`data.preview {record}` / `data.preview.stop` show one record without saving it.

`data.merge` now **creates a new document** and leaves the template unchanged (the old `spread` parameter, which
appended pages to the template, is an error). It uses the linked source, or inline `csv` / `rows` / `path` / `bytes`:

```sh
echo 'data.merge {"path": "people.csv", "records": "range", "range": "1-20"}' | designcraft-cli script - --in template.designcraft --save merged.designcraft
```

## Structure and tags

Tags name what page items are: the preset tags `Story`, `Figure`, `Artifact`, `Article`, `Cell`,
`P`, `H` and `H1`–`H6` have a meaning in tagged PDF; any other valid XML name is a custom tag.
`xml.tags` lists the document's tags and the presets (`presets: [{name, color, role, used}]`).

- `xml.tag {tag, ids?}` tags frames (`tag: null` untags). A text frame's tag goes to every frame
  of its story. With `element` instead of `ids`, it retags a structure element that holds others.
- `xml.addUntagged` tags untagged text frames `Story` and graphics, groups and objects with alt
  text `Figure`, in layout order, after the existing structure → `{stories, figures}`.
- `xml.newElement {tag?, parent?, index?, wrap?}` adds a structural element (default `Article`).
  With `wrap: [{item: 12}, {element: 3}]` it takes the place of the first wrapped node and holds
  them all.
- `xml.moveElement {node, parent?, index}` reorders the structure; `parent: null` is the root.
- `xml.deleteElement {node}` removes a structural element (its children take its place) or
  untags a story or frame.
- `xml.setAttribute {node, name, value}` sets an attribute (`value: null` removes it).

A `node` is `{"element": id}` or `{"item": id}` (a frame, or for a text frame its story).
`xml.structure` reads the result back: `tree` lists every node in pre-order with its `element`,
`tag`, `role`, `depth`, `kind` (`story`, `item`, `element`, or `text` for paragraphs and inline
runs that come from the tags in the text), `frame` and `attrs`. `file.exportXml` and tagged PDF
follow the same order.

### Auto-tagging and XML import

`xml.autoTag {kinds?, overwrite?, useNames?}` tags every untagged text and graphic frame on the document pages: a
frame whose Layers panel name is a valid XML name no other frame's tag uses yet gets that name (a second frame of
that name gets a numbered tag), the others `text_1`, `image_1`, … in reading order. Text frames anchored in a
story's text or table cells count too, right after the frame of their story; `file.exportXml` writes those after
the elements of the structure, which holds only the objects on the spreads. `file.importXml` then fills them:

```sh
echo 'xml.autoTag' | designcraft-cli script - --in template.designcraft --save template.designcraft
```

`file.importXml {path | text, imageDir?}` puts each element's text into the next text frame with its tag. An element
with an `href` (`file://` URL or path) places that image into the next graphic frame with its tag, filling it
proportionally; relative paths are read against `imageDir`, else the XML file's folder. Paths follow the rules for
paths stored in a document: one to another computer or a device is not opened, nor a relative one when the XML comes
as `text` without `imageDir`. An image that can't be read is listed in `failed` and the rest is still imported; one
Undo takes back the whole import. Anchored frames, footnotes and other markers in a story are no text: they stay
where the text around them stays, and follow the new text where it changes.

```xml
<Root>
  <headline>Spring Issue</headline>
  <photo href="img/cover.jpg"/>
</Root>
```

## The running app

```sh
designcraft --sample --control 7979 &
designcraft-cli app type.changeCase '{"case": "title"}'            # any command
designcraft-cli app --method ui.screenshot '{"path": "/tmp/w.png"}' # any control-channel method
```

`ui.menu.invoke {command}` without params acts like choosing the menu item: a command labelled "…" opens its
dialog, which `ui.dialog.set` / `ui.dialog.confirm` fill in and close like a user would.

## Parent pages

In the Pages panel, right-click a parent row and choose **Delete Parent**. The equivalent
command is `layout.parents.delete {id}`, using the parent spread's numeric ID. It deletes that
parent's shared artwork and clears its assignments from document pages and other parents.
Local override copies remain as ordinary editable objects; document pages and their own content
remain. Undo restores the parent and its relationships in one step. Deleting the last parent
returns the canvas to document pages. Parent navigation is a separate operation.

## Find/Change codes

`find.find`, `find.next` and `find.change` read the Text tab's `^` codes, or with `grep: true` the
same letters after `~` in a regular expression. Codes marked "find" are refused in `change`.

| Code | Finds or inserts |
|---|---|
| `^p` `^b` `^n` `^t` | paragraph return, standard return, forced line break, tab (GREP: `\r`, `~b`, `\n`, `\t`) |
| `^s` `^S` `^(` | nonbreaking space, fixed-width nonbreaking space, ideographic space |
| `"` `'` | any double or single quote; `^"` `^'` (GREP `~"` `~'`, `\"`) only the straight one |
| `^9` `^$` `^?` `^w` | find, Text tab: a digit, a letter, any character but a paragraph end, one space or tab |
| `^5` | Japanese bullet |
| `^#` | any page number; change: a current page number marker |
| `^K` | find: any kanji |
| `^F` `^I` `^a` | find: footnote reference, index marker, anchored object |
| `^v` | find: any text variable; `^Y` `^Z` `^u` `^T` `^H` `^l` `^O` `^o` `^D` one kind |
| `^c` `^C` | change: the clipboard with or without its formatting (`clipboard` passes the system clipboard's text) |
| `\u` `\l` `\U` `\L` `\E` | change, GREP: uppercase or lowercase the next character, or the text up to `\E` |

`find.change` does not change a table as text: a match that is only a table (its anchor, or an edge
of its paragraph) is skipped and counted in `tablesSkipped`, and a match whose return gives a table
its own paragraph stays and is counted in `returnsKept`, as is one where a copied table (`^c`)
would part a table from its caption. A Change that only formats takes both.

`scope: "allDocuments"` searches every open document; each match carries `document`.
`glyph: {family, style, char|unicode|gid}` finds one character in one font, and `changeGlyph` with
`find.change` replaces it. Object search (`find.objects`, `find.nextObject`, `find.changeObjects`)
takes `attrs` (dotted paths such as `"stroke.weight"` or `"effects.dropShadow.distance"`),
`effectsOn` and `objectStyle`.
