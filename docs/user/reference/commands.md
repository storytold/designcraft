---
title: Command reference
description: Every command DesignCraft scripts, the command line and AI assistants can run, with its parameters.
order: 10
---

<!-- Generated from the command registry by `cargo xtask commands`. Edit the command's `params` text in crates/engine/src/cmd, not this page. -->

Every command that a script, `designcraft-cli` or an AI assistant can run on a document, grouped by the first part of its id. [Automate DesignCraft with scripts](../guides/scripting.md) shows how to run them. The open DesignCraft window has more commands of its own, with ids that start with `app.`, `view.` or `window.`. A script run in the window can use those too, but this page doesn't list them.

This page is generated from DesignCraft's source code and can list commands that are newer than your installed version. To see the commands your version has, run `designcraft-cli commands`, or `designcraft-cli describe COMMAND` for one command.

How to read an entry:

- The heading is the command id, the name a script uses.
- Next come the label the app shows, the menu it is in and its shortcut, when it has them.
- The code block lists the parameters, written as `{name: type, ...}`. A `?` after a name means the parameter is optional, and `a | b` means one or the other.
- Lengths and positions are in points (72 pt = 1 in).

## Contents

- [anchor](#anchor)
- [anchored](#anchored)
- [app](#app)
- [article](#article)
- [book](#book)
- [bookmark](#bookmark)
- [button](#button)
- [changes](#changes)
- [color](#color)
- [condition](#condition)
- [conveyor](#conveyor)
- [data](#data)
- [dictionary](#dictionary)
- [document](#document)
- [edit](#edit)
- [endnote](#endnote)
- [file](#file)
- [find](#find)
- [flex](#flex)
- [font](#font)
- [footnote](#footnote)
- [form](#form)
- [frame](#frame)
- [gap](#gap)
- [guide](#guide)
- [hyperlink](#hyperlink)
- [hyphenation](#hyphenation)
- [index](#index)
- [ink](#ink)
- [layer](#layer)
- [layout](#layout)
- [library](#library)
- [line](#line)
- [links](#links)
- [liquid](#liquid)
- [list](#list)
- [math](#math)
- [media](#media)
- [note](#note)
- [object](#object)
- [page](#page)
- [path](#path)
- [place](#place)
- [preflight](#preflight)
- [prefs](#prefs)
- [preset](#preset)
- [script](#script)
- [select](#select)
- [selection](#selection)
- [snippet](#snippet)
- [spelling](#spelling)
- [states](#states)
- [story](#story)
- [strokeStyle](#strokestyle)
- [style](#style)
- [swatch](#swatch)
- [table](#table)
- [text](#text)
- [toc](#toc)
- [tool](#tool)
- [transform](#transform)
- [trap](#trap)
- [type](#type)
- [variables](#variables)
- [view](#view)
- [xml](#xml)
- [xref](#xref)

## anchor

### `anchor.create`

**New Hyperlink Destination…** · menu: Type › Hyperlinks & Cross-References

```text
{name} — a text anchor at the insertion point; the name is the document's, so it must not be one another anchor already has
```

### `anchor.list`

**Text Anchors**

```text
{path?: a .designcraft file whose anchors to list (read without opening it; a relative or local absolute path, no network share or URL; default the active document)} → [{id, name, story, pos, page}]
```

## anchored

### `anchored.contentTransform`

**Transform Anchored Image Content**

```text
{story?, index? (default: selected anchored object), table?, row?, col? (the cell holding it, all three or none), dx?, dy?, scale?} — move or scale graphic content while keeping its anchored frame unchanged
```

### `anchored.insert`

**Insert Anchored Object…** · menu: Object › Anchored Object

```text
{ids, story?, pos? (default: the text insertion point, in story text or a table cell), table?, row?, col? (a cell of `story`, all three or none), position?: inline|aboveLine|custom, yOffset?, align?: left|center|right, spaceBefore?, spaceAfter?, xRelative? | yRelative?: anchor|textFrame|columnEdge|pageMargin|pageEdge, xOffset?, objectPoint? | refPoint?: 0..8, keepWithinColumn?, spineRelative? (custom: the settings describe a left-hand page and mirror on a right-hand page)} — moves the items into the text
```

### `anchored.linkCaption`

**Link Anchored Caption**

```text
{image: item id, caption?: item id|null} — explicitly link or unlink a graphic and a text-frame caption in the same text scope
```

### `anchored.list`

**Anchored Objects**

```text
{story?} → [{story, index, pos, position, size, table?, row?, col?}] in reading order (a table's cells at its anchor, row-major); index and pos are in the cell's story
```

### `anchored.options`

**Anchored Object Options…** · menu: Object › Anchored Object

```text
{story?, index? (default: the selected anchored object, else the one at the insertion point), table?, row?, col? (the cell holding it, all three or none), position?: inline|aboveLine|custom, yOffset?, align?: left|center|right, spaceBefore?, spaceAfter?, xRelative? | yRelative?: anchor|textFrame|columnEdge|pageMargin|pageEdge, xOffset?, objectPoint? | refPoint?: 0..8, keepWithinColumn?, spineRelative? (custom: the settings describe a left-hand page and mirror on a right-hand page)}
```

### `anchored.release`

**Release** · menu: Object › Anchored Object

```text
{story?, index? (default: the selected anchored object, else the one at the insertion point), table?, row?, col? (the cell holding it, all three or none)} — puts the object back on the page where it is now and removes it from the text
```

### `anchored.resize`

**Resize Anchored Object**

```text
{story?, index? (default: the selected anchored object), table?, row?, col? (the cell holding it, all three or none), from: rect, to: rect (the object's bounds before and after, in its own space: [x0, y0, x1, y1]), content?: bool (scale its content with it; default: the frame alone resizes and crops it from the sides that moved)} — the text then places it again and reflows around it
```

### `anchored.select`

**Select Anchored Object**

```text
{story, index, table?, row?, col? (the cell holding it, all three or none)} — selects the anchored object as an object (the Selection tool clicking it); Delete removes it from the text, anchored.resize / options / release act on it
```

## app

### `app.links`

**Community & Project Links**

```text
{} → {discord, website, appPage, github, issues} (ArtCraft Discord, website, DesignCraft page and repository)
```

## article

### `article.add`

**Add Selection to Article**

```text
{name, ids? (default: the selection)} — appended in order
```

### `article.delete`

**Delete Article**

```text
{name}
```

### `article.list`

**Articles**

```text
{} → [{name, items, export}]
```

### `article.new`

**New Article** · menu: Window › Articles

```text
{name?, ids? (default: the selection)} → {name}
```

### `article.options`

**Article Options**

```text
{name, to?: new name, export?: bool, order?: [ids] (reorder)}
```

### `article.remove`

**Remove from Article**

```text
{name, ids}
```

## book

### `book.add`

**Add Document**

```text
{path, at?: index, convertTo?: path, overwrite?: bool} or {paths: [path], at?: index} — insert the documents at `at` (default the end), in order; every file is checked before any is added. An interchange file (IDML, InDesign) needs convertTo with a single path: it is opened, saved there as a DesignCraft document (an existing file only with overwrite) and closed, and the copy is added; the source is never written → {added, convertedTo?}
```

### `book.close`

**Close Book**

```text
{discard?: bool} — refused while the book has unsaved changes, unless discard closes it without saving them
```

### `book.exportPdf`

**Export Book to PDF…**

```text
{preflight?: off (default)|warn|block (check the documents whose pages are exported first, each with the preflight profile it opens with: warn adds a warning that counts the errors and warnings, block writes nothing when there are errors or a document can't be checked), path?, pages?: "1-3,5" or [n] (counted through the book, in book order), pageNumbering?: absolute (section is refused: a book has no single set of sections), preset?: name (a built-in PDF preset, as file.exportPdf; when pages of several chapters are merged, its tagging is left out and a preset with a standard is refused unless standard is given; useDocumentSettings is refused: a book has no single document's settings), …the options of file.exportPdf (bleed, slug, marks, spreads, flatten, compressImages, title; standard, tagged, media, author, created, view, pageLayout, fullScreen, bookmarksPanel and advanceSeconds only when the pages come from one chapter)} — every document in order as one PDF; refused while numberingNeedsUpdate is set (reordered, or an Entire Book table of contents not yet saved: Update Numbering or save it first) and while the Book has an Entire Book table of contents that is out of date, see book.tocFreshness → {path, bytes, pages, warnings} (no path: {base64, …}); skippedHidden: how many pages on hidden spreads were left out, when there are any
```

### `book.list`

**Book**

```text
{} → {path, modified (book changes not yet saved with book.save), styleSource, numberingNeedsUpdate, selection, syncOptions, blockedBy: the index of the first document that is not available, or null, documents: [{path (as the book stores it), file (resolved against the book's folder; the stored path when it can't be resolved), status: available|missing|refused|unreadable, error (when not available), pages, firstPage (counted through the available documents), firstName, lastName (the document's own page names), expectedFirstPage (continuous numbering; null from the first unavailable document on), numberingCurrent, open, modified (open with unsaved changes), preflight (what the latest book.preflight found, as in book.preflightResult; null when the document was not checked)}]}; a document is read again only when its file's length or modified time changed
```

### `book.move`

**Move Book Document**

```text
{from, to} — zero-based indices; to is the final index after removal (0..document count). Changes only the session's book (book.save writes it); then Update Numbering and TOC
```

### `book.new`

**New Book** · menu: File › New

```text
{path, discard?: bool} — an empty book file (.dcbook), which replaces the open book; refused while the open book has unsaved changes, unless discard drops them
```

### `book.open`

**Open Book**

```text
{path, discard?: bool} — open a book file, which replaces the open book; refused while the open book has unsaved changes, unless discard drops them → {documents}
```

### `book.openDocument`

**Open Book Document**

```text
{index, askProfiles?: bool, profiles?: {rgb?, cmyk?: keep|convert|discard}} — open the chapter at this zero-based Book index, resolving its path relative to the Book file; the colour profile params as file.open takes them. A chapter that is already open is switched to instead → {index}
```

### `book.outsideFolder`

**Chapters Outside the Book's Folder**

```text
{command?: "book.paginate"|"book.syncStyles"|"book.refreshToc"} — the chapters outside the book's own folder that update may rewrite, links resolved, to ask about first (default book.paginate, which may rewrite chapters when their numbering or page layout changes; book.refreshToc and an Entire Book toc.generate or toc.update may rewrite them all) → {chapters}
```

### `book.paginate`

**Update Numbering**

```text
{allowOutside?: bool} — each document starts numbering where the previous one ended, and takes its chapter number (automatic: one more than the previous document's; same as previous; or its own start), and the Book's numberingNeedsUpdate flag is cleared in the session's book (book.save writes it; the documents are saved at once; chapters outside the book's folder only with allowOutside, see book.outsideFolder). Refused, with no document written, when another session changed the book file since this one read or saved it (see book.save) or the file can't be compared (book.saveAs writes another one) → {pages, chapters, outsideFolder}
```

### `book.preflight`

**Preflight Book**

```text
{documents?: [index] (default the whole book), profile?: name of a built-in or user preflight profile (default the working profile), useEmbedded?: bool = false (each document with the profile it opens with; `profile` is ignored), layers?: all|visible|visibleAndPrintable, includeNonPrinting?: bool, pasteboard?: bool (default: the Preflight Options), report?: {format?: txt|pdf (default: by the extension of its path, else txt), path?} (writes what was found in each document, with the cause and the fix of each kind of issue)} — checks the documents in book order, one that is open as it is now, the others from their files; no document is opened or changed, and one that can't be checked doesn't stop the others. Refused while a preflight of the book that writes a report is running → as book.preflightResult, and with `report` also report: {path, bytes}, or {base64, fileName} without a path
```

### `book.preflightResult`

**Preflight Book Results**

```text
{} → what the latest book.preflight of this session found, as it stands now; null before the first: {checked, unknown (documents checked and not), documentsWithErrors, errors, warnings (in the documents checked; a file listed twice, under one name or two, counts once), members: [{index, path, file, status: clean (no errors)|errors|unknown, errors, warnings (null when unknown), stale (it was checked and changed since: its status is unknown), error? (why it is unknown), profile: {name, source, missing?}, profileDiffers, opensWith? (the profile it opens with, when that is another one), usedOpenDocument}], profile? (the one for every document), useEmbedded, layers, includeNonPrinting, pasteboard, running, stopped (ended before the last document), finished?: UTC time}. The results stay until the book is closed
```

### `book.refreshToc`

**Refresh Table of Contents**

```text
{allowOutside?: bool} — close all Book documents first; stabilize one configured Entire Book TOC and Book numbering in at most four passes, then save (chapters outside the book's folder only with allowOutside, see book.outsideFolder). Refused, with no document written, when the book file is missing (book.save writes it again, or book.saveAs another one when that fails), when another session changed it since this one read or saved it (see book.save) or when it can't be compared (book.saveAs) → {story, entries, tocs: [{story, entries}], passes, fresh, pendingSave, history}
```

### `book.remove`

**Remove Document**

```text
{index} or {documents: [index]} — remove the documents at these zero-based indices; the style source stays with its document, or moves to the next one when it is removed → {removed}
```

### `book.replace`

**Replace Document**

```text
{index, path, convertTo?: path, overwrite?: bool} — the document at this zero-based index is replaced by `path` at the same position (and stays the style source if it was), checked and converted as book.add does; the same file changes nothing → {replaced, convertedTo?}
```

### `book.save`

**Save Book**

```text
{overwrite?: bool, replaces?: string} — write the session's book, with every book change since it was opened or last saved, to its file: recreates a deleted file; a file another session changed is replaced only with overwrite. With replaces, the SHA-256 (64 hex digits) of the file version the caller agreed to replace, overwrite replaces only that version or the one this session last read or saved (automation needs read access to the file for this) → {path, bytes}
```

### `book.saveAs`

**Save Book As…**

```text
{path, overwrite?: bool} — write the book to a new .dcbook file and keep working on that one; the old file is not touched, and stored document paths are rewritten to name the same files (an existing file needs overwrite). The book's own file is saved as book.save saves it, without overwrite → {path, bytes}
```

### `book.select`

**Select Book Documents**

```text
{documents: [index], mode?: "replace"|"add"|"toggle"} — the Book panel's selection, kept only in this session (default replace; replace with [] clears) → {selection}
```

### `book.styleSource`

**Style Source**

```text
{index} — make the document at this zero-based index the style source
```

### `book.syncOptions`

**Synchronize Options**

```text
{paragraphStyles?: bool, characterStyles?: bool, swatches?: bool, trapPresets?: bool (off in a new book; the window has no control for these options yet)} — the kinds book.syncStyles copies from the style source; stored in the book, at least one on (no params: the stored options) → {paragraphStyles, characterStyles, swatches, trapPresets}
```

### `book.syncStyles`

**Synchronize Book**

```text
{allowOutside?: bool} — the kinds book.syncOptions turns on (paragraph styles, character styles, swatches, trap presets) go from the style source into every document (by name; no page is assigned a trap preset) (chapters outside the book's folder only with allowOutside, see book.outsideFolder). Refused, with no document written, when another session changed the book file since this one read or saved it (see book.save) or the file can't be compared (book.saveAs writes another one) → {synced: how many documents were gone through, unchanged: how many of them had nothing to take (their files aren't written), categories, outsideFolder, warnings?: [text]}. A trap preset that this version can't read is neither copied nor replaced, and a warning names it
```

### `book.tocFreshness`

**Book Table of Contents Freshness**

```text
{check?: bool} → {configured, fresh, reason?}; read-only validation of saved Book TOC sources, numbering and content. configured is false with fresh false and a reason when the Book could not be checked for an Entire Book table (an unreadable chapter, or a size limit). With check false it only looks for an Entire Book table and returns {configured} without fresh when there is one
```

## bookmark

### `bookmark.add`

**New Bookmark**

```text
{name?, page? (1-based; default: current selection's page or 1)}
```

### `bookmark.delete`

**Delete Bookmark**

```text
{index}
```

### `bookmark.list`

**Bookmarks**

```text
{}
```

### `bookmark.rename`

**Rename Bookmark**

```text
{index, name}
```

## button

### `button.actionKinds`

**Button Action Kinds**

```text
{} → {events: [{id, label, support: {pdf, epub, epubFixed, html, preview}}], actions: [{id: the `action` param, kind, label, params, support}]} — what each export carries
```

### `button.addAction`

**Add Button Action**

```text
{ids?, event?: as button.set (default releaseOrTap), index?: place in the event's list (default the end), action: page|firstPage|lastPage|nextPage|previousPage|url|destination|showHide|state|nextState|previousState|previousView|nextView|openFile|viewZoom, page?, zoom?, url?, anchor?, document?, anchorName?, targets?, object?, state?, wrap?, path?, view?: each as button.set} → {buttons} — adds the action to each object's event, making plain objects buttons; an object is never its own Show/Hide target
```

### `button.clear`

**Convert to Object** · menu: Object › Interactive

```text
{ids?}
```

### `button.editAction`

**Edit Button Action**

```text
{id | ids: buttons that hold the same list for `event` (as a selection of them does), event?: default releaseOrTap, index: place in the event's list, action?: a new kind (it keeps `enabled`), enabled?: bool, page?, zoom?, url?, anchor?, document?, anchorName?, targets?, object?, state?, wrap?, path?, view?: each as button.set and laid over the action's current values (stored Show/Hide targets that are gone drop out)} → {action}; with nothing to change, no edit
```

### `button.hiddenUntilTriggered`

**Hidden Until Triggered**

```text
{ids?, hidden: bool} → {items} — buttons, form fields and multi-state objects start hidden in interactive PDF and the preview, until a Show/Hide or state action shows them; the layout and print still draw them
```

### `button.issues`

**Button Action Issues**

```text
{target?: pdf|epub|epubFixed|html|preview (default pdf)} → [{id, name, event, index, action, reason: unsupported|broken|placement}] — the enabled actions that won't run there: unsupported by the target, broken (what they act on is gone), or placement (PDF: the button, or an object it shows or hides, is on a parent page or anchored in text)
```

### `button.list`

**Buttons**

```text
{} → [{id, name, hiddenUntilTriggered, events: [{event, actions: [{enabled, action}]}], action: the first enabled releaseOrTap or release action, or null}]
```

### `button.moveAction`

**Move Button Action**

```text
{id | ids: as button.editAction, event?: default releaseOrTap, from: index, to: index (past the end: last)}
```

### `button.press`

**Press Button**

```text
{id, event?: releaseOrTap|release|tap|click|rollOver|rollOff|focus|blur (default releaseOrTap), page?: page index the preview starts on when none is running (default 0)} → {effects: [goToPage {page, zoom} | openUrl {url} | zoom {view} | skipped {index, kind, reason}]} — runs the event's actions in the button preview; the document doesn't change
```

### `button.previewState`

**Button Preview State**

```text
{} → {page, shown: {id: bool}, states: {id: index}, canGoBack, canGoForward}
```

### `button.removeAction`

**Delete Button Action**

```text
{id | ids: as button.editAction, event?: default releaseOrTap, index} — an event whose list empties is removed
```

### `button.resetPreview`

**Reset Button Preview**

```text
{page?: page index the preview starts on (default: the page the next button.press gives, else 0)} — the button preview goes back to the document's own state
```

### `button.set`

**Convert to Button** · menu: Object › Interactive

```text
{ids?, event?: releaseOrTap|release|tap|click|rollOver|rollOff|focus|blur (default releaseOrTap), action: page|firstPage|lastPage|nextPage|previousPage|url|destination|showHide|state|nextState|previousState|previousView|nextView|openFile|viewZoom|none (default nextPage), page?: 0-based, zoom?: inherit|fitPage|fitWidth|fitHeight|fitVisible|actualSize, url?, anchor?: a text anchor id (anchor.list; left out, the action has no destination yet), document?: another .designcraft file, anchorName?: the destination's name in `document` (left out, none yet), targets?: [{id, show}] (buttons and form fields), object?: a multi-state object (default the only one), state?: index or name, wrap?: bool, path?: a relative or local absolute path, view?: actualSize|fitPage|fitWidth|fitVisible|singlePage|singlePageContinuous|twoUp|twoUpContinuous|rotateClockwise|rotateCounterclockwise} → {buttons} — the objects become buttons whose `event` runs this one action (its other events stay; none: no longer buttons); a button without a name is named Button N
```

## changes

### `changes.accept`

**Accept Change**

```text
{story, start} — the change at that position
```

### `changes.acceptAll`

**Accept All Changes** · menu: Type › Track Changes

```text
{story?} — deleted text goes, added text stays
```

### `changes.list`

**Changes**

```text
{} → [{story, start, end, kind: inserted|deleted, text}]
```

### `changes.reject`

**Reject Change**

```text
{story, start} — the change at that position
```

### `changes.rejectAll`

**Reject All Changes** · menu: Type › Track Changes

```text
{story?} — added text goes, deleted text comes back
```

### `changes.track`

**Track Changes** · menu: Type › Track Changes

```text
{on?: bool (default: toggle)}
```

## color

### `color.assignProfiles`

**Assign Profiles**

```text
{rgb?: profile name|"working"|null, cmyk?: profile name|"working"|null, solidIntent?: perceptual|relative|saturation|absolute|settings, imageIntent?: same, blendIntent?: same, convert?: bool|{rgb?: bool, cmyk?: bool} (default false: colour numbers stay, their look changes; true: process colours of both models are converted so they look the same; an object converts only the models set)} → as color.documentProfiles — the document's own profiles and intents; an absent key keeps its value, null discards the profile (the working space applies), "working" assigns the working space now, "settings" uses the Color Settings intent
```

### `color.convert`

**Convert Color**

```text
{color: {model: rgb, r, g, b} | {model: cmyk, c, m, y, k} | {model: gray, k}, to: rgb|cmyk|gray|lab} — through the document's colour spaces (the working spaces without a document)
```

### `color.documentProfiles`

**Document Profiles**

```text
{} → {rgb: name|null, cmyk: name|null, rgbEffective, cmykEffective, solidIntent, imageIntent, blendIntent (each an intent or "settings"), missing: [profile names not available], enabled: bool}
```

### `color.extractTheme`

**Extract Color Theme**

```text
{id?: selected image frame} → {from, colors: [up to five RGB hex colours]} — samples the source raster, ignoring transparent pixels; at most 16 million pixels
```

### `color.loadProfile`

**Load Profile…**

```text
{path} — an ICC profile (.icc/.icm) to use as a working space or proof target
```

### `color.sample`

**Sample Color (Eyedropper)**

```text
{at: [x,y] (spread coords), spread?, target?: fill|stroke, ids?, matchFrom?: id} → {color: "#rrggbb", swatch, from: image id} — the Eyedropper on a placed image: the colour the page shows at the point as the canvas draws it in Normal view (an unnamed colour; Preview mode and Proof Colors are not followed, so non-printing objects over the image are sampled too) fills the selected text, else the selected objects. With no opaque image pixel there, `matchFrom` gives the object whose attributes apply instead (object.matchAttributes)
```

### `color.settings`

**Color Settings**

```text
{rgb?: working RGB profile, cmyk?: working CMYK profile, intent?: perceptual|relative|saturation|absolute, bpc?: bool, enabled?: bool (colour management on; off: sRGB and Device CMYK, profiles ignored), rgbPolicy?: off|preserve|convert, cmykPolicy?: off|preserve|preserveNumbers|convert, askOpenMismatch?: bool, askPasteMismatch?: bool, askOpenMissing?: bool, preset?: name of a Color Settings preset (applies first; the other params override it)} → {preset: the preset the settings equal, or null, rgb, cmyk, intent, bpc, enabled, rgbPolicy, cmykPolicy, askOpenMismatch, askPasteMismatch, askOpenMissing, engine, profiles} — the working settings; documents' own profiles apply on top of them
```

## condition

### `condition.apply`

**Apply Condition**

```text
{name, on?: bool (default true), only?: bool (remove the others)} — to the selected text; `name: null` with `only` removes all
```

### `condition.delete`

**Delete Condition**

```text
{name} — the text it was applied to stays (shown)
```

### `condition.list`

**Conditions**

```text
{} → [{name, color, visible}]
```

### `condition.new`

**New Condition…** · menu: Window › Type & Tables › Conditional Text

```text
{name, color?: [r, g, b], visible?} → {name}
```

### `condition.options`

**Condition Options…**

```text
{name, to?: new name, color?: [r, g, b], visible?: bool}
```

## conveyor

### `conveyor.clear`

**Clear Conveyor**

```text
{}
```

### `conveyor.collect`

**Collect**

```text
{ids? (default: the selection)} — each object onto the Content Collector conveyor → {count}
```

### `conveyor.list`

**Conveyor**

```text
{} → [name]
```

### `conveyor.place`

**Place**

```text
{index? (0), spread?, x?, y?, keep?: bool (stay on the conveyor)} — the Content Placer: the collected object at x/y (top-left) → as `snippet.place`
```

## data

### `data.fields`

**Data Fields**

```text
{csv? | rows? | path? | bytes? | base64?, name?, delimiter?, sheet?} → [{name, kind, uses}]; no params reads the linked source and does not attach one
```

### `data.merge`

**Create Merged Document…**

```text
{csv? | rows? | path? | bytes? | base64?, name?, delimiter?, sheet?, records?, one?, range?, perPage?, arrange?, insets?, columnSpacing?, rowSpacing?, fitting?, center?, linkImages?, limit?, spread?: removed (passing it is an error)} → {records, pages, missingImages, oversetStories, warnings}
```

### `data.options`

**Data Merge Options**

```text
{records?, one?, range?, perPage?, arrange?, insets?, columnSpacing?, rowSpacing?, fitting?, center?, linkImages?, limit?}
```

### `data.placeholder.add`

**Insert Field**

```text
{field, role?: text|image|qr|hyperlink, story?, at?, end?, item?} → {id}; an image field at a text insertion point merges as an inline image; with the insertion point in a table cell or a note → {cell: true, marker} (a typed marker, not an anchored placeholder; an image field there is an error unless role is text)
```

### `data.placeholder.remove`

**Remove Field**

```text
{id}
```

### `data.preview`

**Preview Record**

```text
{record?: n} → fill the template with that record (session only)
```

### `data.preview.stop`

**Stop Preview**

```text
{} → restore the unfilled template
```

### `data.source.remove`

**Remove Data Source**

```text
{} → drop the source; placeholders stay
```

### `data.source.select`

**Select Data Source…**

```text
{path | bytes|base64, name, delimiter?: comma|tab|semicolon, sheet?} → {fields, records, warnings}
```

### `data.source.update`

**Update Data Source**

```text
{} → re-read the linked file
```

## dictionary

### `dictionary.hyphenate`

**Hyphenate**

```text
{word, language?} → {word, source: "patterns"|"dictionary"|"heuristic"|"none"}: `word` with ~ at each break composition would use without hyphenation exceptions or paragraph limits (a literal ~ as \~), and where the breaks came from; `none` and no ~ for a word that isn't hyphenated. `language`: a language name or key (`fr-ca`); default the document's default language, else English
```

### `dictionary.mergeIntoDocument`

**Merge User Dictionary**

```text
{} → {added, removed, exceptions}: copy every user dictionary's added words, removed words and hyphenation exceptions into the document's lists; the document's own entry for a word wins
```

## document

### `document.epubSplit`

**EPUB Split Document**

```text
{split?: "off"|"exportTags"|{style: name}} — EPUB Export Options › Split Document, stored with the document: one content file (off, the default), a file before each paragraph whose style has Export Tagging › Split Document on (exportTags), or before each paragraph of one style → {split}
```

### `document.history`

**History**

```text
{}
```

### `document.history.states`

**History States**

```text
{}
```

### `document.inspect`

**Inspect Document**

```text
{} → pages, spreads, items, stories (with overset), styles, swatches, selection
```

### `document.keepPrintSettings`

**Keep Print Settings**

```text
{kind: print, settings?, keep?, clear?: as document.outputSettings takes them} — stores the print settings with the document as a print does: the document is modified, but there is no undo step, and undo and redo leave the settings as they are, up to an undoable change of them; refused inside script.run → {kind, settings: object|null}
```

### `document.list`

**List Documents**

```text
{}
```

### `document.outputSettings`

**Document Output Settings**

```text
{kind: pdfExport|print, settings?: object (the keys a document keeps of file.exportPdf (pdfExport) or file.print (print): spreads, bleed, slug, marks, standard, compressImages, compression, output, flatten, tagged; pdfExport also media, fullScreen, bookmarksPanel, pageLayout, view; print also copies, collate, duplex, scaling, colorMode, textAsBlack, colorManagement, grayscale, sequence, reverseOrder, sendData, outputResolution, fonts, asBitmap, bitmapResolution, pagesPerJob, layers, nonPrinting, printBlankPages, guides, inks, allSpotsToProcess, flip, negative, plateResolution, separationsOutput, simulateOverprint, paper, orientation, position, scale, tile, thumbnails; each value one the command accepts), keep?: [setting names] (with settings: those stay as they are stored, whether or not this build knows or accepts them, and those nothing is stored for stay without; a value settings has for one is only checked, together with the others), clear?: bool (remove them)} — output settings stored with the document, which file.exportPdf and file.print use with useDocumentSettings; without settings or clear, a query → {kind, settings: object|null}
```

### `document.preferences`

**Document Preferences**

```text
{horizontalUnits?, verticalUnits?: points|picas|inches|millimeters|…, keyboardIncrement? (pt), kerningIncrement? (1/1000 em: Alt+Left/Right in text), baselineGrid?: {start, increment, relativeTo, color, viewThreshold}, grid?: {horizontal, vertical, subdivisions, color, inBack}, pasteboard?: [h, v], marginColor?, columnColor?, bleedColor?, slugColor?: [r, g, b], advancedType?: {superscriptSize, superscriptPosition, subscriptSize, subscriptPosition} (%), overprintBlack?, glyphFallback? (draw characters the font lacks from fallback fonts; off: as the font's missing-glyph box), rulerOrigin?: spread|page|spine (what rulers and X/Y measure from, with the zero point), composeUsing?: userDictionary|document|both (the hyphenation exceptions that compose the document: the user dictionaries', the document's, or both with the document's entry first)} → those settings
```

## edit

### `edit.cancelPreview`

**Cancel Preview**

```text
{} — the document goes back to how it was before the preview
```

### `edit.clear`

**Clear** · menu: Edit · shortcut: `Delete`

```text
{ids?} — delete selected items (or the selected text, points or ruler guides); selected table cells are emptied (table.clearCells)
```

### `edit.commitPreview`

**Commit Preview**

```text
{} — the open preview becomes one undo step
```

### `edit.copy`

**Copy** · menu: Edit · shortcut: `Cmd+C`

```text
{} → {text} when text is selected (with formatting, footnotes, markers) or cells are (TAB between cells, LF between rows); whole rows or columns of a table are also kept for Table › Paste Before/After
```

### `edit.cut`

**Cut** · menu: Edit · shortcut: `Cmd+X`

```text
{} → {text} when text or cells are selected; cut cells are emptied, their rows and columns stay
```

### `edit.deselectAll`

**Deselect All** · menu: Edit · shortcut: `Cmd+Shift+A`

```text
{}
```

### `edit.duplicate`

**Duplicate** · menu: Edit · shortcut: `Cmd+Alt+Shift+D`

```text
{}
```

### `edit.history.clear`

**Clear History**

```text
{}
```

### `edit.history.delete`

**Delete History State**

```text
{index: integer from 1 (the state to delete; it and every later state go; the starting state 0 can't be deleted)}
```

### `edit.history.go`

**Go to History State**

```text
{index: integer}
```

### `edit.history.newDocument`

**New Document from History State**

```text
{index?: integer (default: the current state)}
```

### `edit.paste`

**Paste** · menu: Edit · shortcut: `Cmd+V`

```text
{inPlace?: bool, spread?: index (0), text?: clipboard text (formatted when it is the text copied here), plainText?: bool (false; true uses destination formatting for supplied text and ignores html), html?: the system clipboard's HTML (another application's copy; at an insertion point outside table cells, markup holding a table pastes as formatted text with that table, else `text` pastes, with a warning when the markup's tables hold more than 250,000 cells together; links paste as their text, with a warning; images embedded in the markup as data: addresses are left out, with a warning, and images it only points to are left out without one; ignored with clipboardPaste textOnly and with cells selected), at?: [x, y] (spread coordinates of a new text frame's center), askProfiles?: bool, profiles?: {rgb?, cmyk?: keep|convert}}. The desktop app can supply system clipboard text. If the engine receives no text, it pastes from the session clipboard according to the selection. With plainText false, null or an empty string supplies no text. With plainText true, supplied text must be a nonempty string. With no insertion point, text becomes a new text frame. Copied objects and formatted text whose colour profiles differ from this document's follow the colour policy or `profiles`; with askProfiles and Ask When Pasting on, nothing is pasted and the result is {profileQuestion: {rgb?, cmyk?: {from, to}}}. With cells selected, tab-separated text or copied cells fill the cells from the top-left selected cell; refused when the table is too small. Text fills rows by lines and columns by TABs, each cell keeping its formatting; an insertion point in a cell counts as that cell selected when the text holds a TAB. Cells or a table copied here replace the selected cells from the top-left one, with their fill, strokes and cell style; the target's merges stay. With an insertion point in a cell and no cells selected, a copied table or copied cells are nested in that cell as a table (tables nest at most 8 deep). With plainText true and text supplied, copied cells or a copied table paste as that text. Result for a cell paste: {cells, rows, cols, skipped, warnings?}; for objects: {ids, droppedActions?: button actions the copies lost because what they act on stayed in the other document}. Any of them can have warnings, among them the shortcuts of incoming styles that were not kept
```

### `edit.pasteImage`

**Paste Image**

```text
{base64: an image file (PNG/JPEG/GIF/WebP/TIFF/BMP) or a PDF or EPS as base64, name?: its name in the Links panel ending in an image extension (.pdf or .eps for a PDF or EPS; default "Pasted image.png"), spread?, at?: [x, y] (spread coords of the image's center; default the first page's center)} → {id, asset} — embedded; a selected empty frame takes the image, otherwise a new frame holds it at the size File › Place gives it (the resolution stored in the file, or one point per pixel when the file stores none) and at most 60% of the page width
```

### `edit.pasteInPlace`

**Paste in Place** · menu: Edit · shortcut: `Cmd+Alt+Shift+V`

```text
{spread?: index (0), text?: nonempty clipboard text at a caret, plainText?: bool (false; true uses destination formatting for supplied text), askProfiles?: bool, profiles?: {rgb?, cmyk?: keep|convert}} — at an insertion point or with cells selected, pastes as edit.paste does; colour profiles and result as edit.paste
```

### `edit.pasteInto`

**Paste Into** · menu: Edit · shortcut: `Cmd+Alt+V`

```text
{id?, askProfiles?: bool, profiles?: {rgb?, cmyk?: keep|convert}} — the copied objects become the content of the selected frame (or `id`), clipped by it; colour profiles as edit.paste → {id: the frame, items: how many objects went into it, droppedActions?: as edit.paste, warnings?: the shortcuts of incoming styles that were not kept}
```

### `edit.pasteSvg`

**Paste Vector Art**

```text
{svg: markup (what Illustrator, VectorCraft or Figma put on the clipboard), spread?, at?: [x, y] (spread coords of the art's centre; default the first page's centre)} → {ids, warnings} — paths with their fills and strokes, groups as groups, text as outlines
```

### `edit.pasteWithoutFormatting`

**Paste without Formatting** · menu: Edit · shortcut: `Cmd+Shift+V`

```text
{text?} — plain text at the insertion point, in the format there; fills table cells as edit.paste with plainText does
```

### `edit.preview`

**Preview Change**

```text
{label, command, params?} — run `command` on the document as it was before the preview began, replacing the last preview; the first call opens a preview named `label` (the undo step's name)
```

### `edit.redo`

**Redo** · menu: Edit · shortcut: `Cmd+Shift+Z`

```text
{}
```

### `edit.selectAll`

**Select All** · menu: Edit · shortcut: `Cmd+A`

```text
{} — all items on the active spreads (in a window, not those on hidden spreads it doesn't show), or all text in the story
```

### `edit.stepAndRepeat`

**Step and Repeat…** · menu: Edit · shortcut: `Cmd+Alt+U`

```text
{count?: 1..1000, dx?, dy?, rows?, columns?, ids?} — copies of the selection (or ids) offset by (dx, dy); a selected ruler guide is copied by `dx` when vertical and by `dy` when horizontal (the other offset is ignored, each distance once so a grid never stacks two copies on one spot, copies stay within 1000000 pt of the spread origin) → {created, guides: [{spread: {kind, index}, page, index}]}; with rows/columns, a grid of at most 1000 cells, and at most 1000 item copies including group contents → {created, ids: the copies}
```

### `edit.transparencyBlendSpace`

**Transparency Blend Space** · menu: Edit › Transparency Blend Space

```text
{space: cmyk|rgb} — the colour space transparency is composited in for output
```

### `edit.undo`

**Undo** · menu: Edit · shortcut: `Cmd+Z`

```text
{}
```

## endnote

### `endnote.delete`

**Delete Endnote**

```text
{story, id} — removes the reference and its text
```

### `endnote.edit`

**Edit Endnote**

```text
{story, id, text}
```

### `endnote.insert`

**Insert Endnote** · menu: Type

```text
{text?} — a reference at the insertion point; the first one makes the endnote frame on a new last page → {story, id, frame}
```

### `endnote.list`

**Endnotes**

```text
{} → [{story, id, number, text}] in numbering order
```

### `endnote.options`

**Document Endnote Options…** · menu: Type

```text
{style?: arabic|upperRoman|lowerRoman|upperLetters|lowerLetters|kanji, startAt?, prefix?, suffix?, heading?, headingStyle?, paraStyle?, separator?} → the options
```

## file

### `file.activate`

**Activate Document**

```text
{index}
```

### `file.bookletPlan`

**Booklet Plan**

```text
{type?: saddleStitch|perfectBound|twoUpConsecutive|threeUpConsecutive|fourUpConsecutive (default saddleStitch), pages?: "1-3,5" (several impositions separated by `;`, such as "1-2,27-28; 3-26" for a cover and the inside, or a list of such ranges) | [1,3] (default all), pageNumbering?: absolute|section (as file.exportPdf), signatureSize?: 4–1024 (perfectBound: pages per signature, a multiple of 4; default 16), spaceBetween? (pt, a negative one is 0; no effect on saddleStitch), bleedBetween? (pt; perfectBound: how far objects reach past the page's edge into the gap, up to half of it), creep?: -1440–1440 (pt; saddleStitch and perfectBound: negative moves the pages of inner sheets toward the spine, positive those of outer sheets away from it), binding?: left|right (default the document's), printBlankPages?: bool (default true; false leaves out pages that print nothing), printBlankSpreads?: bool (default true; false leaves out sheets blank on both sides), autoMargins?: bool (default true: as wide as the marks, the bleed and creep need), margins?: {top, bottom, left, right} | [top, bottom, left, right] (pt, with `autoMargins: false`; default 0), paper?: preset name (layout.pageSize presets) or [w, h] (pt; default the printer spread with its margins), orientation?: portrait|landscape (default the spread's), scaleToFit?: bool (default true: spreads larger than the paper are scaled down; false cuts them off), marks?, bleed?, output?, layers?, nonPrinting?, guides? (as file.exportPdf), title? (of the PDF), created?: Unix seconds (the date in the page information), sequence?: all|odd|even (printer spreads, counted from 1), reverseOrder?: bool, print?: bool (send it to a printer instead of returning or writing it; not with `path`), printer?, copies?, collate?, duplex?: "auto"|"default"|"off"|"longEdge"|"shortEdge" (auto, the default: two-sided, flipping on the short edge of a landscape sheet and the long edge of a portrait one; one-sided with sequence odd or even, unless duplex is given, here or in the preset or stored settings), scaling?: shrinkToFit|exact (as file.print, given here only: one of the preset or stored settings is left out), colorMode?: unchanged|gray, grayscale? (the older form of colorMode gray), media?, driverOptions? (as file.print), dryRun?: bool (build and preview the print job, submit nothing), preset?: name, useDocumentSettings?: bool (as file.print; settings a booklet can't use are left out with a warning)} — what file.printBooklet would write with the same parameters, without writing or printing → {parts: [{part (its number among those asked for, from 1), pages, type, signatures, sheets, spreads, pageSize, trim, margins: [top, bottom, left, right], sheetSize, scale}], spreads: [{index, part, signature, sheet (within its signature, 0 the outermost), face: front|back, cells: [page or null], blank, shift, rects: [[x, y, w, h]], visible (what is drawn of each page within its rect, cut where creep moves it past the fold or past margins that are too small; null for a blank cell), overflow}], conflicts: [{level: error|warning|info, code, message}]}; lengths in points on the sheet, except pageSize; consecutive types have no signatures, sheets or faces; an error is why file.printBooklet would refuse; skippedHidden: how many pages on hidden spreads were left out, when there are any
```

### `file.clearRecent`

**Clear Recent Files** · menu: File › Open Recent

```text
{} — empty File › Open Recent
```

### `file.close`

**Close** · menu: File · shortcut: `Cmd+W`

```text
{index?}
```

### `file.deleteExportPreset`

**Delete Export Preset**

```text
{name} → {warning?} — a saved export preset; `warning` says when a default or old name naming it could not be cleared, after it is deleted (also `preset.*` with kind `exportJob`)
```

### `file.deletePreset`

**Delete Document Preset**

```text
{name} → {warning?} — a saved document preset; `warning` says when a default or old name naming it could not be cleared, after it is deleted (also `preset.*` with kind `document`)
```

### `file.exportBatch`

**Export Layouts and Versions…** · menu: File

```text
{job?: {layouts?: [layout names] (default all), combine?: bool (PDF: all the layouts in one file), fileName?: "{document} - {layout}" (also {version}, {date}), versions: [{name, format: pdf|png|jpeg, bleed?, marks?: {crop?, bleed?, pageInfo?}, standard?: none|x4|a2b, spreads?, compressImages?, ppi?: 150, quality?: 85}], folders?: bool (default true: a folder per version)}, preset?: name (instead of or under `job`; also `preset.*` with kind `exportJob`), dir?: folder to write into, dryRun?: bool (list the files only), date?: "YYYY-MM-DD" (for {date})} → {files: [{path, version, layout, pages, bytes, base64? (no dir)}], warnings, skippedHidden? (how many pages on hidden spreads were left out)}
```

### `file.exportEpub`

**Export EPUB (Reflowable)…** · menu: File

```text
{path?, title?, author?, language?: "en", identifier?: str (dc:identifier; a stable urn:uuid by default), coverImage?: path (a PNG or JPEG as the cover), tocTitle?: str (the table of contents' title; from the language by default), cover?: bool (the first page as the cover image), embedFonts?: bool (package the stylesheet's fonts whose licence allows it, whole files), split?: "off"|"exportTags"|{style: name} (Split Document for this export, not stored; the document's `document.epubSplit` by default), fixedLayout?: bool (pre-paginated: each page as an image with its text)} → {path, bytes, warnings} (no path: {base64, bytes, warnings}); warnings name images without alt text, exported as decorative, and fonts that could not be embedded; skippedHidden: how many pages on hidden spreads were left out, when there are any (a story that is also on a visible spread is written whole)
```

### `file.exportFixedEpub`

**Export EPUB (Fixed Layout)…** · menu: File

```text
{path?, title?, author?, language?} — pre-paginated EPUB → {path, bytes, pages, warnings} (no path: {base64, bytes, pages, warnings}); warnings name the button actions it doesn't carry; skippedHidden: how many pages on hidden spreads were left out, when there are any
```

### `file.exportHtml`

**Export HTML…** · menu: File

```text
{path?, title?, language?} — one self-contained page (styles inline, images embedded), stories and graphics in reading order → {path, bytes, warnings} (no path: {text, bytes, warnings}); skippedHidden: how many pages on hidden spreads were left out, when there are any (a story that is also on a visible spread is written whole)
```

### `file.exportIdml`

**Export IDML…**

```text
{path?, embedImages?: true} — writes an IDML package to `path`, or returns {base64} without a path; `warnings` names each image written as a link because the embedded-image limit was reached, and each Bounding Box crop of a PDF that can't be read, written with only its size, and says when hyphenation exceptions are not written and when next or previous page number markers are written as the current page number. An own-file path refuses with onDiskChanged if the disk contents changed, or diskVersionUnavailable when verification is unavailable; use a different path to keep the edits
```

### `file.exportJpeg`

**Export JPEG…** · menu: File

```text
{path?: "page.jpg" (several images become page-1.jpg, page-2.jpg, …; a spread, page-2-3.jpg), pages?: "1-3,5" | [1,3] (1-based positions; default all), pageNumbering?: absolute|section (how a string `pages` names pages: absolute, the default, by position; section, as the page box names them: page names such as ii, Prefix:N for page N of the section with that prefix, a prefix alone for its whole section, +n for the n-th page whatever its name; names match without case and Prefix:N- ends with that section; file.exportPng and file.exportJpeg alike), spreads?: bool (one image per spread the pages are on, rather than one per page), ppi?: number (72..=1200; default 300), quality?: int (1..=100; default 85), colorSpace?: rgb|cmyk|gray (default rgb; cmyk converts to the working CMYK space of the colour settings and embeds its profile when it has one; converted from the RGB rendering, so a 100% K black comes out as a rich black), bleed?: bool (include the document bleed)} → {files: [{path, page, pages, bytes, width, height}], pages, warnings} (no path: {images: [{page, pages, base64, …}], pages, warnings}); the file records the ppi as its print resolution; skippedHidden: how many pages on hidden spreads were left out, when there are any
```

### `file.exportPdf`

**Export PDF…** · menu: File

```text
{path?, preflight?: off (default)|warn|block (check the document first with its preflight profile: warn adds a warning that counts the errors and warnings, block writes nothing when there are errors), pages?: "1-3,5" | [1,3] (1-based positions: "1" is the first page, which ui.render and app.export take as page 0; default all), pageNumbering?: absolute|section (how a string `pages` names pages: absolute, the default, by position; section, as the page box names them: page names such as ii, Prefix:N for page N of the section with that prefix, a prefix alone for its whole section, +n for the n-th page whatever its name; names match without case and Prefix:N- ends with that section), flatten?: high|medium|low|ppi|{gradientPpi: ppi} (Transparency Flattener: spreads with transparency are rasterised; with standard x1a, the resolution complex transparent regions are rasterized at: high 300, medium 150, low 72, default 300; the object's other settings are accepted but not applied, with a warning), spreads?: bool, fullScreen?: bool, bookmarksPanel?: bool, pageLayout?: single|continuous|twoUp|twoUpCover|twoUpContinuous, view?: fitPage|fitWidth|actual, advanceSeconds?: number (interactive PDF), layers?: visiblePrintable|visible|all (whose objects are drawn: the layers shown and set to print, the default; those shown; every layer, hidden ones too. A hidden object is never drawn), nonPrinting?: false (draw objects set as nonprinting too), guides?: false | true | {rulers?, baselineGrid?} (draw the ruler guides, margins and columns, and the baseline grid, over the pages as on screen; guides on a hidden layer stay hidden), bleed?: bool (the document bleed) | number | [top, bottom, inside, outside] (the export's own bleed in pt, 0–432), slug?: bool (the document's slug area prints and the media box takes it in) | number | [top, bottom, inside, outside] (a slug area of the export's own in pt, 0–432), marks?: bool (true: crop, bleed and pageInfo) | {crop?, bleed?, registration?, colorBars? (CMYK patches; left out of RGB output), pageInfo?, type?: "default"|"japanese" (double crop marks and center marks), weight?: pt up to 6, default 0.25, offset?: 0–720 pt from the page, default 6 (raised to clear the bleed)}, standard?: "none"|"x4"|"x1a"|"a2b" (x1a: PDF/X-1a:2003, the PDF/X-4 file flattened in its inks by craft-prepress: no transparency, only CMYK, gray and spot color), fonts?: subset|complete (embed the glyphs used, the default, or every glyph of the fonts that allow it), compressImages?: bool (legacy: colour and grey classes whose compression is auto are JPEG, at their quality when they name one, else 90; never a CMYK raster), compression?: {color?, gray?: {downsample?: none|bicubic|average|subsample, ppi?: 9–2400 (target), abovePpi?: 9–2400 (images above it are downsampled; default 1.5× ppi), compression?: auto|zip|jpeg (auto: a JPEG stays JPEG, other images lossless), quality?: maximum|high|medium|low|minimum (JPEG 95|80|60|40|20)}, mono?: {downsample?, ppi?, abovePpi?, compression?: zip (monochrome images are always written lossless, including a black-and-white JPEG the class downsamples)}, compressText?: bool (default true)} (Compression, craft-pdf's settings model; default no downsampling, auto; jpeg2000, none and the CCITT and run-length codecs are refused; the effective resolution is pixels over the widest width the image is drawn at; a JPEG is re-encoded only when downsampled or converted into the Output destination; a CMYK raster (a placed CMYK TIFF, Photoshop file or JPEG, or an image converted into the destination) is written as CMYK JPEG when it is opaque and the colour class's compression is jpeg, or auto with a JPEG source, else lossless, and a CMYK JPEG neither downsampled nor converted into another profile is passed through, or written lossless when it has no APP14 marker; transparent and monochrome images stay lossless), output?: {conversion?: none|destination|preserveNumbers (destination: RGB becomes the destination CMYK, and working-space CMYK is converted when the destination is another profile, and a CMYK JPEG with its own CMYK profile is converted from it unless it is the destination; preserveNumbers keeps CMYK numbers; rendering intent and black point compensation from color.settings), destination?: a CMYK profile name from color.settings (default, or "Document CMYK": the working CMYK; load a file with color.loadProfile first), or "sRGB IEC61966-2.1" (either conversion: colours, spot colours, CMYK images, gradients and blending in sRGB, with no CMYK and no CMYK profile in the file, except what placed PDF and SVG content brings, which keeps its own colours; left out with a warning in PDF/X)} (Output, craft-pdf's settings model; a converting export blends in the destination and, in PDF/X, names it as the output intent; PDF/A stays RGB; profiles, outputIntent, outputCondition, outputConditionId, registry and trapped are refused unless left at their defaults), tagged?: bool (structure tree: stories as paragraphs, figures with alt text), media?: bool (interactive: embed placed video and sound), title?, author?, created?: int (creation date in Unix seconds; default now, for reproducible files), preset?: name (a built-in PDF preset, see file.pdfPresets, matched without case: its settings, under the keys given here), useDocumentSettings?: bool (the PDF export settings stored with the document, see document.outputSettings, under the keys given here; none stored: none; not with preset)} → {path, bytes, pages, warnings} (no path: {base64, …}); skippedHidden: how many pages on hidden spreads were left out, when there are any
```

### `file.exportPng`

**Export PNG…** · menu: File

```text
{path?: "page.png" (several images become page-1.png, page-2.png, …; a spread, page-2-3.png), pages?: "1-3,5" | [1,3] (1-based positions; default all), pageNumbering?: absolute|section (how a string `pages` names pages: absolute, the default, by position; section, as the page box names them: page names such as ii, Prefix:N for page N of the section with that prefix, a prefix alone for its whole section, +n for the n-th page whatever its name; names match without case and Prefix:N- ends with that section; file.exportPng and file.exportJpeg alike), spreads?: bool (one image per spread the pages are on, rather than one per page), ppi?: number (72..=1200; default 300), colorSpace?: rgb|gray (default rgb), transparent?: bool (no canvas or paper fill, so the PNG's alpha is the artwork's), bleed?: bool (include the document bleed)} → {files: [{path, page, pages, bytes, width, height}], pages, warnings} (no path: {images: [{page, pages, base64, …}], pages, warnings}); the file records the ppi as its print resolution; skippedHidden: how many pages on hidden spreads were left out, when there are any
```

### `file.exportPptx`

**Export PowerPoint…** · menu: File

```text
{path?, pages?: "1-3,5" | [1,3] (1-based positions; default all), pageNumbering?: absolute|section (how a string `pages` names pages: absolute, the default, by position; section, as the page box names them: page names such as ii, Prefix:N for page N of the section with that prefix, a prefix alone for its whole section, +n for the n-th page whatever its name; names match without case and Prefix:N- ends with that section), lineBreaks?: keep|reflow (keep: DesignCraft's lines, spacing and leading; reflow: one box per frame, PowerPoint sets the lines), rasterize?: bool (default true: objects PowerPoint can't show — placed PDF/EPS, type on a path, some effects — go in as 300 ppi images), embedFonts?: bool (default false, as PowerPoint's own save does; true embeds the TrueType fonts whose licences allow it), title?, author?} — every page as a slide of editable shapes, pictures, text boxes and tables → {path, bytes, slides, warnings} (no path: {base64, …}); skippedHidden: how many pages on hidden spreads were left out, when there are any
```

### `file.exportPresets`

**Export Presets**

```text
{} → {presets: [{name, job, builtIn}], versions: [the ready-made versions]} (also `preset.*` with kind `exportJob`)
```

### `file.exportText`

**Export Text…** · menu: File

```text
{path?, format?: "txt"|"rtf"|"tagged" (Tagged Text; default from the path, else txt), story?, frame?} — the story being edited or of the selected frame → {path, bytes} (no path: {text, bytes})
```

### `file.exportXml`

**Export XML…** · menu: File

```text
{path?} — the tagged content in reading order → {path, bytes} (no path: {text})
```

### `file.flattenerPreview`

**Flattener Preview**

```text
{flatten?: high|medium|low|ppi (as file.exportPdf; default medium; the preview shows only the effect of the resolution: a settings object's members other than gradientPpi are ignored, without a warning here), page?: 1-based page position (default: every spread)} — what Export PDF's transparency flattener rasterises → {ppi, spreads: [{spread, whole (every page an image, for transparent parent items), regions: [{x, y, width, height}] (pt, spread), transparent: [ids], affected: [ids] (drawn into the regions)}]}; parent items are listed by their ids on the parent; an object on a layer that doesn't print makes no region (export's image of it doesn't print), though export's warning counts it
```

### `file.idmlLosses`

**IDML Losses**

```text
{} → {editorialNotes, endnotes, hyphenationExceptions, brokenCellLinks, colorProfiles: bool, outputSettings, inkSettings, removedWords, composeUsing: bool, presets, trapAssignments}: what saving the document as IDML would lose (editorial notes, hyphenation exceptions, the document's colour profiles and intents, the print and density settings of inks without a spot swatch, the document's removed words, the presets embedded in it and its pages' trap preset assignments aren't written; endnotes become plain text in the endnote frame; brokenCellLinks counts the table cells whose broken style link isn't written, so they follow their table style again; output settings stored with the document aren't written, outputSettings counting the kinds stored; `composeUsing` is true when Compose Using isn't both lists, which IDML doesn't keep). A `.idml` save refuses while any count is non-zero or a flag is true, unless allowLoss
```

### `file.importXml`

**Import XML…** · menu: File

```text
{path | text} — each element's content goes into the next text frame with that tag (child elements of mapped tags become paragraphs in their style) → {placed, unmatched}
```

### `file.info`

**File Info…** · menu: File

```text
{documentTitle?, author?, description?, keywords?: ["a", "b"] | "a; b", copyrightNotice?, copyrightInfoUrl?}: each field given replaces the stored one ("" or null clears it) → the file info
```

### `file.info.get`

**File Info**

```text
{} → the file info, without changing the document
```

### `file.new`

**Document…** · menu: File › New · shortcut: `Cmd+N`

```text
{preset?: "Letter"|"A4"|… or a saved preset (file.savePreset; also `preset.*` with kind `document`; without it, the default document preset when preset.setDefault set one), intent?: print|web|mobile, units?: points|picas|inches|inchesDecimal|millimeters|centimeters|ciceros|agates|pixels|q|ha (ruler units only; anything else is refused), width? (pt), height? (pt), pages?, startPage?, facingPages?, binding?: leftToRight|rightToLeft (anything else is refused), columns?, gutter? (pt), margins?: number|{top,bottom,inside,outside} (pt), bleed?, slug?: n | [top, bottom, inside, outside] (pt), title?, primaryTextFrame?: bool} — all size parameters (width, height, gutter, margins, bleed, slug) are in points (72 pt = 1 in, 72/25.4 pt = 1 mm); `units` sets the document's ruler units only
```

### `file.newSample`

**Sample Document** · menu: Help

```text
{} — a multi-page magazine sample
```

### `file.open`

**Open…** · menu: File · shortcut: `Cmd+O`

```text
{path, askProfiles?: bool (apply no colour-management policy to a model whose case has its Ask toggle on, and list it under profileQuestions), profiles?: {rgb?, cmyk?: keep|convert|discard} (overrides the policies and Ask)} — a DesignCraft or IDML file (recognised by its content, so the extension may be missing), or an InDesign .indd/.indt (recognised by its signature or extension, converted to IDML; its conversion warnings join `warnings`); the fonts in a `Document Fonts` folder beside it load first → {index, documentFonts: faces loaded, warnings: font files skipped, GREP styles whose pattern can't compile, Based on Parent links cleared and, for IDML and InDesign files, package parts missing; warningItems (IDML and InDesign files): per warning, the id of the frame it is about, or null; colorProfiles: {rgb, cmyk: {document, working, action: none|kept|dropped|converted|missing}}, profileQuestions?: [{model: rgb|cmyk, kind: mismatch|missing, document, working}], wordListConflicts: words the document's hyphenation exceptions and the user dictionaries' (for a language its text uses, or All Languages) break differently, counted while Compose Using is `both`}
```

### `file.openBytes`

**Open Bytes**

```text
{name, base64, askProfiles?, profiles? (as file.open)} — DesignCraft JSON, an IDML package or an InDesign .indd/.indt → {index, warnings, colorProfiles, profileQuestions? (as file.open)}
```

### `file.openIdml`

**Open IDML**

```text
{path | base64, name?, askProfiles?, profiles? (as file.open)} — opens an IDML package, or an InDesign document or template (.indd, .indt: converted to IDML first; its conversion warnings join `warnings`), as a new document (linked images are read next to the file or from its Links/ folder; the fonts in a `Document Fonts` folder beside it load first) → {index, documentFonts, warnings: conversion warnings, package parts missing, font files skipped, GREP styles whose pattern can't compile; colorProfiles, profileQuestions? (as file.open)}
```

### `file.openPackage`

**Open Package**

```text
{files: [{path, base64}], askProfiles?, profiles? (as file.open)} — a package folder handed over as files (the web build can't look beside a file): opens its document (DesignCraft, IDML or InDesign; the one nearest the top) with the fonts of the `Document Fonts` folder beside it, for that document alone (as file.open loads them beside a file). A zip of a package given to file.openBytes opens the same way → {index, document: its path, documentFonts: faces loaded, warnings, colorProfiles, profileQuestions? (as file.open)}
```

### `file.openRecent`

**Open Recent File**

```text
{index, askProfiles?, profiles? (as file.open)} — reopen entry `index` of File › Open Recent (as file.open); a file that is gone is an error and stays listed
```

### `file.package`

**Package…** · menu: File

```text
{dir: folder to create, preflight?: off (default)|warn|block (check the document first with its preflight profile: warn adds a warning that counts the errors and warnings, block writes nothing when there are errors), idml?: true, pdf?: false|true|{…options of file.exportPdf, pageNumbering?, preset? and useDocumentSettings? included (the document's sections and stored PDF export settings)}, instructions?: text} — the document (its placed files relinked to Links/), Links/, the font files that draw its text in Document Fonts/ (fallback fonts included; unless their licence restricts it), an IDML copy (linking the files in Links/, nothing embedded), an optional PDF and a report → {dir, files, report, warnings: link, IDML and PDF export warnings (the IDML copy's include settings it can't hold, such as those of inks without a swatch), and each Bounding Box crop of a PDF that can't be read, which the IDML copy writes with only its size}
```

### `file.pageSizes`

**Page Sizes**

```text
{pages?: "1-3,5" | [1,3] (default all), pageNumbering?: absolute|section (as file.exportPdf), spreads?: false (count each page by its spread: the size its pages share, or the spread's outline when they differ)} → {sizes: [{width, height (pt), pages: [1-based positions, ascending; with spreads the first page of each spread]}]}, in the order each size first comes. The sizes of the document's pages; file.printerMedia has a printer's papers
```

### `file.paperSizes`

**Paper Sizes**

```text
{} → {sizes: [{id, name, width, height (pt)}]}: the named papers file.print takes as paper.size, each upright. file.printerMedia lists the papers of one printer
```

### `file.pdfPresets`

**PDF Presets**

```text
{} → {presets: [{name, settings}]} — the built-in PDF presets in the order Export PDF lists them; file.exportPdf, file.print, book.exportPdf and file.package's pdf take a name as `preset`
```

### `file.place`

**Place…** · menu: File · shortcut: `Cmd+D`

```text
{path?|base64?, name?, embed? (keep the file's bytes in the document; default: a graphic placed from a path links to its file, base64 bytes and the web always embed), frame?: id (place into), spread?, x?, y?, width?: finite number > 0 (null: absent), height? (video/audio), pdfPage?: n (1-based, Image Import Options), pdfCrop?: crop|art|trim|bleed|media|contentVisible|contentAll (the box the graphic shows; `width` is the whole page's), loadCursor? (with no frame to fill and no x/y, an image loads into the place cursor, as File › Place), append? (with loadCursor: queue the image after those already loaded instead of replacing them), layoutPage?: n (IDML / .designcraft: that page's objects as a group; the result's droppedActions? counts the button actions they lost because what they act on was not placed, and its warnings? name the shortcuts of incoming styles that were not kept), page?, rect?: [x0,y0,x1,y1] (text: a new frame there), autoflow? (threads one frame per page column from the first frame on, adding pages until the text fits), removeStyles?, styleMap?: {imported name: document style} (for the paragraph and the character style of that name, each where the document has the target in its kind; a style without one is imported), styleConflicts?: useExisting|redefine|autoRename, link? (keep the file linked in the Links panel; default: the linkTextFiles preference), sheet?: {sheet? (a worksheet by its exact name; default: the first), range? ("A1:G15", "B3" or a range name; default: the used range), hidden? (include hidden rows and columns; default true), table?: formatted|unformatted|tabbedText|formattedOnce (default unformatted; formattedOnce: Update Link changes only the cell texts), tableStyle? (with unformatted; default [Basic Table]), align?: current|left|center|right (default current), pictures? (pictures in or over cells become graphic cells; default false), decimals?: 0-15 (fraction digits numbers keep; default: as the spreadsheet's General form shows them), quotes? (typographer's quotes in text cells; default false)} (Spreadsheet Import Options; other files ignore it; place.sheets lists a workbook's sheets and range names), colorProfile?: default|embedded|profile name, renderingIntent?: document|perceptual|relative|saturation|absolute (raster images only, not with loadCursor; without them the Color Settings policy for the image's colour model applies)} — places an image into `frame` when given; otherwise any explicit x/y/spread/width creates a new frame; otherwise uses the selected empty or graphic frame, or creates a new frame; text files (.txt, .docx, .rtf, .md) and spreadsheets (.xlsx, .xls, .ods) go into the insertion point, the selected frame or a new frame on `page`/`rect`; with the insertion point or a text selection in a table cell, into that cell, where every table (a spreadsheet's too) becomes tabbed text: one paragraph per row, cells joined by tabs. Text placed at an insertion point or in a cell is not linked (a warning says so) → for text, {story, pagesAdded, overset, warnings, cell?: {table, row, col} when it went into a cell}
```

### `file.presets`

**Document Presets**

```text
{} → the built-in presets [{name, intent, width, height, units}] (width and height in pt; units is the ruler unit), then the saved ones (with `saved: true` and their `binding`: leftToRight|rightToLeft) (also `preset.*` with kind `document`)
```

### `file.print`

**Print…** · menu: File · shortcut: `Cmd+P`

```text
{preflight?: off (default)|warn|block (check the document first with its preflight profile: warn adds a warning that counts the errors and warnings, block writes nothing when there are errors), printer?, copies?: 1, collate?: true, duplex?: "default"|"off"|"longEdge"|"shortEdge", scaling?: "shrinkToFit"|"exact", colorMode?: "unchanged"|"gray"|"rgb"|"cmyk"|"separations" (gray: pages converted to Rec.709 gray, monochrome requested; rgb: every colour written as sRGB; cmyk: every colour written as CMYK in the printer profile; placed PDFs and SVGs keep their own colours in both, with a warning, unless asBitmap or standard x1a converts the whole page; separations: a grey page for each ink that prints, or a proof of them; rgb and cmyk not with output.conversion or output.destination; a blank output.destination is the same as none given and keeps the stored or the preset's), grayscale?: false (the older form of colorMode gray), textAsBlack?: false (text prints in black, except text in [None], [Paper] or white and text in placed PDFs and SVGs; in the K ink for separations and with simulateOverprint, which therefore shows it as the press prints K alone), colorManagement?: {handling?: "app" (default)|"printer" (the printer converts the colours, so no profile or preserve choice), profile?: a name from file.printProfiles for colorMode rgb or cmyk (default sRGB, or the document's CMYK), preserveRgb?: false (colorMode rgb: RGB colours keep their numbers), preserveCmyk?: false (colorMode cmyk: CMYK colours keep their numbers)}, media?: a paper key from file.printerMedia for the selected CUPS queue, paper?: {size: "default" (the printer's)|an id from file.paperSizes|"custom", and for custom width?, height?: 7.2–14400 pt or "auto" (default; what holds the largest page, and the edges the printer reports it can't print on when it has paper that large), offset?: 0 pt (a strip left blank at the left; the page stands right of it), gap?: 0 pt (paper fed after each page), transverse?: false (the sheet turned a quarter clockwise)} (the sheets sent have this size; a CUPS queue is asked for it, and refused when it doesn't have it; not with a `media` of another size; when the printer doesn't report the edges it can't print on, it shrinks pages scaled to fit, and other pages keep their size with a warning), orientation?: "auto"|"portrait"|"landscape"|"reversePortrait"|"reverseLandscape" (how the sheet stands; the page is never turned a quarter; auto: as the job's first page), position?: "center"|"topLeft"|"centerHorizontally"|"centerVertically" (no effect with shrinkToFit, tile and thumbnails), scale?: {width?: 100, height?: 100} (1–1000 percent; instead of scaling shrinkToFit), tile?: {mode: "off"|"auto"|"autoJustified"|"manual", overlap?: 0 pt} (pages larger than the paper over several sheets, at most 1024 each; needs scaling exact or scale, and a known paper; a warning with a two-sided duplex; manual: the one sheet that starts at tileZeroPoint), tileZeroPoint?: [x, y] (pt from the page's corner; default the rulers' zero point), thumbnails?: {perSheet: 2|4|6|9|12|16|20|25} (small pages in rows, without marks, bleed and slug; not with scale, tile or plates), paperSize?|imageable?: as file.printLayout (the printer's default paper and the edges it can't print on, instead of asking it), sequence?: "all"|"odd"|"even" (by a page's place among the document's pages, without those on hidden spreads, whatever `pages` asks for; parent pages count among themselves; cannot be combined with `spreads`), reverseOrder?: false, sendData?: "all"|"optimized"|"proxy"|"none" (placed images as `compression` leaves them; reduced to half `outputResolution`, at most 300 ppi, and 1-bit images to all of it, at most 1200; at 72 ppi; crossed frames instead of every graphic. Placed PDFs and SVGs stay vectors, except with none. An object with soft effects prints as a picture: at 300 ppi, or at the resolution for images when it shows placed images and no text, PDF or SVG), outputResolution?: 72–4800 dpi (default 600; used with sendData optimized), fonts?: "subset"|"complete" (the glyphs used, or every glyph of the fonts that allow it; the others are named in fonts.subsetFallbacks), asBitmap?: false (send each page as one RGB picture, or a grey one with colorMode gray; refused with cmyk), bitmapResolution?: 72–1200 dpi (default 300; lowered for a page over 120 megapixels or 16384 pixels a side), inks?: [{ink: name, print?: bool, frequency?: 10–400 lpi, angle?: degrees}] (separations: what this job sets for an ink instead of the document's settings; a frequency prints the plate as halftone dots at plateResolution, which must be at least twice the frequency, and without one the printer screens it; file.printInks lists the inks), allSpotsToProcess?: bool (default the Ink Manager's), plateResolution?: 150–2400 dpi (default 600; separations and simulateOverprint; lowered for a page over 256 megapixels or 8192 pixels across), separationsOutput?: "plates"|"proof" (proof: one RGB picture of each page as the printing plates print it), flip?: "none"|"horizontal"|"vertical"|"both" (gray and separations, not a proof), negative?: false (as flip), simulateOverprint?: false (gray, rgb and cmyk: each page a picture in which overprinting inks mix; not with asBitmap), pagesPerJob?: 1–999 (jobs of at most that many document pages, titled with them; a spread stays in one job, and with duplex longEdge or shortEdge so do the two sides of a sheet, so 1 prints two pages in each job, or two spreads when spreads print; when the printer's default or its driver settings make a job two-sided, an odd limit can part the two sides of a sheet; refused with several collated copies), driverOptions?: {ppdKey: value} (CUPS PPD options; refused on non-CUPS backends), pages?: "1-3,5", pageNumbering?: absolute|section (as file.exportPdf; the Print dialog sends section unless absolute page numbers are on), layouts?: [layout names] (their pages; instead of `pages`), separateJobs?: bool (a print job per layout, titled after it), separateSizes?: false (a print job per page size, titled with it; with separateJobs per layout, then per size), parentPages?: false|true|[names as the Pages panel shows them, such as "A-Parent"] (the document's parent pages, or those named, instead of its pages; not with `pages` or `layouts`), printBlankPages?: true (false leaves out pages that print nothing, with spreads those whose whole spread prints nothing; ignored with separations), layers?, nonPrinting?, guides? (as file.exportPdf; guides are ignored with separations), dryRun?: bool (export and preview submission without printing or grayscale conversion; pages made from plates and asBitmap pages are drawn), preset?: name (a built-in PDF preset, as file.exportPdf), useDocumentSettings?: bool (the print settings stored with the document, see document.outputSettings, under the keys given here; not with preset), …the PDF settings of file.exportPdf (the PDF it writes is what prints)} → {printer, copies, pages, sheets (of paper; `pages` when the printer fits the pages itself), paper: null|{name, width, height, orientation} (the first sheet), skippedBlank: [1-based pages left out by printBlankPages: false; with parentPages counted among them], sizes (how many page sizes print), command, bytes, warnings, settingWarnings: those of warnings that only say what the settings do or ask of the user (the others are about what came of the job; file.printSummary doesn't have those about objects with soft effects, rasterised regions and hidden layers of placed PDFs), graphics: {sendData, replaced}, fonts: {mode, subsetFallbacks: [names]}, bitmap: null|{dpi, pages: [{page, dpi}]}, separations: null|{dpi, pages: [{page, dpi, plates: [{ink, screened, frequency?, angle?}], skippedBlank, blank: [inks without ink on the page]}], flip, negative, output}, proof: bool, jobs: [titles], submissions: [{title, receipt}], colour: {mode, handling, writtenAs: document|srgb|cmyk|grayPictures|rgbPictures|cmykPictures|plates (what the sent file's colours are written as, except in placed PDFs and SVGs, as colorMode says), destination: the profile they are in or null, conversion: none|destination|preserveNumbers (how they got there, whatever asked for it: a colour mode, output, the PDF standard, asBitmap, simulateOverprint or a proof; none when destination is null), textAsBlack}}; skippedHidden: how many pages on hidden spreads were left out, when there are any. All pages of a print made as pictures (separations, simulateOverprint, asBitmap, gray) hold at most 1 GiB of compressed data together, over every job; a print that would pass it is refused with the page it reached, and nothing is sent
```

### `file.printBooklet`

**Print Booklet…** · menu: File

```text
{path?, type?: saddleStitch|perfectBound|twoUpConsecutive|threeUpConsecutive|fourUpConsecutive (default saddleStitch), pages?: "1-3,5" (several impositions separated by `;`, such as "1-2,27-28; 3-26" for a cover and the inside, or a list of such ranges) | [1,3] (default all), pageNumbering?: absolute|section (as file.exportPdf), signatureSize?: 4–1024 (perfectBound: pages per signature, a multiple of 4; default 16), spaceBetween? (pt, a negative one is 0; no effect on saddleStitch), bleedBetween? (pt; perfectBound: how far objects reach past the page's edge into the gap, up to half of it), creep?: -1440–1440 (pt; saddleStitch and perfectBound: negative moves the pages of inner sheets toward the spine, positive those of outer sheets away from it), binding?: left|right (default the document's), printBlankPages?: bool (default true; false leaves out pages that print nothing), printBlankSpreads?: bool (default true; false leaves out sheets blank on both sides), autoMargins?: bool (default true: as wide as the marks, the bleed and creep need), margins?: {top, bottom, left, right} | [top, bottom, left, right] (pt, with `autoMargins: false`; default 0), paper?: preset name (layout.pageSize presets) or [w, h] (pt; default the printer spread with its margins), orientation?: portrait|landscape (default the spread's), scaleToFit?: bool (default true: spreads larger than the paper are scaled down; false cuts them off), marks?, bleed?, output?, layers?, nonPrinting?, guides? (as file.exportPdf), title? (of the PDF), created?: Unix seconds (the date in the page information), sequence?: all|odd|even (printer spreads, counted from 1), reverseOrder?: bool, print?: bool (send it to a printer instead of returning or writing it; not with `path`), printer?, copies?, collate?, duplex?: "auto"|"default"|"off"|"longEdge"|"shortEdge" (auto, the default: two-sided, flipping on the short edge of a landscape sheet and the long edge of a portrait one; one-sided with sequence odd or even, unless duplex is given, here or in the preset or stored settings), scaling?: shrinkToFit|exact (as file.print, given here only: one of the preset or stored settings is left out), colorMode?: unchanged|gray, grayscale? (the older form of colorMode gray), media?, driverOptions? (as file.print), dryRun?: bool (build and preview the print job, submit nothing), preset?: name, useDocumentSettings?: bool (as file.print; settings a booklet can't use are left out with a warning)} — printer spreads as PDF, pages imposed in booklet order and centred on their sheets; the pages of one imposition must have one size → {path, bytes, sheets, parts, signatures, warnings} (no path: {base64, …}); with `print`: {printer, copies, sheets, parts, signatures, bytes, command, warnings}; skippedHidden: how many pages on hidden spreads were left out, when there are any
```

### `file.printInks`

**Print Inks**

```text
{allSpotsToProcess?: bool (default the document's)} → {inks: [{name, kind: process|spot|other, print, frequency: lpi|null (the printer screens the plate), angle, defaultAngle, plate: ink|null (null: prints as process)}], allSpotsToProcess}: the inks file.print makes separations of, in the order their plates print, with the document's settings. An ink whose `plate` is another ink or null has no plate of its own
```

### `file.printLayout`

**Print Layout**

```text
{…the parameters of file.print, previewSheet?: 1 (the sheet to lay out, 1-based; past either end the nearest one), paperSize?: [width, height] (pt; the paper, without asking the printer; default the paper `media` of the printer, else its default paper), imageable?: [left, top, right, bottom] (pt; the edges the printer can't print on, for a custom size those of the sheet as it is sent; default what the printer reports)} → {outputMode: composite|gray|rgb|cmyk|separations, flip: {horizontal, vertical} (the pages are turned over, and their rects with them), paper: {width, height, source: printer|paper|document (paper: what `paper` names; document: no paper is known, so it is the sheet's own size), label} (as the sheet stands), imageable: null|{left, top, right, bottom}, sheets: [{number, pages: [names], positions: [1-based; of parent pages, among those printed], pageBoxes: [rect of each page], trim, bleed, marks: null|rect, markShapes: null|{lines: [[x0, y0, x1, y1]], circles: [[x, y, radius]], bars: [{rect, cmyk: [0-1]}], info: null|rect (of the page information), weight (of the lines)}, slug: null|rect, content (the PDF's page box), scale and scaleHeight (along the page's width and height), position, orientation: portrait|landscape, turned: 0|90|180|270 (degrees clockwise the page is turned on the sheet), tile: null|{column, row, columns, rows} (from 1; which part of the page this sheet shows), tiles: null|[rect of what each sheet of the page shows, around this one], thumbnails: null|[rect of each small page], overflow: [rects of what falls outside the paper or the printable area]}] (only the sheet asked for), sheetCount (of paper: a tile is one, and with separations each prints once per plate), pageCount, fitPercent: null|[least, most] (of pages shrunk to fit), skippedHidden, skippedBlank, sizes, warnings: [text], custom: null|{maxWidth, maxHeight, offset, gap, transverse}}: where file.print's sheets land on the paper, each rect [x, y, width, height] in points from the paper's top left corner. Refuses the parameters file.print refuses, but finds nothing that only the export would; exports and sends nothing. Naming a printer without paperSize asks it for its papers, which may take a while
```

### `file.printProfiles`

**Printer Profiles**

```text
{} → {rgb: [names], cmyk: [names]} (the profiles file.print takes as colorManagement.profile with colorMode rgb and cmyk)
```

### `file.printSummary`

**Print Summary**

```text
{…the parameters of file.print} → {groups: [{id, label, lines: [{key, label, value, name?: true for a value that is a name, such as a printer's}]}], warnings: [text]}: the settings file.print would run with, in English and in the document's ruler unit, grouped as the Print dialog's sections (id: printer, general, setup, marksAndBleed, output, graphics, colorManagement, advanced). Reads the parameters as file.print does and refuses what it refuses, except a paper the queue doesn't offer. Asks no printer: paperSize and imageable say what the caller knows of the paper, and without imageable the number of sheets a job is tiled over is left out, with a warning; exports and sends nothing
```

### `file.printerMedia`

**Printer Paper Sizes**

```text
{printer} → {sizes: [{key, label, width, height (pt)}], default}
```

### `file.printerOptions`

**Printer Options**

```text
{printer: name} → {printer, options: [{key, label, group, default, choices: [{value, label}]}]} (CUPS PPD job options; empty on other platforms)
```

### `file.printers`

**Printers**

```text
{} → {printers: [names], default}
```

### `file.recentFiles`

**Recent Files**

```text
{} → [{path, name, exists}] File › Open Recent, most recent first
```

### `file.recovery.list`

**Recovery Data**

```text
{dir?} → [{uid, path, title, saved}] unsaved documents left by a crash (default: the session's recovery folder)
```

### `file.recovery.open`

**Recover Documents**

```text
{dir?} — reopen documents left in the recovery folder (unsaved)
```

### `file.recovery.progress`

**Recovery Progress**

```text
{} → {written, busy, errors} recovery data queued in the background has been written
```

### `file.recovery.save`

**Save Recovery Data**

```text
{dir?, background?} — write the unsaved documents that changed since their last checkpoint to the recovery folder (the app does this on a timer; `background` queues the writes and returns at once) → {saved} or {queued}; each counts the documents written or queued by this call, so it is 0 when every unsaved document's checkpoint is already current
```

### `file.revert`

**Revert** · menu: File

```text
{} — back to the last saved version (not undoable)
```

### `file.save`

**Save** · menu: File · shortcut: `Cmd+S`

```text
{path?, allowLoss?} — a `.idml` path is written as IDML (images embedded; refused when IDML can't keep some of the document, see file.idmlLosses, unless allowLoss); any other `path` without the .designcraft extension gets it → {path: the file written, bytes, warnings}; own-file writes refuse with onDiskChanged if disk contents changed, or diskVersionUnavailable when verification is unavailable. Save As to a different path keeps the edits
```

### `file.saveACopy`

**Save a Copy…** · menu: File

```text
{path, embedLinks?: copy every linked file in (fails when one is missing or changed), allowLoss?} — writes the document without changing which file it is or its unsaved state; a `.idml` path is written as IDML (refused when IDML can't keep some of the document, unless allowLoss), any other without the .designcraft extension gets it → {path: the file written, bytes, warnings}; own-file writes refuse with onDiskChanged if disk contents changed, or diskVersionUnavailable when verification is unavailable. Save As to a different path keeps the edits
```

### `file.saveAs`

**Save As…** · menu: File · shortcut: `Cmd+Shift+S`

```text
{path, allowLoss?} — a `.idml` path is written as IDML (images embedded; refused when IDML can't keep some of the document, see file.idmlLosses, unless allowLoss); any other path without the .designcraft extension gets it → {path: the file written, bytes, warnings}; own-file writes refuse with onDiskChanged if disk contents changed, or diskVersionUnavailable when verification is unavailable. Save As to a different path keeps the edits
```

### `file.saveExportPreset`

**Save Export Preset**

```text
{name, job} — kept with the user's presets; a saved preset of that name is replaced, built-in names are refused; characters a file name can't hold become `-` and square brackets around the name go (numbered when another preset has that spelling), and the old name still finds it (also `preset.*` with kind `exportJob`)
```

### `file.savePreset`

**Save Document Preset**

```text
{name, …the settings as file.new} — sizes in points, `units` sets ruler units; kept with the user's presets; `file.new {preset: name}` uses it. A saved preset of that name is replaced; built-in names are refused. Characters a file name can't hold become `-` and square brackets around the name go (numbered when another preset has that spelling); `{name}` is the name kept, and the old name still finds it (also `preset.*` with kind `document`)
```

### `file.serialize`

**Serialize**

```text
{} → {base64, bytes, warnings} the .designcraft file (on the web, linked files stay links, with a warning)
```

## find

### `find.change`

**Change All** · menu: Edit › Find/Change

```text
{find (Text tab: ^p paragraph return, ^b standard return, ^n forced line break, ^t tab, ^^ literal caret, ^9 any digit, ^$ any letter, ^? any character but a paragraph end, ^w one space or tab, `"` and `'` any double or single quote, `^"` and `^'` only the straight one, ^s nonbreaking space, ^S fixed-width nonbreaking space, `^(` ideographic space, ^5 Japanese bullet, ^K any kanji, ^F footnote reference, ^I index marker, ^a anchored object, ^# any page number, ^v any text variable, ^Y ^Z running headers, ^u custom text, ^T last page number, ^H chapter number, ^l file name, ^O ^o ^D creation, modification and output date, ^ before another character is literal; GREP: regular expressions with \r, \n, \t, the same letters after ~ (`~"` and `~'` only the straight mark), POSIX classes including [[:control:]] and [[:unicode:]], and glyph sets [[=e=]]), change (Text-tab ^ codes, or GREP \r, \n, \t, ~ codes, $0–$9 and case modifiers \u next character uppercase, \l lowercase, \U … \E and \L … \E; ^c or ~c the clipboard with its formatting, ^C or ~C without; a code only Find what takes, such as ^9, ^v or ~F, is an error; a footnote reference, anchored object, note, table anchor or variable marker goes in only kept from the match through a group, once and in order, and stays where it is with what it carries (a table anchor in a paragraph of its own: text next to it starts a new one, and a return that gives it its paragraph stays); a match that is only a table (its anchor, or an edge of its paragraph such as ^ or $) is skipped unless the Change only formats; one in change's own text or from a group outside the match is an error, and the clipboard text leaves markers out), grep?, caseSensitive?, wholeWord?, scope?: document|story|selection|allDocuments (Change All in every open document with a match, one undo step each; the active document stays active; first stops after the first document with a change; with found, the active document's selection), story?, findFormat?: {charStyle?, paraStyle?, chars?: resolved character attributes} (Find Format: only text with it all through; with an empty find, each stretch of text with it), first?: bool (change only the first match), found?: bool (Change: only the text Find Next found, while it is selected and still a match; it stays selected, and Find Next goes on after it in the same domain), attrs?: {character attributes applied to changed text}, charStyle?: a character style applied to it, paraStyle?: a paragraph style applied to its paragraphs, glyph?: {family, style, char?|unicode? ("U+20AC", "20AC" or a number)|gid?} (Find/Change › Glyph: that one character, case-sensitive, set in that font family and style; find, grep, caseSensitive, wholeWord and findFormat are then ignored), changeGlyph?: {family, style, char?|unicode?|gid?} (required with glyph: each match becomes this character set in this family and style; change, attrs, charStyle and paraStyle are then ignored; a story marker character in glyph or changeGlyph is an error), clipboard?: string (the system clipboard's text, empty when it holds none, as for edit.paste: ^c inserts the formatted copy made here while this is still its text, else this text; ^C inserts this text, else the copy's plain text)} → {count, tablesSkipped?: n (matches skipped because they are only a table), returnsKept?: n (matches left as they were because their return gives a table its own paragraph, or because a copied table would part a table from its caption; neither is in count), clipboardObjectsLeftOut?: true (anchored objects, notes, tables or text anchors in the copy were left out), tablesAsText?: n and warnings (the copy went into type on a path with n tables as their text; warnings also name the shortcuts of incoming styles that were not kept)} — attrs, charStyle and paraStyle are the Change Format: with one and an empty change, the found text stays and is only formatted; with no find, change is literal text
```

### `find.changeObjects`

**Change All (Object)**

```text
{…the criteria of find.objects, selected?: bool (Change: only the selected objects that meet the criteria), change: {fill?, stroke?, strokeWeight?, opacity?, attrs?: {path: value} (the paths of find.objects' attrs, set in key order and clamped to what the field's own commands take: opacities and tints 0–1, stroke weights 0–1000 pt (strokeWeight too), sizes and distances 0 or more; a swatch path must name a swatch of the document), effectsOn?: {effect: bool} (the effects of find.objects' effectsOn, switched after attrs; basicFeather false sets effects.feather to 0, basicFeather true needs effects.feather above 0 in the same attrs)}} → {changed} — all changes are one undo step; an error changes nothing
```

### `find.find`

**Find** · menu: Edit › Find/Change

```text
{find (Text tab: ^p paragraph return, ^b standard return, ^n forced line break, ^t tab, ^^ literal caret, ^9 any digit, ^$ any letter, ^? any character but a paragraph end, ^w one space or tab, `"` and `'` any double or single quote, `^"` and `^'` only the straight one, ^s nonbreaking space, ^S fixed-width nonbreaking space, `^(` ideographic space, ^5 Japanese bullet, ^K any kanji, ^F footnote reference, ^I index marker, ^a anchored object, ^# any page number, ^v any text variable, ^Y ^Z running headers, ^u custom text, ^T last page number, ^H chapter number, ^l file name, ^O ^o ^D creation, modification and output date, ^ before another character is literal; GREP: regular expressions with \r, \n, \t, the same letters after ~ (`~"` and `~'` only the straight mark), POSIX classes including [[:control:]] and [[:unicode:]], and glyph sets [[=e=]]), grep?: bool, caseSensitive?: bool (default: true with grep, else false), wholeWord?: bool, scope?: document|story|selection|allDocuments (every open document), story?, findFormat?: {charStyle?, paraStyle?, chars?: resolved character attributes} (Find Format: only text with it all through; with an empty find, each stretch of text with it), glyph?: {family, style, char?|unicode? ("U+20AC", "20AC" or a number)|gid?} (Find/Change › Glyph: that one character, case-sensitive, set in that font family and style; find, grep, caseSensitive, wholeWord and findFormat are then ignored), change?|first?|found?|attrs?|charStyle?|paraStyle?|changeGlyph?|clipboard?: ignored (find.change takes them; one request serves all three Find/Change commands)} → matches [{story, start, end, text, cell?: {table, row, col}, document?: index of the open document (allDocuments)}] (document scope also searches table cells and footnotes; start/end then index the cell's or footnote's text; a footnote match has cell {table: 18446744073709551615, row: footnote id, col: 0})
```

### `find.next`

**Find Next** · menu: Edit · shortcut: `Cmd+Alt+F`

```text
{find (Text tab: ^p paragraph return, ^b standard return, ^n forced line break, ^t tab, ^^ literal caret, ^9 any digit, ^$ any letter, ^? any character but a paragraph end, ^w one space or tab, `"` and `'` any double or single quote, `^"` and `^'` only the straight one, ^s nonbreaking space, ^S fixed-width nonbreaking space, `^(` ideographic space, ^5 Japanese bullet, ^K any kanji, ^F footnote reference, ^I index marker, ^a anchored object, ^# any page number, ^v any text variable, ^Y ^Z running headers, ^u custom text, ^T last page number, ^H chapter number, ^l file name, ^O ^o ^D creation, modification and output date, ^ before another character is literal; GREP: regular expressions with \r, \n, \t, the same letters after ~ (`~"` and `~'` only the straight mark), POSIX classes including [[:control:]] and [[:unicode:]], and glyph sets [[=e=]]), grep?, caseSensitive?, wholeWord?, scope?: document|story|selection|allDocuments (every open document), story?, findFormat?: {charStyle?, paraStyle?, chars?: resolved character attributes} (Find Format: only text with it all through; with an empty find, each stretch of text with it), glyph?: {family, style, char?|unicode? ("U+20AC", "20AC" or a number)|gid?} (Find/Change › Glyph: that one character, case-sensitive, set in that font family and style; find, grep, caseSensitive, wholeWord and findFormat are then ignored), change?|first?|found?|attrs?|charStyle?|paraStyle?|changeGlyph?|clipboard?: ignored (find.change takes them; one request serves all three Find/Change commands)} — Selection starts at its original beginning; later calls advance within the scope; with allDocuments, when the active document is searched through, the next open document with a match becomes active and is searched from its start, and the result gains document; null after the last
```

### `find.nextObject`

**Find Next (Object)**

```text
{…the criteria of find.objects} → {id} or null — selects the first object that meets the criteria after the selected object, in find.objects' order; with no selection, or one that isn't a single object of that order, from the beginning; null after the last (no wrap)
```

### `find.objects`

**Find Object**

```text
{fill?, stroke?: swatch, strokeWeight?, opacity? (0–1), kind?: text|graphic|shape|line|group, layer?, label?, objectStyle?: object style name, attrs?: {path: value} (dotted paths into the object's saved fields under fill, stroke, corners, opacity, blend, effects, wrap or nonprinting, such as stroke.type.kind, stroke.tint, corners.corners.0.shape, wrap.mode, effects.dropShadow.distance; short forms stroke.kind, corners.shape and corners.size; a path holds when the object already has that value; an unknown root or path, or a value its field can't take, is an error), effectsOn?: {dropShadow|innerShadow|outerGlow|innerGlow|bevel|satin|basicFeather|directionalFeather|gradientFeather: bool} (on or off; an absent or null effect is ignored; basicFeather is on while effects.feather is above 0), select?: bool (default true)} → {ids} — Find/Change › Object, through the document (spreads, then parent spreads, nested objects included)
```

## flex

### `flex.add`

**Add to Flex Layout** · menu: Object › Flex Layout

```text
{ids?} — the selected objects (top level, one spread) in a new Flex Layout container where they are; aligned objects get that direction, Auto size and Space Between, others a wrapping row of their width. One group or empty rectangle frame is converted instead (flex.convert) → {id}
```

### `flex.convert`

**Convert to Flex Layout** · menu: Object › Flex Layout

```text
{ids?} — a group (its objects) or a rectangle frame (with what is pasted into it) becomes a Flex Layout container → {id}
```

### `flex.remove`

**Remove Flex Layout** · menu: Object › Flex Layout

```text
{ids?} — the container goes; its objects stay where they are, grouped when there are several (a container with its own fill or stroke stays as a frame holding them) → {ids}
```

### `flex.reorder`

**Reorder in Flex Layout**

```text
{id (an object in a container), to?: index | by?: ±n} — its place in the container's order → {index}
```

### `flex.set`

**Flex Layout Options**

```text
{ids?, direction?: row|rowReverse|column|columnReverse, wrap?: bool, justify?: flexStart|center|flexEnd|spaceBetween|spaceAround|spaceEvenly, align?: start|center|end (across), cell?: 0..8 (the alignment grid, row by row from the top left: sets justification and alignment by direction), width?: auto|fixed|number, height?: auto|fixed|number, padding?: number|[top, left, bottom, right], gapH?, gapV?} → {changed}
```

## font

### `font.list`

**Fonts in Document**

```text
{} → [{family, style, characters, inStylesOnly (true when only paragraph, character or composite styles no text uses name it; characters 0), missing, styleMissing, source: bundled|installed|document|added (null when missing), matchStatus: exact|styleSubstitute|missing, resolvedFamily, resolvedStyle, replacementFamily, replacementStyle, fsType, restrictedLicence, bitmapOnly, noSubsetting, editable, previewPrint (the OS/2 fsType embedding bits of the face that sets the text and what they mean; null when missing or the face has no OS/2 table)}] (missing first)
```

### `font.loadDocumentFonts`

**Load Document Fonts**

```text
{files: [{path, base64}], index?} — the font files (.ttf, .otf, .ttc, .otc) of a folder handed over become the own fonts of document `index` (default: the active one; it stays active), in place of any it had: those in a `Document Fonts` folder among the files, else all of them. For a document opened by itself in a browser, which can't look beside it. Not an edit. When no font among them loads, an error naming why each was skipped, and the document keeps the fonts it had → {documentFonts: faces loaded, warnings: files skipped}
```

### `font.reload`

**Reload Fonts** · menu: Type

```text
{} — scans the font folders again and reads again the installed font files changed or removed since they were read, then recomposes the open documents → {cataloged, changed: [path]}
```

### `font.replace`

**Find/Replace Font…** · menu: Type

```text
{family, style?, toFamily, toStyle?, redefineStyles?: true} — replaces the font in text and (by default) in paragraph and character styles
```

## footnote

### `footnote.delete`

**Delete Footnote**

```text
{story, id} — deletes the reference (and so the footnote)
```

### `footnote.goToReference`

**Go to Footnote Reference** · menu: Type

```text
{} — from footnote text, puts the caret after the footnote's reference
```

### `footnote.insert`

**Insert Footnote** · menu: Type

```text
{text?} — a footnote reference at the insertion point; the caret moves into the new footnote's text
```

### `footnote.list`

**Footnotes**

```text
{story?} → [{story, id, index, anchor, text, page, bounds}] in story order. page is the 0-based absolute page the footnote is laid out on and bounds its area [x0, y0, x1, y1] in spread coordinates, as the PDF export draws it; both are null while the footnote isn't laid out (its reference is overset, or its frame is anchored in text), and page is null on a parent page or the pasteboard
```

### `footnote.options`

**Document Footnote Options…** · menu: Type

```text
{style?: arabic|upperRoman|lowerRoman|upperLetters|lowerLetters|symbols|kanji, startAt?, restart?: never|page|spread|section, prefix?, suffix?, affixIn?: none|reference|text|both, refPosition?: superscript|subscript|normal|otSuperscript, refCharStyle?, paraStyle?, separator?, spaceBefore?, spaceBetween?, firstBaseline?: ascent|capHeight|leading|xHeight|emboxHeight|fixed, firstBaselineMin?, spanColumns?, rule?: {on, weight, color, tint, width, offset, leftIndent}, customMarks?: {marks: [{text, charStyle?}] (at most 64, each at most 32 characters; the character style goes on top of the reference's), after?: double|repeat|counter|numbers (what follows the last mark)} | null (the marks the user defines, used instead of `style`; null: back to `style`)} → the options (no params: just read them)
```

### `footnote.setText`

**Set Footnote Text**

```text
{story, id, text} — replaces the footnote's text
```

## form

### `form.clear`

**Convert to Object**

```text
{ids?} — no longer a form field, and its button actions go too
```

### `form.list`

**Form Fields**

```text
{} → [{id, kind, name, value, options}]
```

### `form.set`

**Convert to Form Field** · menu: Object › Interactive

```text
{ids?, kind: textField|checkBox|comboBox|listBox|signature, name?, value?, options?: [string], multiline?, required?, fontSize?} — interactive PDF form fields
```

## frame

### `frame.create`

**Create Frame**

```text
{spread?: index | {kind: doc|parent, index} (a parent spread: index into `parents` of document.inspect), rect: [x0,y0,x1,y1] (spread coords), shape?: rectangle|ellipse|polygon, content?: graphic|text|unassigned, sides?: 6, starInset?: 0–100 (%), text?: string, caret?: bool, vertical?: bool (text: a new vertical story)}. A graphic frame takes the default graphic frame style; a text frame takes the default text frame style, with its Text Frame General Options and paragraph style
```

### `frame.grid`

**Gridify**

```text
{rect, cols, rows, gutter? (pt, 12), shape?, content?, spread?} — a grid of frames filling `rect` (frame tools: arrow keys while dragging)
```

## gap

### `gap.move`

**Move Gap**

```text
{at: [x, y] (spread), delta?: pt | dx? | dy?: a drag (the part along the gap's axis counts), spread?} — Gap tool: the gap at `at` between objects (or an object and the page edge) moves by `delta`; the objects on both sides resize → {axis, changed}
```

## guide

### `guide.add`

**New Guide**

```text
{orientation: horizontal|vertical, position (spread coordinate, at most 1000000 pt either way), spread?, page? (index in the spread; default: the page under `at` or the position), at? (the other coordinate), spreadGuide?: bool, liquid?: bool (a liquid guide, as the Page tool draws from the rulers)} or {orientation: both, point: [x, y], spread?, page?, spreadGuide?: bool, liquid?: bool} → {page, index}; `both` adds a horizontal guide through y and a vertical guide through x as one undo step → {guides: [{page, index}, {page, index}]}. The new guides become the selection; objects are deselected
```

### `guide.delete`

**Delete Guide**

```text
{spread?, page, index}, or {} for the selected guides; an address without page or index is an error
```

### `guide.deleteAll`

**Delete All Guides on Spread** · menu: View › Grids & Guides

```text
{spread?} — a locked guide, and the guides of a layer that is locked, hidden or locks its guides, stay → {deleted}
```

### `guide.deselect`

**Deselect Guides**

```text
{}
```

### `guide.liquid`

**Convert to Liquid Guide**

```text
{spread?, page, index, on?: bool (default true)}
```

### `guide.list`

**Guides**

```text
{spread?} → [{page, index, orientation, position, spread, selected}]
```

### `guide.move`

**Move Guide**

```text
{spread?, page, index, position (at most 1000000 pt either way)}
```

### `guide.moveBy`

**Move Guides**

```text
{dx?, dy?, guides?: [{spread?, page, index}] (default: the selected guides)} — vertical guides move by dx, horizontal ones by dy, as one undo step
```

### `guide.select`

**Select Guide**

```text
{spread?, page, index, guides?: [{spread?, page, index}] (several, in place of page and index), add?: bool (keep the guides already selected), toggle?: bool (deselect a selected guide instead: Shift-click)} — selects ruler guides and deselects objects → {selected: n}
```

### `guide.selectAll`

**Select All Guides** · menu: Edit · shortcut: `Cmd+Alt+G`

```text
{spread?} — every guide on the spread that is not locked or on a layer that is locked, hidden or locks its guides → {selected: n}
```

## hyperlink

### `hyperlink.create`

**New Hyperlink…** · menu: Type › Hyperlinks & Cross-References

```text
{url? | email? | page? (1-based) | anchor? (a text anchor's id or name; the link follows it as the text reflows), name?, ids?} — from the selected text, or the selected frames
```

### `hyperlink.delete`

**Delete Hyperlink**

```text
{id}
```

### `hyperlink.edit`

**Hyperlink Options…**

```text
{id, name?, url? | email? | page? (1-based) | anchor?}
```

### `hyperlink.goToSource`

**Go To Source**

```text
{id} — selects the hyperlink's text or frame
```

### `hyperlink.list`

**Hyperlinks**

```text
{}
```

## hyphenation

### `hyphenation.addException`

**Add Hyphenation Exception** · menu: Edit › Spelling › User Dictionary

```text
{word: "ex~am~ple" (breaks only at ~; ~~ a second choice, ~~~ a poor one; \~ a literal tilde) or a word with no ~ (never hyphenated: stored as ~word)}
```

### `hyphenation.list`

**Hyphenation Exceptions**

```text
{} → [word] as stored
```

### `hyphenation.removeException`

**Remove Hyphenation Exception**

```text
{word} (with or without ~)
```

## index

### `index.addReference`

**New Page Reference…** · menu: Layout › Index

```text
{topic?: "Level 1 > Level 2" (default: the selected text), topics?: [level 1..4] (takes precedence over topic when supplied as an array), sort?: "key 1 > key 2" or [keys] (sort each level as this instead of its text), range?: currentPage|toEndOfStory|suppressPageRange|nextParagraphs|see|seeAlso, paragraphs?: n, target?: topic for see/seeAlso} — a marker at the insertion point
```

### `index.generate`

**Generate Index…** · menu: Layout › Index

```text
{title?: "Index", sectionHeadings?: true, runIn?: false, page?: 1-based page for a new frame, rect?: [x0,y0,x1,y1]} — replaces the existing index → {story, entries}
```

### `index.list`

**Index Page References**

```text
{} → [{story, pos, topics, sort, range, page}]
```

### `index.update`

**Update Index** · menu: Layout › Index

```text
{} — regenerate the existing index
```

## ink

### `ink.list`

**Ink Manager**

```text
{} → {allToProcess, inks: [{name, kind: process|spot|other, spot: bool, print: bool, neutralDensity: number|null, defaultNeutralDensity: number|null, plate: ink|null (null: prints as process), process: bool (prints as process), alias?, aliasEnd? (the spot swatch its alias chain ends at, converted or not, when not itself), toProcess: bool, duplicates: [{name, reason: sameName|sameColor}], moreDuplicates: number}]} — every ink: the process inks, the spot swatches in Swatches panel order, then other inks with settings (a placed graphic's spot inks); `duplicates`: spot inks printing the same ink on plates of their own, at most 8, with `moreDuplicates` counting the rest
```

### `ink.options`

**Ink Manager**

```text
{allToProcess?: bool, ink?: name, print?: bool, neutralDensity?: number|null, toProcess?: bool, alias?: spot swatch|null, inks?: [{ink, print?, neutralDensity?, toProcess?, alias?}]} — output settings per ink, as one undo step: `print` (the Ink Manager's print setting: whether file.print with colorMode separations makes the ink's plate, unless the job says otherwise; composite PDF and Separations Preview still show it) and `neutralDensity` (0.001–10, three decimals; null: the default) for a process ink (any case), a spot swatch or another colorant name of 1–127 bytes; `toProcess` and `alias` (Ink Alias) for a spot swatch. `ink` or `inks`, not both; nothing changes when any entry is refused
```

### `ink.separations`

**Separations Preview**

```text
{page?: 1-based page position (default 1; its spread is separated), dpi?: 9–300 (default 72; lowered to fit 4 megapixels and 8192 pixels a side per plate, as for an A5 page or larger at 300; `dpi` then gives the value used, and a warning says so when it is more than 0.1 dpi lower), inkLimit?: percent (0 or more; inks entered at percentages that add up to it are not over it, though a plate, which holds 255 steps per ink, can read a little more), richBlack?: percent (50–100; marks areas with Black from this percentage and any Cyan, Magenta or Yellow under it; not with inkLimit), standard?: none|x4|a2b, compressImages?: bool, flatten?: high|medium|low|ppi (as file.exportPdf), show?: [ink names] (only these count as shown; statistics, the ink limit and rich black still cover every ink)} — the spread exported as Export PDF prints it and separated → {spread, dpi, width, height, conversion, inks: [{name, spot, print (the Ink Manager's print setting, which file.print with colorMode separations follows; this preview still shows and measures the plate), max, mean, area} (percent)], shown?: [names of the plates `show` shows], unseparated: [spot names past 32], maxTotal, maxTotalAt?: [x, y] (pt, spread), overLimit?: {limit, pixels, severe (pixels 50 points or more over), worst (the highest total percent over the limit; null when none is), regions: [{x, y, width, height}] (pt, spread; the largest 256)}, richBlack?: {start, pixels, regions (as overLimit)}, warnings}
```

## layer

### `layer.activate`

**Set Active Layer**

```text
{id}
```

### `layer.delete`

**Delete Layer**

```text
{id?: layer id, ids?: [layer ids]} — exactly one of them → {deleted}; their objects go too, and a document keeps at least one layer
```

### `layer.deleteUnused`

**Delete Unused Layers**

```text
{} — layers without objects (one layer always stays)
```

### `layer.duplicate`

**Duplicate Layer**

```text
{id?: layer id, ids?: [layer ids]} — exactly one of them → {id} or {ids}. Adds a copy of each layer's settings and objects (document and parent spreads) above it, named "<name> copy"; the last copy becomes the active layer
```

### `layer.merge`

**Merge Layers**

```text
{ids: [layer ids], into?: layer id (default: the first)} — their objects move to `into`, the other layers are deleted
```

### `layer.move`

**Move Layer**

```text
{id?: layer id, ids?: [layer ids], to: index among the other layers (0 = top/frontmost)} — exactly one of id and ids; several layers keep their order
```

### `layer.new`

**New Layer…**

```text
{name?}
```

### `layer.others`

**Hide/Lock Others**

```text
{id, hide?: bool, lock?: bool, show?: true (Show All Layers), unlock?: true (Unlock All Layers)} — Hide Others / Lock Others act on every layer but `id`
```

### `layer.selectItems`

**Select All on Layer**

```text
{id} — in a window, not the objects on hidden spreads it doesn't show
```

### `layer.set`

**Layer Options…**

```text
{id, name?, color?: [r,g,b] | layer colour name ("Light Blue", "Red", …), visible?, locked?, printable?, showGuides?, lockGuides?, suppressWrapWhenHidden?} — names are unique and not empty
```

## layout

### `layout.adjust`

**Adjust Layout…** · menu: File · shortcut: `Alt+Shift+P`

```text
{width?: pt, height?: pt, autoAdjustMargins?: bool, margins?: n | {top, bottom, inside, outside}, bleed?: n | [top, bottom, inside, outside] (each edge 0–720 pt), adjustFontSize?: bool, fontSizeLimits?: bool (default: on when minFontSize or maxFontSize is sent), minFontSize?: pt (default 6 when limits are on), maxFontSize?: pt (default 324 when limits are on), adjustLockedContent?: bool (locked objects and guides follow too; default false)} — the flags take true or false; objects and ruler guides follow the change: within 3 pt of a page edge, the bleed, a margin, a column or a ruler guide they stay with it, elsewhere they keep their proportional place → the document setup, and adjusted: {pages, moved, resized (objects), scaledText (stories), guidesMoved, keptLocked, keptHidden (objects left alone), pasteboardCleared (moved off a page that reached them)}
```

### `layout.alternate.delete`

**Delete Alternate Layout** · menu: Layout

```text
{layout: name|index} — delete the layout's pages and their objects; the last layout cannot be deleted
```

### `layout.alternate.duplicate`

**Duplicate Alternate Layout** · menu: Layout

```text
{layout: name|index, name?: (default "<layout> copy")} → {layout, firstPage, pages} — the layout's pages and objects copied at the same size
```

### `layout.alternate.options`

**Alternate Layout Options…** · menu: Layout

```text
{layout: name|index, name?, width?, height?} → {layout} — rename the layout, or resize its pages (objects follow the liquid rules)
```

### `layout.chapterNumbering`

**Document Chapter Numbering**

```text
{style?: arabic|upperRoman|lowerRoman|upperLetters|lowerLetters|arabicLeadingZero|arabicThreeDigits|arabicFourDigits, start?: n (Start Chapter Numbering at), source?: automatic|userDefined|sameAsPrevious} → {chapterNumber, label, style, source, book: the open book holding the document, or null}; no parameters reports the setting
```

### `layout.createAlternate`

**Create Alternate Layout…** · menu: Layout

```text
{name, width, height, from?: source layout name|index (default: the first), fromName?: names the source layout, rule?: page rule for the copies (default: keep each page's)} → {layout, firstPage, pages} — the source layout's pages copied after the last page at the new size (a layout of their own, its own column in the Pages panel), objects following the liquid rules
```

### `layout.createGuides`

**Create Guides…** · menu: Layout

```text
{rows?: 0..1000, columns?: 0..1000, rowGutter?: 12, columnGutter?: 12, fitTo?: margins|page, removeExisting?: false, spread?, page? (index in the spread; default all pages)} — at most 10000 guides per command
```

### `layout.detachAll`

**Detach All Objects from Parent** · menu: Layout › Pages

```text
{page (0-based)} — the page's overridden copies become ordinary items
```

### `layout.documentSetup`

**Document Setup…** · menu: File · shortcut: `Cmd+Alt+P`

```text
{width?, height?, pages?: count, startPage?: n, facingPages?, binding?: leftToRight|rightToLeft, intent?: print|web|mobile, margins?: n | {top, bottom, inside, outside} (every page and parent page), bleed?, slug?: n | [top, bottom, inside, outside], adjustLayout?: bool (objects and ruler guides follow the new page size, margins and bleed; default false: they keep their distance from their page's edge), adjustFontSize?, fontSizeLimits?, minFontSize?, maxFontSize?, adjustLockedContent? (as for layout.adjust)} → the document setup (margins: the first page's), and adjusted? (as for layout.adjust)
```

### `layout.documentShuffle`

**Allow Document Pages to Shuffle**

```text
{allow: bool} → {spreads, regrouped: how many spreads hold other pages than before} — off: every spread keeps its pages, and so do the spreads added later; on: all pages regroup
```

### `layout.marginsAndColumns`

**Margins and Columns…** · menu: Layout

```text
{pages?: [index] (default all), margins?: number|{top,bottom,inside,outside}, columns?, gutter?, adjustLayout?: bool (objects and ruler guides follow the margins and columns; default false), adjustFontSize?: bool (text follows the margin box), fontSizeLimits?: bool, minFontSize?: pt, maxFontSize?: pt, adjustLockedContent?: bool (as for layout.adjust), parent? (a parent's prefix, label or index)} → {adjusted? (as for layout.adjust)} — document pages take these as their own margins; with `parent` the parent's pages change instead (`pages` then indexes them), and so do the document pages without their own
```

### `layout.moveColumnGuide`

**Move Column Guide**

```text
{spread?, parent? (a parent's prefix, label or index: its spread instead of `spread`), page (index in the spread), gutter (0 = between the first two columns), position (the gutter's new left edge, spread x)} → {positions (each column's left and right edge from the margin box's left edge), left (where the gutter's left edge went, spread x)} — both guides of the gutter move, keeping its width, and stop at the neighbouring guides and the margins; a document page takes the result as its own columns, a parent page passes it to the pages that follow it; refused while column guides are locked
```

### `layout.numberingOptions`

**Apply Numbering & Section Options**

```text
{page, …the settings as layout.section, chapter?: {…the settings as layout.chapterNumbering}} — the section and the document's chapter numbering in one undo step; if either is refused nothing changes
```

### `layout.overrideParentItems`

**Override All Parent Page Items** · menu: Layout › Pages · shortcut: `Cmd+Alt+Shift+L`

```text
{page (0-based), ids?: parent items (default: all that show on the page)} → {ids} the page's editable copies
```

### `layout.pageOptions`

**Page Options**

```text
{pages: [1-based], showParentOverlay?: bool} — Page tool options (Show Parent Page Overlay: the parent page's size drawn over the page)
```

### `layout.pageSize`

**Page Size**

```text
{pages: [1-based page numbers], width?, height?, preset?: "A4"|"Letter"|…, anchor?: 0–8 (reference point that stays put, row-major from the top-left; default 0), adjustLayout?: bool (objects and ruler guides follow the page's lines, whatever the anchor and the page's liquid rule; default false)} → {pages: how many, adjusted? (as for layout.adjust)} — pages of their own size (Page tool); without an adjustment objects keep their place relative to the anchor, or follow the page's liquid rule
```

### `layout.pages.applyParent`

**Apply Parent to Pages…** · menu: Layout › Pages

```text
{pages: [0-based page indices] | 1-based range string ("1-5, 8", "8-", "all"), parent: id|"A-Parent"|"A"|null (null or "[None]" clears), adjustLayout?: bool (objects follow margins and columns that change with the parent; default false)} → {applied: how many pages took the parent, adjusted? (as for layout.adjust)}
```

### `layout.pages.colorLabel`

**Color Label** · menu: Layout › Pages

```text
{pages?: [0-based page indices] | parent?: id|"A-Parent"|"A" (one of the two), color: "none" | "parent" (pages only: the label of the page's parent) | Light Blue|Red|Green|Blue|Yellow|Magenta|Cyan|Gray|Black|Orange|Dark Green|Teal|Tan|Brown|Violet|Gold} → {labelled} — the colour label the Pages panel shows under a page; a parent's label shows on every page based on it that has none of its own
```

### `layout.pages.copyFromDocument`

**Copy Pages from Document**

```text
{document: index of the open document they come from (not this one), pages: [0-based page indices of that document] | 1-based range string, before?: 0-based page index (0: at the start), after?: 0-based page index (neither: at the end)} → {page: the first copy (0-based), pages: how many, droppedActions?: as `layout.pages.moveToDocument`, warnings?: [the shortcuts of incoming styles that were not kept]} — as `layout.pages.moveToDocument` brings them
```

### `layout.pages.delete`

**Delete Pages** · menu: Layout › Pages

```text
{pages: [0-based page indices]} → {deleted: how many pages were removed}
```

### `layout.pages.duplicateSpread`

**Duplicate Spread** · menu: Layout › Pages

```text
{spread, atEnd?: bool (Duplicate Spread at End of Document; the Pages panel's New Page button takes a dropped page there), to?: page index the copied pages move to in the same undo step (the Pages panel's Alt-drag)} or {spreads: [0-based spread indices], atEnd?: bool (Duplicate Spreads at End of Document)} → {page: the copy's first page (0-based)} — the spread's pages (size, margins, columns, guides, liquid rule, color label, trap preset) and items; the copy of a hidden spread is hidden
```

### `layout.pages.insert`

**Insert Pages…** · menu: Layout › Pages · shortcut: `Cmd+Shift+P`

```text
{count?: 1 (1 to 9999), after?: 0-based page index (default: the last page; past it: at the end), before?: 0-based page index (instead of `after`), parent?: id|"A-Parent"|"A"|null (default: the parent of the page they follow, or of the first page), join?: bool (default true: next to a page named by `after` or `before` in a spread that doesn't shuffle, they go into that spread, up to 10 pages; false: after or before the whole spread, so `before` 0 is the start of the document)}
```

### `layout.pages.move`

**Move Pages…** · menu: Layout › Pages

```text
{from, to} or {pages: [0-based page indices], before?: 0..=pageCount, after?: 0-based page index, to?: final start index} — a spread moved with all its pages stays together; a page that leaves a spread that doesn't shuffle becomes a spread of its own. A place inside such a spread is refused (`layout.pages.toSpread` adds pages there)
```

### `layout.pages.moveToDocument`

**Move Pages to Document…** · menu: Layout › Pages

```text
{pages: [0-based page indices] | 1-based range string ("1-3, 5", "all"), document: index of the open document they go to (not this one), before?: 0-based page index of that document (0: at the start), after?: 0-based page index of that document (neither: at the end), deleteAfterMoving?: bool (default true; false copies them)} → {document, page: the first of them there (0-based), pages: how many, droppedActions?: button actions the copies lost because what they act on stayed in this document, warnings?: [the shortcuts of incoming styles that were not kept]} — with their objects, and the styles, swatches, graphics, layers, parents and trap presets those use that the other document lacks (one of the same name there is used as it is; a page without a trap preset assigned follows the `[Default]` there; an incoming style loses a shortcut that is not a valid chord, or that a style there or an earlier incoming style holds); an undo step in each document
```

### `layout.pages.splitPage`

**Split Page from Spread**

```text
{page: 1-based} → {page: its new number (1-based), spreads} — a page of a spread that doesn't shuffle becomes a spread of its own right after it, with its side, objects and ruler guides; facing pages only. A page of a hidden spread is visible afterwards
```

### `layout.pages.splitSpread`

**Split Spread into Single Pages** · menu: Layout › Pages

```text
{spread?: 0-based, page?: 1-based page (its spread, instead of `spread`)} → {spreads} — every page of the spread becomes a spread of its own, keeping its side, margins, objects and ruler guides; facing pages stay on, and the new spreads stop shuffling; those of a hidden spread stay hidden. PDF export of pages then has the bleed on all four sides
```

### `layout.pages.toSpread`

**Add Page to Spread** · menu: Layout › Pages

```text
{page?: 1-based, pages?: [1-based] (instead of `page`), spread: 0-based, at?: 0-based place in the spread (default: the end)} → {spreads} — the pages join that spread in document order (up to 10 pages). `pages` needs a spread that doesn't shuffle; with `page` the spread stops shuffling
```

### `layout.parentPageSize`

**Parent Page Size**

```text
{parent: spread id, page: 0-based parent page index, width?, height?, anchor?: 0–8, adjustLayout?: bool (as for layout.pageSize)} → {parent, page, adjusted? (as for layout.adjust)} — resize only this parent page, keeping document page sizes independent
```

### `layout.parents.delete`

**Delete Parent**

```text
{id: parent spread id} — unapply the parent and keep local overrides as ordinary items
```

### `layout.parents.duplicate`

**Duplicate Parent Spread** · menu: Layout › Pages

```text
{parent: id|"A-Parent"|"A"} — a copy with the next free prefix, its pages and items → {id, prefix}
```

### `layout.parents.edit`

**Edit Parents**

```text
{on?: bool, parent?: id|"A-Parent"|"A"} — show parent spreads on the canvas; `parent` shows that parent (and implies on). Turning on without `parent` shows the first parent
```

### `layout.parents.new`

**New Parent…** · menu: Layout › Pages

```text
{prefix?: 1–4 characters without `-` (default: the next free letter), name?: "Parent", basedOn?: id|"A-Parent"|"A"|null, pages?: 1–10, preset?: page size name, width?: points, height?: points, orientation?: portrait|landscape (applied after width/height: it puts the shorter side as width for portrait, as height for landscape, so it can swap them)} → {id, prefix}
```

### `layout.parents.options`

**Parent Options…**

```text
{parent: id|"B-Parent"|"B", prefix?: 1–4 characters without `-`, name?, basedOn?: id|"A-Parent"|"A"|null (= [None]), pages?: 1–10, preset?: page size name, width?: points, height?: points, orientation?: portrait|landscape (applied after width/height: it puts the shorter side as width for portrait, as height for landscape, so it can swap them), adjustLayout?: bool (a new size adjusts as in layout.pageSize)} — edit a parent spread's name, base, page count, size and orientation → {parent, prefix, name, basedOn, adjusted? (as for layout.adjust)}
```

### `layout.removeOverrides`

**Remove All Local Overrides** · menu: Layout › Pages

```text
{page (0-based)} — deletes the page's overridden copies; the parent items show again
```

### `layout.rotateSpreadView`

**Rotate Spread**

```text
{spread?: index (0), angle: 90 (clockwise) | -90 | 180 | 0 (clear)} — turn one spread on screen (output is unaffected)
```

### `layout.section`

**Numbering & Section Options…** · menu: Layout

```text
{page (1-based; starts a section there), startNumber?: n (1–99999)|null (continue), style?: arabic|upperRoman|lowerRoman|upperLetters|lowerLetters|arabicLeadingZero|arabicThreeDigits|arabicFourDigits|kanji, prefix? (up to 8 characters; no + or comma), includePrefix?, marker?, remove?: bool}
```

### `layout.selectPage`

**Select Page**

```text
{page: 1-based | null, ids?: [item ids] (objects selected with it: the Page tool on an object-based page)} — the page the Page tool selects (its handles, the Control panel)
```

### `layout.selectParentPage`

**Select Parent Page**

```text
{parent: spread id|null, page?: 0-based parent page index} — select a parent page with the Page tool; null clears the selection
```

### `layout.spreadShuffle`

**Allow Selected Spread to Shuffle** · menu: Layout › Pages

```text
{spreads?: [0-based], pages?: [1-based] (their spreads, instead of `spreads`), spread?: 0-based (one spread; default 0), allow?: bool (default true)} → {allow, spreads} — off keeps each spread's pages together when pages are added, moved or removed; on regroups them with the pages around them
```

### `layout.spreadVisibility`

**Hide or Unhide Spread**

```text
{spreads?: [0-based], pages?: [1-based] (their spreads, instead of `spreads`), hidden: bool} → {changed: how many spreads changed, visible: how many are shown, hidden: [0-based indices of the hidden spreads]} — a hidden spread stays in the document with its page numbers, but is left out of exports, print and Presentation; one spread always stays visible. Facing pages that shuffle can regroup, as hidden pages share spreads only with hidden ones
```

## library

### `library.add`

**Add Item**

```text
{name?, description?} — the selection → {index}
```

### `library.close`

**Close Library**

```text
{}
```

### `library.json`

**Library Contents**

```text
{} → the library as JSON text (to save where there's no file system)
```

### `library.list`

**Library Items**

```text
{} → [{index, name, description}]
```

### `library.new`

**New Library** · menu: File › New

```text
{path?} — an empty Object Library (saved to `path` when given)
```

### `library.open`

**Open Library**

```text
{path | json} → {items}
```

### `library.place`

**Place Item**

```text
{index, spread?, x?, y?} — at its original position unless x/y (top-left) are given → as `snippet.place`
```

### `library.remove`

**Delete Item**

```text
{index}
```

## line

### `line.create`

**Create Line**

```text
{spread?, a: [x,y], b: [x,y]}
```

## links

### `links.copyTo`

**Copy Link(s) To…**

```text
{dir, assets?: [asset ids] (default: all)} — write the placed files to `dir` and relink to the copies → {copied, files: [path]}
```

### `links.embed`

**Embed Link** · menu: Window › Links

```text
{asset | story} — copy a linked graphic's file into the document (its link is kept for Unembed); fails when the file is missing or has changed (update or relink it first); an auto-embedded graphic becomes plainly embedded. A text file: unlink the story
```

### `links.findMissing`

**Find Missing Links** · menu: Window › Links

```text
{dirs?: [folder] (default: the document's folder, then the folders of its OK links, at most 8; none for an unsaved document), found?: [{asset, path}] (a background search's hits: skips the search; each graphic must still be missing and each file readable), preserveDimensions?: bool (as in links.relink)} → {relinked: [{asset, name, path}], notFound: [names], failed: [{name, error}], truncated} — looks for each missing graphic (auto-embedded ones excluded, as in links.summary) by its file name in the folder trees (20 000 files each); a file counts when it is a regular file this session may read with the recorded size and bytes (a link that recorded neither is found by name); every hit is relinked in one undo step with the size and layer-options rules of links.relink; nothing found leaves the document untouched. A folder outside the automation read roots is refused. Not on the web
```

### `links.goTo`

**Go To Link** · menu: Window › Links

```text
{asset|item|story (exactly one, an id)} — selects all frames showing an asset, one placed graphic, or the linked text
```

### `links.list`

**Links**

```text
{} → [{asset, name, path, storage: linked|embedded (where a save keeps the bytes), status: ok|modified|missing|embedded|checking (a linked file still being hashed), refused?: why a missing link isn't followed (a path on another computer, a device), pixels, pdfCrop (placed PDFs: the box shown), pdfPage (placed PDFs: the page shown, 1-based), autoEmbedded?: true (a bitmap of at most 48 KiB placed from disk, kept in the document while following its file; storage embedded, status the file's), uses: [{id, page, pageIndex (0-based, for ordering by page), ppi, layers?: [{name, visible}] when the placement overrides the file's layer visibility (Object Layer Options)}]}], then linked text files: [{story, name, path, status (also tooLarge: unchanged size, too big to check), edited (the story was changed in the layout), uses: [{id, page, pageIndex}]}]
```

### `links.progress`

**Link Checks**

```text
{} — apply what the background checks of opened documents' linked files found (the UI calls this while `checking`) → {checking: the active document's files are still being checked, remaining: how many of them, notice?: a message for the status line, given once}
```

### `links.relink`

**Relink…** · menu: Window › Links

```text
{path: string, asset|item|story (exactly one, an id), preserveDimensions?: bool (default: the Relink Preserves Image Dimensions preference), findOthers?: bool (default false)} → {name, warnings, asset?, item?, others?: {relinked, notFound: [names]}} — asset relinks every placement of a graphic; item relinks only that placed graphic; asset/item graphic relink keeps the selected PDF page and errors if it is missing. Each relinked placement takes the new file's size: a frame with auto-fit fits it again; else with preserveDimensions it fits the old graphic's box, centred and undistorted; else it keeps its scale, rotation and top-left corner and the frame crops it. A relink to a flat raster (JPEG, PNG, GIF, WebP, BMP, by the file's bytes; a TIFF may have layers) clears the relinked placements' layer options, and an asset relink fails, changing nothing, when a placement of the graphic nests too deeply in the document to be reached. story imports another text file into the linked story. findOthers, when the relinked graphic was missing: every other missing graphic is relinked in the same undo step, with the same size and layer-options rules, to the first file found where the relink's folder change moves its link, else to a file of its name in the new file's folder; a file counts when it is a regular file this session may read and holds the bytes the graphic recorded (a same-named file with other contents stays missing); `others` counts those relinked and names those still missing
```

### `links.relinkFiles`

**Relink to Files**

```text
{files: [{name, base64, path?: the file's path within a chosen folder}], asset?: id, preserveDimensions?: bool (as in links.relink)} — relink from files handed over by name (the web build's file and folder pickers, which give no path on disk): with `asset`, that graphic from the first file; otherwise each missing graphic from the file whose path ends most like its link (the same name at least, any case), all in one undo step; placements take the new file's size and graphics relinked to a flat raster lose their placements' layer options (as in links.relink), and the relink fails, changing nothing, when a placement can't be reached — a graphic those can't tell apart (two equally likely files, or one file named only like graphics linking to different files) stays missing. A file named like the link keeps the link's path → {relinked, notFound: [names no file matched], ambiguous: [names left missing], failed: [{name, error}: matching files that couldn't be read, their graphics left missing], unused: [files that matched nothing]}
```

### `links.relinkFolder`

**Relink to Folder…** · menu: Window › Links

```text
{dir?: folder to look in (default: each link's own folder), extension?: e.g. "tif" (Relink File Extension), assets?: [ids], missingOnly?: bool (default true with `dir` and no `extension`), preserveDimensions?: bool (as in links.relink)} → {relinked, notFound: [names]: the graphics in `assets`, or missing (with `extension`, every graphic looked at that has no renamed file; otherwise, with `missingOnly` false, only those known missing without a look at their stored path: never read, or found missing when the document was opened), that have no such file, failed: [{name, error}: found files that couldn't be loaded, their graphics left as they were]}; like links.relink, placements take the new file's size, layer options of graphics relinked to a flat raster are cleared, and the whole relink fails when a placement can't be reached
```

### `links.summary`

**Link Summary**

```text
{} → {missing: [{asset, name}], modified: [{asset, name} | {story, name}], checking: n} — by the statuses of links.list; an auto-embedded graphic whose file is missing isn't listed
```

### `links.unembed`

**Unembed Link…** · menu: Window › Links

```text
{asset, dir?} — link an embedded graphic to a file instead of keeping it in the document: its original file when that still holds the same bytes, else a file written into `dir` (an existing one with the same bytes is reused), whatever its size → {path}. Not on the web
```

### `links.unlink`

**Unlink** · menu: Window › Links

```text
{asset|item|story (exactly one, an id)} → {name, asset?, warning?} — the graphic stops following its file: the bytes the document has (a modified file's newer bytes are not read) become embedded with no link record; a missing file's preview (at most 1024 px) is kept instead, with a warning, and with no preview it fails; item unlinks only that placement (a shared graphic's other placements stay linked); story stops following its text file (as links.embed {story})
```

### `links.update`

**Update Link** · menu: Window › Links

```text
{asset? | story?} — reload modified links from their files (all when neither); a linked text file is imported again into its story with the import options it was placed with, replacing edits made in the layout; an auto-embedded graphic is read again: still at most 48 KiB it stays auto-embedded, larger it links → {updated, warnings}
```

## liquid

### `liquid.object`

**Object Liquid Settings**

```text
{ids?, resizeWidth?, resizeHeight?, pinTop?, pinBottom?, pinLeft?, pinRight?} — for object-based pages
```

### `liquid.pageRule`

**Liquid Page Rule** · menu: Layout › Liquid Layout

```text
{rule: off|scale|reCenter|guideBased|objectBased|controlledByParent (the parent page's rule), pages?: [1-based] (default: all)}
```

## list

### `list.bullets`

**Apply Bullets** · menu: Type › Bulleted & Numbered Lists

```text
{on?: bool (default: off when every selected paragraph has bullets, else on)} — the Bulleted List button: paragraphs with no indents get the default hanging indent (left 18 pt, first line −18 pt); taking bullets off removes that indent if it is still as applied
```

### `list.define`

**Define Lists…** · menu: Type › Bulleted & Numbered Lists

```text
{name, continueAcrossStories?: true, rename?} — paragraphs join it with type.para {listType: numbers, listName}
```

### `list.delete`

**Delete List**

```text
{name}
```

### `list.numbers`

**Apply Numbers** · menu: Type › Bulleted & Numbered Lists

```text
{on?: bool (default: off when every selected paragraph is numbered, else on)} — the Numbered List button, as list.bullets
```

## math

### `math.insert`

**Insert Math Expression…** · menu: Type

```text
{latex, size?: points (12), x?, y?, spread?} or {id, latex, size?} — at the text insertion point (inline), else as a frame; with `id`: edits that equation
```

### `math.svg`

**Math Expression SVG**

```text
{latex, size?} → {svg, width, height} — typeset without placing
```

## media

### `media.get`

**Media**

```text
{id?} → {kind, name, playOnPageLoad, loop, controls, poster}
```

### `media.options`

**Media Options**

```text
{ids?, playOnPageLoad?, loop?, controls?, poster?: {path | base64+name} | null (placeholder)} — for placed video and sound
```

## note

### `note.convertFromText`

**Convert to Note** · menu: Type › Notes

```text
{author?} → {story, id}. The selected text moves into a new note anchored where it was.
```

### `note.convertToText`

**Convert Note to Text** · menu: Type › Notes

```text
{story, id} — the note's text replaces its anchor
```

### `note.delete`

**Delete Note** · menu: Type › Notes

```text
{story, id}
```

### `note.edit`

**Edit Note**

```text
{story, id, text?, author?}
```

### `note.list`

**Notes**

```text
{} → [{story, id, at, author, text}] in story order
```

### `note.new`

**New Note** · menu: Type › Notes

```text
{text, author?} — at the insertion point → {story, id}
```

### `note.next`

**Next Note** · menu: Type › Notes

```text
{} → {story, id, pos}. The caret moves after the anchor of the story's next note.
```

### `note.previous`

**Previous Note** · menu: Type › Notes

```text
{} → {story, id, pos}. The caret moves after the anchor of the story's previous note.
```

### `note.split`

**Split Note** · menu: Type › Notes

```text
{story, id, at} → {story, id}. The note's text from byte `at` on moves into a new note anchored right after it.
```

## object

### `object.align`

**Align** · menu: Window › Object & Layout › Align

```text
{edge: left|hcenter|right|top|vcenter|bottom, to?: selection|keyObject|margins|page|spread (default: keyObject while a key object is set), ids?}
```

### `object.altText`

**Object Export Options** · menu: Object

```text
{text, ids?} — alternative text for tagged PDF and EPUB
```

### `object.arrange`

**Arrange** · menu: Object › Arrange

```text
{to: front|forward|backward|back, ids?}
```

### `object.attributes`

**Attributes** · menu: Window › Output › Attributes

```text
{overprintFill?, overprintStroke?, overprintGap?, nonprinting?: bool, ids?} — Attributes panel
```

### `object.bevel`

**Bevel and Emboss** · menu: Object › Effects

```text
{on?: bool, size?, depth? (%), angle?, globalLight?: bool, highlight?, highlightOpacity?, shadow?, shadowOpacity?, level?: object|fill|stroke|text|graphic (with the Type tool and no ids: text), ids?}
```

### `object.bringForward`

**Bring Forward** · menu: Object › Arrange · shortcut: `Cmd+]`

```text
{}
```

### `object.bringToFront`

**Bring to Front** · menu: Object › Arrange · shortcut: `Cmd+Shift+]`

```text
{}
```

### `object.caption`

**Generate Static Caption** · menu: Object › Captions

```text
{text?: template (default "{name}"; variables {name} {path} {altText} {label} {ppi} {dimensions} {format}), position?: below|above|left|right, offset? (pt, 0), height? (pt, 24), style?: paragraph style, live?: bool (kept current as the source changes), ids?} → {ids}
```

### `object.clearEffects`

**Clear Effects** · menu: Object › Effects

```text
{level?: object|fill|stroke|text|graphic|all (all: every level loses its effects and becomes Normal 100 %, the Effects panel's Clear All; without level or levels: all with opaque, else the object level, or text with the Type tool and no ids), levels?: [object|fill|stroke|text|graphic…] (several levels at once, one undo step; not with level; a level no target has is skipped), opaque?: bool (the level also becomes Normal 100 %), ids?} — removes a level's effects (the Effects panel's trash button, for every selected level)
```

### `object.clearFittingOptions`

**Clear Frame Fitting Options** · menu: Object › Fitting

```text
{ids?} — the frames' fitting options back to the defaults: no auto-fit, no crop amounts, the centre reference point; the content stays where it is
```

### `object.clippingPath`

**Clipping Path…** · menu: Object › Clipping Path

```text
{type?: alpha|edges (default alpha), threshold?: 0–255 (alpha: opaque above; edges: darker than 255 − threshold counts; default 25), tolerance?: px (2), ids?} — traces the placed graphic and makes the outline the frame (Convert Clipping Path to Frame)
```

### `object.clippingPathOptions`

**Clipping Path Options…** · menu: Object › Clipping Path

```text
{type?: none, invert?: bool, includeInsideEdges?: bool, ids?} — without type, invert or includeInsideEdges, reports each selected graphic's clipping path ({items: [{id, type: none|detectEdges|alphaChannel|photoshopPath|userModifiedPath, anchors, invert, includeInsideEdges, threshold, tolerance, inset, sourceName}]}); type none removes it, invert shows the graphic outside it instead of inside
```

### `object.color`

**Apply Color**

```text
{color: "#rrggbb"|{c,m,y,k}(0..100)|[r,g,b](0..255)|{model: rgb|cmyk|gray, r,g,b|c,m,y,k|k}(0..1), target?: fill|stroke, text?: bool, cells?: bool, edges? (as table.setCell stroke edges), ids?} — an unnamed colour (not in the Swatches panel until Add to Swatches) on the selection (with nothing selected, the colour of new shapes); `text`: on the selected text, or the text of the selected frames (Formatting Affects Text); `cells`: with table cells selected, the cells' fill (target fill) or the chosen edges' stroke colour
```

### `object.content`

**Content** · menu: Object › Content

```text
{type: graphic|text|unassigned, ids?}
```

### `object.convertShape`

**Convert Shape** · menu: Object › Convert Shape

```text
{to: rectangle|roundedRectangle|beveledRectangle|inverseRoundedRectangle|ellipse|triangle|polygon|line|orthogonalLine|openPath|closedPath, ids?}
```

### `object.cornerOptions`

**Corner Options…** · menu: Object

```text
{shape: none|rounded|inverseRounded|inset|bevel|fancy, size, corners?: [{shape, size} | null] (4 entries in path order: top-left, top-right, bottom-right, bottom-left; replaces shape and size; null keeps that corner of each object), ids?}
```

### `object.defaultFillStroke`

**Default Fill and Stroke**

```text
{ids?} — no fill and a black stroke; locked objects stay as they are. With nothing selected: for new shapes
```

### `object.directionalFeather`

**Directional Feather** · menu: Object › Effects

```text
{on?: bool, widths?: [top, left, bottom, right] | number, level?: object|fill|stroke|text|graphic (with the Type tool and no ids: text), ids?}
```

### `object.distribute`

**Distribute** · menu: Window › Object & Layout › Align

```text
{axis: horizontal|vertical, by?: centers|spacing, edge?: top|vcenter|bottom|left|hcenter|right (Distribute Objects: that line of each object; `axis` follows from it), spacing?: points (with edge, the lines this far apart; without edge, the gaps between objects), to?: selection|keyObject|margins|page|spread (default: keyObject while a key object is set), ids?} → without spacing, evenly between the outermost objects, which stay put (the key object moves like any other), or across the margins, page or spread (two objects are enough then); with spacing, from the key object (to: keyObject), which stays put, else from the first object (margins, page and spread then play no part). Locked objects count but stay put; an error when one would have to move to the margins, page or spread, or around the key object
```

### `object.dropShadow`

**Drop Shadow** · menu: Object › Effects · shortcut: `Cmd+Alt+M`

```text
{on?: bool, distance?, angle?, globalLight?: bool, opacity?, size?, spread? (%), color? (swatch), mode?: blend mode (multiply…), level?: object|fill|stroke|text|graphic (with the Type tool and no ids: text), ids?}
```

### `object.effects`

**Effects**

```text
{effects?: {dropShadow?: {on?, color?, opacity?, angle?, globalLight?, distance?, size?, spread?}, innerShadow?, outerGlow?, innerGlow? {on?, color?, opacity?, size?, choke?, center?, mode? (blend mode: Screen, Multiply, …; Screen by default), technique?: softer|precise}, bevel?, satin?, feather? (width), featherOptions? {choke? (%), corners?: sharp|rounded|diffused}, directionalFeather?, gradientFeather?} (the fields given replace the object's, as the Effects dialog sets them), opacity?: 0..1, blend?, level?: object|fill|stroke|text|graphic (the level effects, opacity and blend go to; with the Type tool and no ids: text), levels?: {object?|fill?|stroke?|text?|graphic?: {effects?, opacity?, blend?}} (several levels at once, each merged as effects, opacity and blend are; not with level or the top-level effects, opacity and blend), globalLight? (the document's global light angle, as an Angle field with Use Global Light sets it), ids?} — every effect at once, one undo step
```

### `object.exportOptions`

**Object Export Options…** · menu: Object

```text
{ids?, artifact?: bool (tagged PDF decoration), rasterize?: bool (EPUB/HTML image), align?: left|center|right|"", pageBreakBefore?: bool, altText?}
```

### `object.feather`

**Basic Feather** · menu: Object › Effects

```text
{width (0 = off), level?: object|fill|stroke|text|graphic (with the Type tool and no ids: text), ids?}
```

### `object.fill`

**Fill**

```text
{swatch? (a swatch's name, e.g. [Paper]), tint?: 0..1, ids?} — at least one; a tint alone keeps each object's own swatch (the Swatches panel's Tint field). With nothing selected: the fill of new shapes
```

### `object.findByLabel`

**Find by Script Label**

```text
{label} → ids of objects whose label is `label`
```

### `object.fit`

**Fitting** · menu: Object › Fitting

```text
{mode: fillProportionally (preserves aspect ratio, covers frame, clips overflow)|fitProportionally (preserves aspect ratio, shows whole image, may leave empty space)|fitContentToFrame (stretches content to frame)|centerContent (keeps current size, positions at fitting alignment)|fitFrameToContent (resizes frame to content), axis?: both|height|width (frame-local sides Fit Frame to Content moves; default both), ref?: 0..8 (reference point 0..=8, row-major from top-left, kept fixed when fitting text frames; default follows vertical justification and the text's alignment), ids?} — a selected anchored graphic supports fitProportionally; locked objects and objects on locked layers are left as they are
```

### `object.fittingOptions`

**Frame Fitting Options…** · menu: Object › Fitting

```text
{autoFit?: bool, fitting?: none|fillProportionally|fitProportionally|fitContentToFrame|centerContent, align?: 0..8 (reference point, 4 = centre), crop?: n | [t, l, b, r] (negative adds space), ids?}
```

### `object.globalLight`

**Global Light…** · menu: Object › Effects

```text
{angle} — the light angle shared by shadows that use Global Light
```

### `object.gradient`

**Gradient**

```text
{kind?: linear|radial, stops?: [{location: 0–100, color: "#rrggbb"|{c,m,y,k}(0..100)|[r,g,b](0..255)|{model: rgb|cmyk|gray, …}(0..1) | swatch: a color swatch's name (as dropped on the Gradient panel: its color on screen, its inks in print), opacity?: 0–100, midpoint?: 13–87}], reverse?: bool, angle?: degrees, from?: [x,y], to?: [x,y] (spread coords: the Gradient Swatch tool's drag), target?: fill|stroke, cells?: bool, ids?} → {swatch, kind, stops: [{location, color, swatch?, opacity, midpoint}], cells?} — edits the fill's (or the stroke's) gradient (an unnamed gradient unless it equals a gradient swatch); `cells`: the selected table cells' fill (the first cell's gradient is edited; each cell gets the swatch at full tint and `angle` when given; no from/to, fill only)
```

### `object.gradientFeather`

**Gradient Feather** · menu: Object › Effects

```text
{on?: true, radial?, angle?, start?: opacity 0–100 (100), end?: (0), from?: [x,y], to?: [x,y] (spread coords: the Gradient Feather tool's drag), ids?}
```

### `object.group`

**Group** · menu: Object · shortcut: `Cmd+G`

```text
{ids?}
```

### `object.hide`

**Hide** · menu: Object · shortcut: `Cmd+3`

```text
{ids?}
```

### `object.imageColorSettings`

**Image Color Settings**

```text
{ids?: [id], profile?: default|embedded|<profile name>, intent?: document|perceptual|relative|saturation|absolute} → {graphics: [{id, kind: rgb|cmyk|gray|indexed|bitmap, embedded: name|null, profile, intent, intentAvailable}], skipped?: [id], intentSkipped?: [id]} — without profile and intent, a read. skipped: targets that aren't placed raster images (refused when no target is one). An intent other than document goes to the RGB and CMYK images and leaves the grayscale, bitmap and indexed ones as they are, listed in intentSkipped; refused when no target takes an intent
```

### `object.innerGlow`

**Inner Glow** · menu: Object › Effects

```text
{on?: bool, opacity?, size?, choke? (%), center?: bool (glow from the centre), color?, level?: object|fill|stroke|text|graphic (with the Type tool and no ids: text), ids?}
```

### `object.innerShadow`

**Inner Shadow** · menu: Object › Effects

```text
{on?: bool, distance?, angle?, globalLight?: bool, opacity?, size?, choke? (%), color?, mode?: blend mode, level?: object|fill|stroke|text|graphic (with the Type tool and no ids: text), ids?}
```

### `object.label`

**Script Label** · menu: Window › Utilities › Script Label

```text
{label, ids?} — free text scripts and agents can find objects by
```

### `object.layerOptions`

**Object Layer Options…** · menu: Object

```text
{ids?, hidden: [layer name], useDefaults?: bool} — hide layers; useDefaults:false makes [] explicitly all on; legacy [] restores file defaults
```

### `object.levels`

**Effects Levels**

```text
{content?: bool (the placed graphic, as a Direct Selection of it; default: the selection's), ids?} → {count, available: [level…] (the levels every target has, in Effects panel order), levels: [{level, opacity, blend, effects: [name…], mixed: {opacity, blend, effects}}…] (each level a target has; null where the targets differ)}
```

### `object.lock`

**Lock** · menu: Object · shortcut: `Cmd+L`

```text
{ids?}
```

### `object.makeCompoundPath`

**Make Compound Path** · menu: Object › Paths · shortcut: `Cmd+8`

```text
{ids?} — one path from the selected paths (the backmost object's look); paths inside others become holes → {id}
```

### `object.matchAttributes`

**Apply Attributes (Eyedropper)**

```text
{from: id, ids?, target?: fill|stroke} — copy fill, stroke, corners, opacity, effects, wrap; with text selected, no ids or id and no objects selected, the text takes from's fill colour (its stroke colour with target stroke)
```

### `object.opacity`

**Opacity**

```text
{opacity?: 0..1 (with neither value, 1), blend?: normal|multiply|… (alone, keeps each level's opacity), level?: object|fill|stroke|text|graphic (with the Type tool and no ids: text), ids?}
```

### `object.outerGlow`

**Outer Glow** · menu: Object › Effects

```text
{on?: bool, opacity?, size?, spread? (%), color?, mode?: blend mode (screen…), level?: object|fill|stroke|text|graphic (with the Type tool and no ids: text), ids?}
```

### `object.pathfinder`

**Pathfinder** · menu: Object › Pathfinder

```text
{op: add|subtract|intersect|exclude|minusBack, ids?} — combine the selected shapes into one, which keeps the frontmost object's look and content (a placed graphic stays in it); Subtract keeps the backmost → {id}
```

### `object.pdfLayers`

**Object Layers**

```text
{id?} → [{name, visible, default}] — the layers of the selected placed PDF
```

### `object.pdfPage`

**Placed PDF Page…** · menu: Object

```text
{ids?, page: n (1-based), crop?: crop|art|trim|bleed|media|contentVisible|contentAll (default: keep the current one)} — show another page (or artboard) of the selected placed PDFs, in place of the one shown
```

### `object.pdfPageInfo`

**Placed PDF Page**

```text
{id?} → {id, page (1-based), pages, crop, artboards (the file is an .ai)} — the page shown by the placed PDF
```

### `object.primaryTextFrame`

**Primary Text Frame** · menu: Object

```text
{on?: bool (default: toggle), ids?} — the selected text frame's story becomes the primary story (Smart Text Reflow adds and removes pages for it)
```

### `object.qrCode`

**Generate QR Code…** · menu: Object

```text
{type?: url|text|sms|email|vcard (default url), content (url/text), number?, message?, to?, subject?, body?, name?, phone?, email?, org?, url?, color? (swatch, [Black]), rect? (new object; else into the selected frame, or re-encode a selected code), spread?} → {id, content}
```

### `object.releaseCompoundPath`

**Release Compound Path** · menu: Object › Paths · shortcut: `Cmd+Alt+Shift+8`

```text
{ids?} — each subpath becomes its own object → {ids}
```

### `object.rename`

**Rename**

```text
{id | ids?, name}
```

### `object.reorder`

**Reorder Objects**

```text
{ids?, above?: id | below?: id | index?: n (0 = top of the layer), layer?, extract?: bool} — moves the objects (siblings on one spread) in the stacking order: in front of `above` or behind `below` (onto that object's layer), or to `index` in `layer` counted from the top (default: the first object's layer, index 0). Group members stay in their group unless `extract` explicitly moves them from ordinary groups to the spread, preserving spread-space transforms and text stories. Leaves the document (and undo history) alone when nothing would change.
```

### `object.satin`

**Satin** · menu: Object › Effects

```text
{on?: bool, opacity?, angle?, distance?, size?, invert?: bool, color?, level?: object|fill|stroke|text|graphic (with the Type tool and no ids: text), ids?}
```

### `object.sendBackward`

**Send Backward** · menu: Object › Arrange · shortcut: `Cmd+[`

```text
{}
```

### `object.sendToBack`

**Send to Back** · menu: Object › Arrange · shortcut: `Cmd+Shift+[`

```text
{}
```

### `object.setFlags`

**Set Visibility / Lock**

```text
{ids: [id], hidden?: bool, locked?: bool} — Layers panel eye/lock per object
```

### `object.setLayer`

**Move to Layer**

```text
{layer, ids?} — a group member moves its whole top-level group
```

### `object.showAll`

**Show All on Spread** · menu: Object · shortcut: `Cmd+Alt+3`

```text
{}
```

### `object.stroke`

**Stroke**

```text
{swatch?, tint?: 0–1, weight?: 0–1000 pt, align?: center|inside|outside, type?: {kind: solid|dashed|dotted|thickThin|thinThick|thinThin|thickThick|thinThickThin|thickThinThick|wavy|hashed|stripes|style, pattern?: [dash, gap, …] (dashed: required, 1 to 64 lengths in points, each 0 or 0.1 to 10000, not all 0), bands?: [[start, width], …] (stripes: required, 1 to 64 bands as fractions of stroke weight, width above 0, ending inside 0–1), name?: string (style: required, a stroke style of the document)} (other kinds take no extra fields; unknown type fields are errors), cap?: butt|round|projecting, join?: miter|round|bevel, miterLimit?: 1–500, start?, end?: none|simple|simpleWide|triangle|triangleWide|barbed|curved|circle|circleSolid|square|squareSolid|bar, gapSwatch?, gapTint?: 0–1, gapOverprint?: bool, ids?} (a value out of range or not listed is an error). With nothing selected: the stroke of new shapes
```

### `object.swapFillStroke`

**Swap Fill and Stroke**

```text
{ids?} — each object's fill and stroke colours (and tints) trade places; locked objects stay as they are. With nothing selected: those of new shapes
```

### `object.textFrameOptions`

**Text Frame Options…** · menu: Object · shortcut: `Cmd+B`

```text
{columns? (1..40), gutter? (pt, 0..15552), inset?: number|[t,l,b,r] (pt, each 0..15552; a list has four sides, null keeps that side), verticalJustification?: top|center|bottom|justify, paragraphSpacingLimit? (pt: Justify adds at most this between paragraphs, the rest between lines), columnsKind?: fixedNumber|fixedWidth|flexibleWidth, columnWidth? (pt, Fixed Width), firstBaseline?: ascent|capHeight|leading|xHeight|emboxHeight|fixed, firstBaselineMin? (pt), autoSize?: off|heightOnly|widthOnly|heightAndWidth|heightAndWidthProportionally, autoSizeReference?: topLeft|topCenter|topRight|leftCenter|center|rightCenter|bottomLeft|bottomCenter|bottomRight (the point that stays put), useMinimumHeight?: bool, minimumHeight? (pt), useMinimumWidth?: bool, minimumWidth? (pt), noLineBreaks?: bool, ignoreWrap?, balanceColumns?, columnRule?: bool, columnRuleWeight? (pt), columnRuleColor? (swatch name), columnRuleTint? (0..1), columnRuleOffset? (pt, horizontal), columnRuleTopInset? (pt), columnRuleBottomInset? (pt), baselineGrid?: {start? (pt), increment? (pt), relativeTo?: page|margin|frame|inset} (the frame's custom baseline grid; fields not given keep the frame's, or come from the document grid; null turns it off), vertical?: bool (sets the story direction of the frames' stories, as Type ▸ Story Direction), ids? (without ids or selected objects: the frame showing the text caret, or every frame holding part of the selected text)}
```

### `object.textWrap`

**Text Wrap** · menu: Window · shortcut: `Cmd+Alt+W`

```text
{mode?: none|boundingBox|contour|jumpObject|jumpToNextColumn (boundingBox when absent, unless side, contour, contourPath, insideEdges or threshold is given; null or those: each object's own, unchanged), offset?: number|[t,l,b,r] (a null side keeps each object's own), invert?: bool, side?: bothSides|leftSide|rightSide|towardsSpine|awayFromSpine|largestArea, contour?: boundingBox|graphicFrame|sameAsClipping|alphaChannel|detectEdges|photoshopPath (Image Path: a path saved in a PSD, JPEG or TIFF image), contourPath?: string (photoshopPath: the saved path's name; empty: the image's clipping path, else its first path), insideEdges?: bool (alphaChannel, detectEdges: text may enter transparent or light holes), content?: bool (the placed graphic instead of its frame; default: whether the selection is the frame's content), threshold?: 0..254 (alphaChannel: pixels more opaque count; detectEdges: pixels darker than 255 − threshold over white count; default 25), ids?}; offset or contour drops a custom wrap boundary (imported, or a user-modified path), and so does contourPath on an Image Path wrap (other wraps keep their boundary and path name); another mode drops a user-modified path; returns {changed, warnings}: warnings say why an Image Path contour follows the frame: the linked image isn't loaded, its paths can't be read, it has no saved paths or none of that name, or the path has no closed shape or is too complex to follow
```

### `object.textWrapPath`

**Text Wrap Outline**

```text
{id, content?: bool (prefer the placed graphic's wrap; default the frame's, or the graphic's when only it wraps), path?: [{anchors: [{p, in?, out?}], closed?: bool}] (spread coords) | null} — without path, reports the outline the wrap follows → {custom: bool (a user-modified path), mode, subpaths: [{closed, anchors: [{p, in, out}]}]} (spread coords; anchor indices as the anchor commands with `wrap: true` take them); a path sets it as the wrap's user-modified outline; null drops it, so the wrap follows its contour type again
```

### `object.transparencyGroup`

**Group Transparency**

```text
{isolate?: bool, knockout?: bool, ids?} — Effects panel: Isolate Blending, Knockout Group
```

### `object.ungroup`

**Ungroup** · menu: Object · shortcut: `Cmd+Shift+G`

```text
{ids?}
```

### `object.unlockAll`

**Unlock All on Spread** · menu: Object · shortcut: `Cmd+Alt+L`

```text
{} — the objects it unlocks become the selection, except hidden ones and those on a locked or hidden layer
```

## page

### `page.transition`

**Page Transition**

```text
{pages?: [1-based] | spread? | all?: bool, kind: blinds|box|comb|cover|dissolve|fade|push|split|uncover|wipe|zoomIn|zoomOut|none, duration?: seconds (1), horizontal?: bool} — for interactive PDF
```

### `page.transitions`

**Page Transitions**

```text
{} → [{spread, kind, duration, horizontal}]
```

## path

### `path.addAnchor`

**Add Anchor Point**

```text
{id, at: [x,y] (spread coords; the nearest point on the path), tolerance?: pt (default 4), wrap?: bool (on the object's text wrap outline instead), content?: bool (with wrap: prefer the placed graphic's wrap)} → {subpath, anchor}
```

### `path.appendAnchor`

**Add Anchor**

```text
{id, anchor: {p, in?, out?} (spread coords), subpath?: index (default the last), at?: end|start (default end)} — after the subpath's last anchor, or before its first with `at: start`
```

### `path.close`

**Close Path** · menu: Object › Paths

```text
{id, subpath?: index (default every subpath)}
```

### `path.convertAnchor`

**Convert Direction Point**

```text
{id, subpath, anchor, to?: [x,y] (spread coords: drag out symmetric handles to there), corner?: bool} — without `to`, a smooth point becomes a corner and a corner gets smooth handles
```

### `path.convertPoints`

**Convert Point**

```text
{kind: plain|corner|smooth|symmetrical, ids?} — the Direct Selection tool's selected points, or every point of the selected paths: plain (no direction handles), corner (independent handles), smooth (collinear handles), symmetrical (collinear, equal length) → {converted}
```

### `path.create`

**Create Path**

```text
{spread?, anchors: [{p:[x,y], in?:[x,y], out?:[x,y]}], closed?: bool}
```

### `path.deleteAnchor`

**Delete Anchor Point**

```text
{id, subpath, anchor, wrap?: bool (a point of the object's text wrap outline instead), content?: bool (with wrap: prefer the placed graphic's wrap)} — removes the point (and the object when no path is left; a wrap outline with no point left turns the wrap off)
```

### `path.deletePoints`

**Delete Points**

```text
{points?: [[id, subpath, index]], wrap?: bool (points of the objects' text wrap outlines), content?: bool (with wrap: prefer the placed graphic's wrap; default: whether the selection is the frame's content)} — the Direct Selection tool's selected points by default (its selected wrap outline points when no path point is selected), in one undo step (Properties › Quick Actions › Delete Point(s)); a subpath left with one point goes, and an object with none is removed → {deleted, removed: [id]}
```

### `path.erase`

**Erase**

```text
{id, points: [[x,y], …] (spread coords: the Erase tool's drag), tolerance?: pt (default 4)} — removes the stretch of path the drag ran along
```

### `path.join`

**Join** · menu: Object › Paths

```text
{ids?} — one open path: closes it; two open paths: joins them where their ends are nearest (coincident ends become one point) into the first, and removes the second → {id}
```

### `path.moveAnchors`

**Move Anchors**

```text
{id, anchors: [[subpath, index]], dx, dy, handle?: in|out, wrap?: bool, content?: bool} | {points: [[id, subpath, index, dx?, dy?]], dx?, dy?, wrap?: bool, content?: bool} (anchors of several paths, as Direct Selection drags them: one step; a point's own dx, dy win over the shared ones) — spread space; with wrap, the anchors of the objects' text wrap outlines (as object.textWrapPath lists them), which the first edit makes a user-modified path; content prefers a placed graphic's wrap
```

### `path.reverse`

**Reverse Path** · menu: Object › Paths

```text
{ids?, subpath?: index (only that subpath of the first target)} — the anchors run the other way (the end point becomes the start)
```

### `path.setAnchor`

**Set Anchor**

```text
{id, subpath?: index (default the last), anchor: index|"first"|"last", p?, in?, out? (spread coords)} — moves an anchor or its direction lines; with both lines given and collinear it becomes smooth
```

### `path.smooth`

**Smooth**

```text
{id, points: [[x,y], …] (spread coords), tolerance?: pt (default 4)} — re-fits the stretch the drag ran along with fewer, smoother anchors
```

### `path.split`

**Split Path**

```text
{id, at: [x,y] (spread coords; the nearest point on the path)} — Scissors: an open path becomes two, a closed one opens there → {ids}
```

## place

### `place.cancel`

**Cancel Image Placement**

```text
{} — clears every loaded image
```

### `place.contactSheet`

**Place Contact Sheet** · menu: File

```text
{columns?: 3, rows?: 4, gutter?: 6, columnGutter?, rowGutter?, margin?: 36} — place all loaded images on new pages
```

### `place.cycle`

**Cycle Loaded Images**

```text
{dir: 1|-1} — makes the next (1) or previous (-1) loaded image the current one
```

### `place.drop`

**Place Loaded Graphic**

```text
{spread?, x, y, rect?: [x0,y0,x1,y1], frame?: id, story?, table?, row?, col? (all four or none: a table cell; an empty or graphic cell becomes a graphic cell, a cell with text gets an inline anchored graphic), pos?: cell text byte for an inline graphic (default: the end of the cell's text)}
```

### `place.grid`

**Place Image Grid**

```text
{spread?, rect: [x0,y0,x1,y1], columns?: 1, rows?: 1, gutter?: 6, columnGutter?, rowGutter?} — place queued images in row order
```

### `place.load`

**Load Place Cursor**

```text
{path | base64, name?, files?: [{path | base64, name?, embed?}], append? (keep the images already loaded and queue these after them), embed? (keep every image's bytes in the document; default: images read from a path link to their files)} — load up to 1000 images into the place cursor, in order (then click/drag with the placeGun tool)
```

### `place.sheets`

**Spreadsheet Import Options: Sheets**

```text
{path | base64, name} → {format: xlsx|xls|ods, sheets: [{name, hidden, usedRange: "A1:G15" | null}], names: [{name, sheet: the sheet it is scoped to | null (workbook-wide), range: "Sheet1!A1:G15"}], formatting, pictures, hiddenCells} — the worksheets (chart and dialog sheets left out) and the range names that are one rectangular range (hidden names left out) of a workbook, for file.place's `sheet`; formatting, pictures and hiddenCells say what the format gives (false for .ods)
```

### `place.skip`

**Skip Loaded Image**

```text
{} — drops the current loaded image without placing it and loads the next; the last one ends placing
```

### `place.styles`

**Import Options: Styles**

```text
{path | base64, name} → {paragraph: [name], character: [name], conflicts: [name]} — the styles a Word/RTF file brings (for styleMap / styleConflicts)
```

## preflight

### `preflight.embed`

**Embed Preflight Profile**

```text
{name?: a user profile (default: the document's profile), replace?: bool = false} → {name}: keeps a copy of the profile in the document, which has room for one; `replace` lets it take the place of another, but never of one this version can't read
```

### `preflight.info`

**Preflight Info**

```text
{kind?: an issue's kind} → {kind, label, why, fix: [string], fromStyle: bool}, or the list of them for every kind without `kind`: what the issue means, why it is reported and how to fix it. `fromStyle`: its cause is usually a style or swatch, and `fix` ends with where to change it (the book's style source too, for a document of the open book)
```

### `preflight.options`

**Preflight Options**

```text
{workingProfile?: string|null, embedWorking?: bool, onOpen?: useEmbedded|useWorking, layers?: all|visible|visibleAndPrintable, includeNonPrinting?: bool, pasteboard?: bool, enableForAll?: bool, rowLimit?: 1-10000|null, checkBeforeOutput?: bool} → the options as stored; without parameters it only reads them. `workingProfile`: a built-in or a user profile, null for [Basic]; `embedWorking`: new documents keep a copy of it; `onOpen`: which profile a document opens with; `layers`, `includeNonPrinting`, `pasteboard`: the objects checked; `enableForAll`: whether documents opened or created later are checked while they are edited; `rowLimit`: the most issues of each kind the panel lists, null for all; `checkBeforeOutput` (off until it is turned on): whether the Export PDF, Print, Print Booklet and Package dialogs tell of errors before they go on (the Book panel's Export PDF… tells of those the latest book.preflight found in the files it exports, and checks nothing itself; a command takes `preflight` instead)
```

### `preflight.profile`

**Preflight Profile**

```text
{name?} → {name, source: builtIn|user|document, description, rules: {links, color, images, objects, text, document}, missing? (the name chosen for the document, when no profile has it), unreadable? (the document's own profile chosen for it, when this version can't read it: it stays in the document, and the profile answered stands in)}: profile `name`, or the one the active document is checked with
```

### `preflight.report`

**Save Preflight Report…**

```text
{format?: txt|pdf (default: by the extension of `path`, else txt), path?, pages?: "1-8, 3", pageNumbering?: absolute|section, profile?: name, layers?: all|visible|visibleAndPrintable, includeNonPrinting?: bool, pasteboard?: bool (as in preflight.run)} → {path, bytes}, or {base64, fileName} without `path`: checks the document and writes what was found, by category and kind, with the cause and the fix of each kind. It lists every issue, whatever the row limit, and runs whether or not live preflight is on
```

### `preflight.rules`

**Preflight Rules**

```text
{} → [{id, category, label, kinds: [issue kind], on, severity, live: bool (false: only `preflight.run` checks it), params: [{id, label, type: number|integer|choice|sizes, unit?, min?, max?, options?, default}]}]: every rule a preflight profile sets, with the defaults of [Basic]
```

### `preflight.run`

**Preflight Document** · menu: Window › Output › Preflight

```text
{profile?: name (default: the document's), layers?: all|visible|visibleAndPrintable, includeNonPrinting?: bool, pasteboard?: bool (default: the Preflight Options), pages?: "1-8, 3" (list only the issues of objects that touch these pages, and those that belong to no page; the whole document is checked. `errors` and `warnings` count the ones listed), pageNumbering?: absolute|section (how `pages` names pages, as in file.exportPdf), rowLimit?: whole number (list at most this many issues of each kind; the counts stay), minPpi?: number (reports images below it, whatever the profile says), inkLimit?: percent (reports total ink over it, whatever the profile says; each spread is separated at 72 dpi as ink.separations does)} → {errors, warnings, profile: {name, source: builtIn|user|document, missing? (the name chosen for the document, when no profile has it), unreadable? (the document's own profile, when this version can't read it)}, outOfRange? (with `pages`: how many issues are on other pages), capped?: [{kind, total, shown}] (with `rowLimit`: the kinds with issues left out), issues: [{severity, category, rule, kind, message, item?, page?}]}. `minPpi` and `inkLimit` apply as given, also beyond the range a profile takes. An object on a parent page is reported once, without a page; one anchored in text is on the page of the frame that shows it. It runs whether or not live preflight is on
```

### `preflight.setOn`

**Preflight Document**

```text
{on: bool} → {on}: whether the document is checked while it is edited. Not an undo step or an unsaved change; the next save keeps it
```

### `preflight.setProfile`

**Preflight Profile**

```text
{name: string|null} → {profile}: the profile the document is checked with; null chooses the working profile. Not an undo step or an unsaved change; the next save keeps it
```

### `preflight.unembed`

**Remove Embedded Preflight Profile**

```text
{} → {name}: removes the profile kept in the document. A document checked with it goes on with the user profile of that name, else with the working profile
```

## prefs

### `prefs.documentDefaults`

**New Document Defaults**

```text
{} → the settings a new document starts with (Preferences with no document open), every document.preferences key
```

### `prefs.set`

**Preferences**

```text
{showHiddenCharacters?, typographersQuotes?, polygonSides?, starInset?, scaleStrokes?, dimensionsIncludeStroke?, transformationsAreTotals?, absolutePageNumbers?, highlightHj?, highlightKeeps?, highlightCustomTracking?, highlightSubstitutedFonts?, richBlackOutput?, favoriteFonts?: [family], recentFonts?: [family], showFontNamesInEnglish?, smartTextReflow?, autocorrect?, autocorrectList?: [[word, correction]], showAddedText?, showNoteAnchors?, cjkFeatures?: bool|null (CJK-only menu items and dialogs shown; null follows the interface language), rtlFeatures?: bool|null (right-to-left controls shown; null follows the interface language), linkTextFiles? (Create Links When Placing Text and Spreadsheet Files), relinkPreservesDimensions? (a relinked graphic keeps its box; off: its scale), relinkFolder?: original|recent|document (where relink pickers start), findMissingLinks?: auto|ask|off (on open), checkLinksOnOpen?, recoveryMinutes?, recentFilesMax?: 0–100, saveFormat?: designcraft|idml (Save documents as), defaultUnits?: {horizontalUnits?, verticalUnits?, rulerOrigin?, keyboardIncrement? (pt), kerningIncrement? (1/1000 em)} (Units & Increments of new documents), clipboardPaste?: formatted|textOnly (content from other applications pastes with its formatting or as plain text), documentDefaults?: {baselineGrid?, grid?, pasteboard?, marginColor?, columnColor?, bleedColor?, slugColor?, advancedType?, overprintBlack?, glyphFallback?} (what new documents start with, in document.preferences form; objects merge one level deep; null restores the factory value), preflight?: {embedWorking?, onOpen?, layers?, includeNonPrinting?, pasteboard?, enableForAll?, rowLimit?, checkBeforeOutput?} (as in preflight.options)} → all application preferences
```

## preset

### `preset.delete`

**Delete Presets**

```text
{kind, names: [string], source?: user|document = user} → {deleted, warning?}: deletes user presets or ones kept in the active document (an undo step); nothing is deleted when a name is missing or built-in; a default or old name naming one is cleared; `warning` says when one could not be, after the presets are deleted. An error after some were deleted names them
```

### `preset.duplicate`

**Duplicate Preset**

```text
{kind, name, source?: builtIn|user|document, newName?} → {name, warning?}: copies a preset to a user preset named `newName`, or `<name> copy`, `<name> copy 2`…. `warning` says when this version does nothing with presets of the kind
```

### `preset.embed`

**Embed Preset**

```text
{kind, name, source?: user|builtIn} → {name, warning?}: keeps a copy of a user preset in the active document, replacing one of that name unless this version can't read it (kinds that travel only). `warning` says when this version does nothing with presets of the kind
```

### `preset.export`

**Export Preset**

```text
{kind, name, source?: user|document = user, path?} → {name, path} after writing the preset file to `path`, or {name, base64, fileName: "<name>.json"}. Built-in presets can't be exported
```

### `preset.get`

**Preset**

```text
{kind, name, source?: builtIn|user|document} → {name, source, settings}; without `source`, the active document's preset of that name, then the user's, then the built-in
```

### `preset.import`

**Import Presets**

```text
{kind?, path?|base64?, name? (the file name; its stem names the preset), onConflict?: rename|replace|skip = rename, into?: user|document = user} → {kind, added, replaced, renamed: [{from, to}], skipped, unchanged, errors: [{name, message}], warning?}: a preset file (`kind` defaults to the file's), or the presets of `kind` a DesignCraft document keeps. A name a built-in has is always renamed. A preset that this version can't read is never replaced: the incoming one takes another name, or is left out with `skip`. A preset with the same name and settings is left (`unchanged`). Importing into the document is an undo step. `warning` says when this version does nothing with presets of the kind
```

### `preset.kinds`

**Preset Kinds**

```text
{} → [{kind, label, travels, maxUser}]: the kinds of named presets
```

### `preset.list`

**Presets**

```text
{kind, settings?: bool} → [{name, source: builtIn|user|document, overridden?: bool, isDefault: bool, settings? (with `settings: true`)}]: the built-in presets, then the active document's, then the user's (sorted ignoring case)
```

### `preset.rename`

**Rename Preset**

```text
{kind, name, newName, source?: user|document = user} → {name, warning?}: renames a user preset or one kept in the active document (an undo step); a default and old names naming it follow; `warning` says what could not, after the rename is done
```

### `preset.save`

**Save Preset**

```text
{kind, name, settings, replace?: bool = true, into?: user|document = user} → {name, warning?}: saves a user preset, or one kept in the active document (kinds that travel; an undo step); `replace: false` refuses a name a preset there has. Built-in names are refused, except in a document whose kind lets it hold its own (`trap`: `[Default]`), and a preset in the document that this version can't read is not replaced. `warning` says when this version does nothing with presets of the kind
```

### `preset.setDefault`

**Set Default Preset**

```text
{kind, name: string|null} → {}: the kind's default preset, a built-in or a user preset; null clears it. `file.new` without `preset` and New Document start from the document default; Export Layouts and Versions opens on the export default
```

### `preset.unembed`

**Remove Embedded Preset**

```text
{kind, name} → {}: removes a preset kept in the active document
```

## script

### `script.run`

**Run Script**

```text
{text} — command script lines (`command.id {json}`, JSON lines or a JSON array; `$N.path` refers to earlier results) → {results, steps}
```

## select

### `select.container`

**Container** · menu: Object › Select

```text
{} — the group or frame holding the selection
```

### `select.content`

**Content** · menu: Object › Select

```text
{} — the graphic in a frame, or the first object in a group
```

### `select.firstAbove`

**First Object Above** · menu: Object › Select · shortcut: `Cmd+Alt+Shift+]`

```text
{} — the frontmost object on the spread (layers included)
```

### `select.lastBelow`

**Last Object Below** · menu: Object › Select · shortcut: `Cmd+Alt+Shift+[`

```text
{} — the backmost object on the spread
```

### `select.nextAbove`

**Next Object Above** · menu: Object › Select · shortcut: `Cmd+Alt+]`

```text
{}
```

### `select.nextBelow`

**Next Object Below** · menu: Object › Select · shortcut: `Cmd+Alt+[`

```text
{}
```

### `select.nextInGroup`

**Next Object in Group** · menu: Object › Select

```text
{}
```

### `select.previousInGroup`

**Previous Object in Group** · menu: Object › Select

```text
{}
```

## selection

### `selection.key`

**Key Object**

```text
{id} — make a selected item the key object for Align; the current key object drops the key
```

### `selection.set`

**Select**

```text
{ids: [id], add?: bool, content?: bool, anchors?: [[id, subpath, index]] (Direct Selection: the selected anchor points; their paths are selected too), wrapAnchors?: [[id, subpath, index]] (Direct Selection: the selected points of the objects' text wrap outlines, as object.textWrapPath lists them; the objects are selected too)}
```

### `selection.toggle`

**Toggle Selection**

```text
{id}
```

## snippet

### `snippet.export`

**Export Selection as Snippet** · menu: File › Export

```text
{path?} — the selected items (with their stories, styles and images) as a .designcraft snippet; no path: {base64}
```

### `snippet.place`

**Place Snippet**

```text
{path | base64, spread?, x?, y?} → {ids, droppedActions?: button actions the copies lost because what they act on is not in the snippet, warnings?: the shortcuts of incoming styles that were not kept} — items keep their positions unless x/y given (top-left)
```

## spelling

### `spelling.addWord`

**Add to Dictionary** · menu: Edit › Spelling

```text
{word} — add to the document's words (and out of its removed words)
```

### `spelling.at`

**Spelling at Caret**

```text
{story, at} → {language, tag, checked, issue}: the language of the word at byte offset `at` (else of the character at `at`, else before it), whether it has a dictionary, and the misspelling around `at` with its suggestions, or null; null for generated text
```

### `spelling.change`

**Change**

```text
{story, start, end, to, word?} — `word`: the text expected at start..end; refused when it differs
```

### `spelling.check`

**Check Spelling…** · menu: Edit › Spelling · shortcut: `Cmd+I`

```text
{story?, suggestions?: true} → [{story, start, end, word, suggestions, kind, message, language, tag}]: `language` is the proofing language's code (`en`, `fr`: no dialect); `tag` is the run's BCP-47 tag, as `spelling.at` and `spelling.status` give it (null for English with no tag)
```

### `spelling.ignoreWord`

**Ignore All**

```text
{word} — ignore the word everywhere until the app closes (not saved in the document), unless a word list of the document removes it
```

### `spelling.setWords`

**User Dictionary**

```text
{words: [word], list?: "added"|"removed" = "added"} — replace one of the document's word lists; its words leave the other list. A new word must be a single word of at most 64 letters; an entry already in the list is kept as stored. Removed words are misspelled even when a dictionary knows them
```

### `spelling.status`

**Spelling Dictionaries**

```text
{} → {languages: [{language, tag, checked}]} for the languages the document's text uses; text in an unchecked language has no marks, which doesn't mean it is correct
```

### `spelling.words`

**User Dictionary Words**

```text
{list?: "added"|"removed" = "added"} → [word]
```

## states

### `states.create`

**Convert Selection to Multi-State Object** · menu: Window › Interactive › Object States

```text
{ids? (default: the selection; one group's objects or several objects become states)} → {id, states}
```

### `states.list`

**Object States**

```text
{id?} → {states, active}
```

### `states.release`

**Release State to Objects**

```text
{id?} — back to a plain group (every state shows)
```

### `states.rename`

**State Options**

```text
{id?, index, name}
```

### `states.show`

**Show State**

```text
{id?, index? | name?}
```

## story

### `story.get`

**Get Story**

```text
{story? | frame?} → text, frames, paragraphs, vertical, lines, overset (the UTF-8 byte offset into `text` where it stops fitting its frames, not a character index, null when it all fits) and oversetChars (how many characters that leaves, as preflight reports them)
```

### `story.links`

**Linked Stories**

```text
{} → [{story, parent, outOfDate}]
```

### `story.marks`

**Story Markers**

```text
{story?: id (default the text selection's story), table?: id, row?: int, col?: int (a cell of `story`, all three or none), from?: byte offset, to?: byte offset (default the whole text)} → {story, points: [{kind, pos, index, id?, target?, caption? (an object's caption item id)}], spans: [{start, end, conditions, change}]}
```

### `story.options`

**Story Options**

```text
{story?, frame?: a text frame of the story (default: the stories of the text selection or the selected frames), opticalMargin?: bool — Optical Margin Alignment: punctuation and letter edges hang outside the frame in every paragraph of the story except those with ignoreOpticalMargin, opticalMarginSize?: pt (0.1–1296, default 12) — the type size the hang amounts are set for} → {stories}
```

### `story.placeAndLink`

**Place and Link** · menu: Edit

```text
{story (parent), rect, spread?} — a new frame whose story copies the parent and stays linked → {id, story}
```

### `story.replaceRange`

**Edit Story**

```text
{story, cell?: {table, row, col} (a table cell of the story; row and col 0-based), start, end, text} — replace a byte range of the story's text, or of the cell's text, keeping surrounding formatting
```

### `story.setDirection`

**Story Column Direction** · menu: Type › Story Column Direction

```text
{story?, frame?: a text frame of the story (default: the stories of the selection), direction: leftToRight|rightToLeft} — column progression, independent of paragraph direction
```

### `story.setText`

**Set Story Text**

```text
{story, text} — replace a story's whole text
```

### `story.unlink`

**Unlink**

```text
{story}
```

### `story.updateLink`

**Update Link**

```text
{story? (default: every out-of-date linked story)} — the child takes the parent's current content (its own edits are replaced)
```

## strokeStyle

### `strokeStyle.delete`

**Delete Stroke Style**

```text
{name} — strokes using it become solid
```

### `strokeStyle.list`

**Stroke Styles**

```text
{} → [{name, kind}]
```

### `strokeStyle.new`

**New Stroke Style…** · menu: Object › Stroke Styles

```text
{name, type: stripes|dash|dot, bands?: [[start, width] (fractions of the weight)] (stripes: 1 to 64 bands, width above 0, ending inside 0–1), pattern?: [dash, gap, …] (pt)} — apply with object.stroke {type: {kind: "style", name}}
```

## style

### `style.breakLink`

**Break Link to Style**

```text
{kind: paragraph|character} — the selected text keeps its look as local formatting, with [No Paragraph Style] / [None]
```

### `style.cell.apply`

**Apply Cell Style**

```text
{name, clearOverrides?: bool, story?, table?, rows?: [a,b] | row?, cols?: [a,b] | col?} — the target cells (the whole table when the cursor is in it); clearOverrides clears the cells' own values of the attributes the old or new style defines (they take the new style's value, or a new cell's where it leaves one open)
```

### `style.cell.breakLink`

**Break Link to Style**

```text
{story?, table?, rows?: [a,b] | row?, cols?: [a,b] | col?} → {cells: n} — target cells keep their look, lose their cell style and no longer follow the table style's region styles; error when no target cell has a cell style
```

### `style.cell.clearOverrides`

**Clear Overrides**

```text
{story?, table?, rows?: [a,b] | row?, cols?: [a,b] | col?} → {cells: n changed} — each target cell takes its styles' values for every attribute they define (direct style over the table style's region styles); an edited edge is cleared in the cell across it too; nothing to clear leaves no undo step
```

### `style.cell.clearUndefined`

**Clear Attributes Not Defined By Style**

```text
{story?, table?, rows?: [a,b] | row?, cols?: [a,b] | col?} → {cells: n changed} — every attribute but the paragraph style that none of a target cell's styles defines takes a new cell's value; an edited edge is reset in the cell across it too; nothing to reset leaves no undo step
```

### `style.cell.create`

**New Cell Style…**

```text
{name (trimmed; not empty and not in brackets as built-in styles are), fromSelection?: bool (the target cell's look), shortcut?: chord such as "Cmd+Alt+1" | "" (a chord belongs to one style of any kind), fill?: swatch, tint?: 0..1, insets?: n|[t,l,b,r]|{top?, left?, bottom?, right?} (0..1000 pt), vj?: top|center|bottom|justify, firstBaseline?: ascent|capHeight|leading|xHeight|fixed|emboxHeight, firstBaselineMin?: pt, stroke?: {weight?, color?, tint?, type?, gapColor?, gapTint?} (all four edges; values as table.setCell's stroke), strokes?: {top?, left?, bottom?, right?} (each a stroke as stroke, over the default edge, or null to leave that edge out of the style; a dropped edge of a uniform stroke keeps the other three), paragraphStyle?, basedOn?: cell style name, story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)} → {name} — null for an attribute (an inset side included) leaves it out of the style
```

### `style.cell.delete`

**Delete Cell Style**

```text
{name, replaceWith?: cell style (default [None], which keeps the cells' look), preserveFormatting?: bool (default true; read only with [None]: false returns the attributes the style set and a cell did not override to what the region styles its table style still gives it set, else to a new cell's values, paragraph styles kept)} — its cells, the table styles naming it and the styles based on it take the replacement; the styles based on it, and a replacement based on it, keep their look: each holds what it inherited and a new cell's values for what its new parent adds, and the cells on them stay as they are
```

### `style.cell.duplicate`

**Duplicate Cell Style**

```text
{name, to?: name of the copy (default "<name> copy"; made unique)} → {name}
```

### `style.cell.edit`

**Cell Style Options…**

```text
{name, rename?: new name (every use follows), basedOn?: a cell style that doesn't descend from this one, shortcut?: chord | "", fill?, tint?: 0..1, insets?: n|[t,l,b,r]|{top?, left?, bottom?, right?} (0..1000 pt), vj?: top|center|bottom|justify, firstBaseline?, firstBaselineMin?, stroke?: {weight?, color?, tint?, type?, gapColor?, gapTint?}, strokes?: {top?, left?, bottom?, right?} (each a stroke as stroke, over the default edge, or null to leave that edge out of the style; a dropped edge of a uniform stroke keeps the other three), paragraphStyle?} → {name} — null removes an attribute (an inset side included); cells using the style follow (a rename or shortcut alone leaves their overrides); [None] can't be edited
```

### `style.cell.redefine`

**Redefine Cell Style**

```text
{story?, table?, rows?: [a,b] | row?, cols?: [a,b] | col?} → {name, attrs: [attribute names]} — the style of the first target cell takes that cell's values for the attributes it sets and the cell overrides (the paragraph style only when all the cell's paragraphs share one); cells using it or a style based on it take those attributes and keep their own others
```

### `style.character.apply`

**Apply Character Style**

```text
{name, clearOverrides?: bool} — with a text selection or frames, applies the style; with only a caret, no edit is made: the style is kept for the next typed text
```

### `style.character.create`

**New Character Style…**

```text
{name, basedOn?: style | "[None]", chars?: {character attributes, as type.char names them: fontFamily, fontStyle, size, leading, tracking, fill, …}, fromSelection?: bool (default false), shortcut?: chord text such as "Cmd+Alt+1" (Cmd is Ctrl off macOS; needs Cmd or Ctrl, or a function key; a chord that edits text, such as Ctrl+K or Cmd+Left, is refused; a key the keymap can't read is refused, and so is a chord another style holds, Cmd and Ctrl counting as one; a chord the app uses runs the app's command, not the style: Cmd+Alt+Shift+1 to 7 show plates in Separations Preview; "" clears)} — if true, capture the first selected character's style/local overrides (caret: typing format), then overlay chars (null unsets); only explicit fill names are validated; paragraph formatting stays inherited; no text target: chars only → {name} (made unique)
```

### `style.character.delete`

**Delete Character Style**

```text
{name, replaceWith?, preserveFormatting?: bool (default true; applies with [None]: the text and the styles based on it keep their look)} → null, or {warnings: [text], lostLook} (as style.delete gives them) naming the drop cap, nested, nested line, GREP, bullet and number settings, the footnote reference style and custom marks, the tables of contents and the linked files that named it and take [None] as it is
```

### `style.character.edit`

**Character Style Options…**

```text
{name, rename?, basedOn?: style | "[None]" | null, chars?: {character attribute (as type.char names them: fontFamily, fontStyle, size, …): value | null (no longer set)}, shortcut?: chord text such as "Cmd+Alt+1" (Cmd is Ctrl off macOS; needs Cmd or Ctrl, or a function key; a chord that edits text, such as Ctrl+K or Cmd+Left, is refused; a key the keymap can't read is refused, and so is a chord another style holds, Cmd and Ctrl counting as one; a chord the app uses runs the app's command, not the style: Cmd+Alt+Shift+1 to 7 show plates in Separations Preview; "" clears)} — renaming updates every use
```

### `style.character.redefine`

**Redefine Character Style**

```text
{name?} — incorporate the first selected character's local formatting into its character style without capturing paragraph attributes; one undo step
```

### `style.compositeFont.list`

**List Composite Fonts**

```text
{} → composite font definitions
```

### `style.compositeFont.set`

**Set Composite Font**

```text
{name, entries: [{name?, characters?, family, style?, relativeSize?, horizontalScale?, verticalScale?, baselineShift?, scaleOption?}]} — replaces a composite font definition; empty characters selects the base entry
```

### `style.copyToGroup`

**Copy To Group**

```text
{kind, names?: [style], groups?: [group], group: path ("" the root)} — copies have no link to the originals; a copied group arrives as a subgroup keeping its name; based-on and next style between styles copied together point at the copies; taken names get " 2"; all or nothing → {copied: {old: new}, groups: {old: new}}
```

### `style.delete`

**Delete Style**

```text
{kind, name? | names?: [style], replaceWith?: a style (default [Basic Paragraph] for paragraph, [Basic Table] for table, else [None]), preserveFormatting?: bool (default true; with [No Paragraph Style] / [None] / [Basic Table] as replacement, text keeps its look as local formatting, the text styles based on a deleted one keep theirs, and cells and tables keep the style's settings; false is refused for object styles)} — all or nothing; built-ins can't be deleted; a deleted style can't replace another → {deleted: [names], replacedWith: {name: replacement}, warnings?: [text], lostLook?: [{style, replacedWith, paragraphStyles: [names], paragraphSettings: count, footnoteReference: bool, footnoteMarks: bool, toc: bool, endnotes: bool, linkedFiles: bool}]} (what Preserve Formatting couldn't keep: the settings that hold only a deleted style's name, and text that is rebuilt from them: a table of contents on its next update, the endnotes at once, a linked file on Update Link; warnings in English, lostLook as data)
```

### `style.duplicate`

**Duplicate Style**

```text
{kind, name? | names?: [style] | group?, to?: the copy's name or the group copy's path (default "<leaf> copy" beside the original, made unique; a missing group in it is created; not with names)} — [No Paragraph Style] and paragraph/character/object [None] can't be duplicated; a copy keeps the based-on, has no shortcut, takes the Export Tagging → {name} | {names: {old: new}} | {group, names: {old: new}}
```

### `style.exportTag`

**Export Tagging**

```text
{style, character?: bool, tag?: p|h1…h6|blockquote|pre|li|… (span|em|strong|code|sup|sub… for characters; "" = automatic), class?, split?: bool (paragraphs: Split Document, EPUB only)} → the tagging
```

### `style.group`

**Move to Group**

```text
{kind?: paragraph|character|object|cell|table (default paragraph), names?: [style names], groups?: [group paths] (each moves with its styles and subgroups), group: "Heads" | "Heads/Display" | "" (out of any group; one leading or trailing "/" is dropped), before?: a style in the target group (the moved styles go just before it in the list)} — styles are named Group/Name; every use is renamed; a leaf name taken in the target gets " 2"; a group the styles leave stays, empty; built-in styles can't be grouped; one bad name refuses the whole call → {renamed: {old: new}}
```

### `style.group.create`

**New Style Group**

```text
{kind: paragraph|character|object|cell|table, name?: group name (default the first free "Style Group N"), parent?: group path ("" the root), names?: [style names] (moved into the new group)} → {group, renamed: {old: new}}
```

### `style.group.delete`

**Delete Style Group**

```text
{kind, group, replaceWith?, replace?: {style: replacement}, preserveFormatting?: bool, preserve?: {style: bool}} — deletes every style in the group and its subgroups, each as style.delete does (replace[name], else replaceWith, else the default; preserve[name], else preserveFormatting), and every stored group under it; a replacement inside the group is refused → {deleted, replacedWith, warnings?, lostLook?}
```

### `style.group.rename`

**Rename Style Group**

```text
{kind: paragraph|character|object|cell|table, group: path, to: the new last level} — every style and stored group under it is renamed → {group: new path, renamed: {old: new}}
```

### `style.list`

**List Styles**

```text
{} → {paragraph, character, object, cell, table: style names; shortcuts: {paragraph, character, cell, table: {style name: chord}}, defaultTable: the table style new tables take; groups: {paragraph, character, object, cell, table: [group paths in tree order]}; defaults: {paragraph, character}: the styles new text takes}
```

### `style.load`

**Load Styles…**

```text
{path | base64, name?: the file's name (`.idml` reads IDML), paragraph?: [name], character?: [name], object?: [name], cell?: [name], table?: [name], conflicts?: redefine|useExisting|autoRename, conflictsFor?: {kind: {name: redefine|useExisting|autoRename}}} — styles of another document (.designcraft or .idml): the named ones of each kind (`[]`: none); without a list, every paragraph and character style and no object, cell or table style. The styles, swatches, stroke styles, lists, composite fonts and mojikumi tables they name come along where this document has none: a table style brings its based-on chain and the cell styles of its regions, a cell style its based-on chain and its paragraph style, an object style its based-on chain, its paragraph style, the swatches of its fill, stroke and effects, and its stroke's stroke style. A loaded style keeps its group (`Group/Name`), and a group this document lacks is made; groups nested deeper than 32 levels are cut at that depth. A style this document defines differently under the same name takes the loaded definition (redefine, the default: the cells, tables and items using a redefined cell, table or object style take it and keep their overrides), stays as it is (useExisting), or the loaded one gets a new name in its group (autoRename; the loaded styles that name it follow). `conflicts` decides for every such style, `conflictsFor` for the ones it names → {paragraph: {added, replaced, renamed: {name: new name}}, character: {…}, object: {…}, cell: {…}, table: {…}, swatches: [name], strokeStyles?: [the stroke styles that came], warnings?: [what the import of an .idml file could not keep of the paragraph styles loaded, such as a bullet glyph of a font that is not available], shortcutsDropped?: [a loaded style's shortcut that was not kept, with the reason: another style holds the chord, or it is not one a style may hold]} — a shortcut isn't part of a style's definition: a style that differs only by it is the same, and a replaced style whose loaded copy has no shortcut keeps its own
```

### `style.load.list`

**List Styles in File**

```text
{path | base64, name?, describe?: bool} → {paragraph: [{name, conflict, incoming?, existing?}], character: […], object: […], cell: […], table: […]} — the styles `style.load` can bring; `conflict`: this document defines a style of that name differently (shortcuts aside). With `describe`, a conflicting row lists every attribute the file's style (`incoming`) and this document's (`existing`) set, as [{key, value}] with dotted keys
```

### `style.object.apply`

**Apply Object Style**

```text
{name, ids?} — sets the style's fill, stroke, corners, effects and text frame General options on the items, and its paragraph styles on their text; records nothing when the items already have them
```

### `style.object.clearOverrides`

**Clear Object Style Overrides**

```text
{ids?} — each item takes its object style's fill, stroke, effects and text frame options again, and a text frame's story its paragraph style → {changed}
```

### `style.object.create`

**New Object Style…**

```text
{name, fromSelection?: true (fill, stroke, corners, effects and text frame options of the first selected item), fill?: swatch | {swatch?, tint?}, stroke?: {swatch?, weight?, tint?, type?, …} (swatches must exist; tint and gapTint 0–1; unknown fill, stroke and stroke type keys are refused), corners?: {shape?, size?} | {corners: [{shape, size}] ×4}, paragraphStyle?: a paragraph style (null: none; the text of a frame the style is applied to takes it), applyNextStyle?: bool (each paragraph after the first takes the Next Style of the one before), textFrame?: {columns? (1–40), columnsKind?, gutter?, columnWidth?, balanceColumns?, inset?: [top, left, bottom, right] | one number for all four, verticalJustification?: top|center|bottom|justify, vjParagraphSpacingLimit?, ignoreWrap?} | null (Text Frame General Options, named as `document.inspect` names text frame options; lengths 0–15552 pt; other keys are refused; a frame keeps its baseline, auto-size and column rule settings; null: the style sets none), effects?: {dropShadow?, feather?, innerShadow?, outerGlow?, innerGlow?, bevel?, satin?, gradientFeather?, directionalFeather?}, dropShadow?: {on?, color?, opacity? (0–1), angle?, globalLight?, distance?, size?, spread?}, feather?: width, innerShadow?, outerGlow?, innerGlow?, bevel?, satin?, gradientFeather?, directionalFeather?} → {name} (made unique)
```

### `style.object.delete`

**Delete Object Style…**

```text
{name, replaceWith?: an object style (default [None]: items keep their look and have no style; otherwise they take the style's settings), preserveFormatting?: true (false is not available yet)} — built-in styles (names in [brackets]) can't be deleted; styles based on it take its own base style; a default frame style naming it falls back to the replacement (or the built-in default for [None]) → {name, replacedWith, restyled}
```

### `style.object.duplicate`

**Duplicate Object Style**

```text
{name, to?: the copy's name (default "<name> copy", made unique; not a [built-in] name)} — [None] can't be duplicated → {name}
```

### `style.object.edit`

**Object Style Options…**

```text
{name, rename?: new name (every use follows), fill?: swatch | {swatch?, tint?} | null, stroke?: {swatch?, weight?, tint?, type?, …} | null (swatches must exist; tint and gapTint 0–1; unknown fill, stroke and stroke type keys are refused), corners?: {shape?: none|rounded|inverseRounded|inset|bevel|fancy, size?} | {corners: [{shape, size}] ×4} | null (null: the style no longer sets it; items keep theirs), paragraphStyle?: a paragraph style (null: none; the text of a frame the style is applied to takes it), applyNextStyle?: bool (each paragraph after the first takes the Next Style of the one before), textFrame?: {columns? (1–40), columnsKind?, gutter?, columnWidth?, balanceColumns?, inset?: [top, left, bottom, right] | one number for all four, verticalJustification?: top|center|bottom|justify, vjParagraphSpacingLimit?, ignoreWrap?} | null (Text Frame General Options, named as `document.inspect` names text frame options; lengths 0–15552 pt; other keys are refused; a frame keeps its baseline, auto-size and column rule settings; null: the style sets none), effects?: {…} | null (the style no longer sets effects), dropShadow?, feather?, innerShadow?, outerGlow?, innerGlow?, bevel?, satin?, gradientFeather?, directionalFeather?} — effect objects merge field by field into the style's effects (fields as in `document.inspect` item effects); values that aren't finite numbers are refused, the others clamped (opacities 0–1, sizes and distances ≥ 0); items using the style whose effects (fill, stroke, corners) match the style's (an item's defaults, when the style set none) take the new ones, items with their own keep them; the text of frames still in the old paragraph styles takes the new ones → {name, updated, restyled}
```

### `style.paragraph.apply`

**Apply Paragraph Style**

```text
{name, clearOverrides?: bool}
```

### `style.paragraph.create`

**New Paragraph Style…**

```text
{name, basedOn?, nextStyle?, para?: {paragraph attributes, as type.para names them: align, leftIndent, firstLineIndent, spaceBefore, spaceAfter, ignoreOpticalMargin, …; startAt?: null = continue numbering; grepStyles?: [{style, pattern}]: a pattern that can't compile is an error}, chars?: {character attributes, as type.char names them: fontFamily, fontStyle, size, leading, tracking, fill, …}, fromSelection?: bool, shortcut?: chord text such as "Cmd+Alt+1" (Cmd is Ctrl off macOS; needs Cmd or Ctrl, or a function key; a chord that edits text, such as Ctrl+K or Cmd+Left, is refused; a key the keymap can't read is refused, and so is a chord another style holds, Cmd and Ctrl counting as one; a chord the app uses runs the app's command, not the style: Cmd+Alt+Shift+1 to 7 show plates in Separations Preview; "" clears)}
```

### `style.paragraph.delete`

**Delete Paragraph Style**

```text
{name, replaceWith?, preserveFormatting?: bool (default true; applies with [No Paragraph Style]: the text keeps its look as local formatting, and the styles based on it keep theirs)} → null, or {warnings: [text], lostLook} (as style.delete gives them) when a table of contents, the endnotes or a linked file take their look from it
```

### `style.paragraph.edit`

**Paragraph Style Options…**

```text
{name, rename?, basedOn?, nextStyle?: style | null ([Same style]), resetToBase?: bool (Reset To Base: the style sets nothing of its own; `para`/`chars` then apply over its Based On), para?: {paragraph attributes, as type.para names them: align, leftIndent, spaceBefore, ignoreOpticalMargin, …; ruleAbove?/ruleBelow?: only the named rule fields change; startAt?: null = continue numbering; kinsoku?: set | null (default rules); a grepStyles pattern that can't compile is an error}, chars?: {character attributes, as type.char names them: fontFamily, fontStyle, size, leading, tracking, fill, …}, shortcut?: chord text such as "Cmd+Alt+1" (Cmd is Ctrl off macOS; needs Cmd or Ctrl, or a function key; a chord that edits text, such as Ctrl+K or Cmd+Left, is refused; a key the keymap can't read is refused, and so is a chord another style holds, Cmd and Ctrl counting as one; a chord the app uses runs the app's command, not the style: Cmd+Alt+Shift+1 to 7 show plates in Separations Preview; "" clears)}
```

### `style.paragraph.redefine`

**Redefine Paragraph Style**

```text
{name?} — incorporate the first selected paragraph/character's local formatting into its paragraph style; retain character styles; one undo step
```

### `style.save`

**Save Styles…**

```text
{path?, kinds?: [kind] (default all five), names?: {kind: [name]} (the kinds it names save only those styles, with the kind's built-ins; a kind not in `kinds` is refused)} — a .designcraft file with one empty page holding the chosen styles and everything they need, as Load Styles brings it: based-on chains, next styles, the character styles paragraph styles name, region cell styles, the paragraph styles of cell and object styles, swatches, numbered lists, composite fonts, mojikumi tables, export tags and their groups; `style.load` reads it → {path, styles: how many styles of those kinds it holds} or {base64}
```

### `style.setDefault`

**Set Default Style**

```text
{kind: paragraph|character, name} — the default style for new text, as `style.list` reports it (the character default is stored and listed, but new text doesn't take it yet); [No Paragraph Style] is refused → {name}
```

### `style.sort`

**Sort By Name**

```text
{kind: paragraph|character|object|cell|table} — orders the list by name, case-insensitive (ties by byte order); built-in styles ([…]) stay first in their order, then ungrouped styles, then each group's styles among themselves; nothing changes when already sorted → {order: [names]}
```

### `style.table.apply`

**Apply Table Style**

```text
{name, clearOverrides?: bool, clearCellStyles?: bool, story?, table?, rows?: [a,b] | row?, cols?: [a,b] | col?} — clearOverrides clears the table's and cells' own values of the options and attributes the old or new styles define (they take the new styles' values, or a new table's or cell's where they leave one open); clearCellStyles drops directly applied cell styles
```

### `style.table.breakLink`

**Break Link to Style**

```text
{story?, table?} → {} — the target table keeps its look and takes [No table style], so edits of its old style no longer reach it; error when it already has none
```

### `style.table.clearOverrides`

**Clear Overrides**

```text
{story?, table?} → {changed: bool} — the target table takes its style's values for every option the style defines; cells are not touched; nothing to clear leaves no undo step
```

### `style.table.create`

**New Table Style…**

```text
{name (trimmed; not empty and not in brackets as built-in styles are), basedOn?: table style name, header?, body?, footer?, leftColumn?, rightColumn?: cell style names, border?: {weight?, color?, tint?, type?, gapColor?, gapTint?}, borders?: {top?, left?, bottom?, right?} (each a stroke as border, over the default edge, or null to leave that edge out of the style), altRows?, altCols?: {first, firstColor, firstTint?, next, nextColor, nextTint?, skipFirst?, skipLast?} (tints clamp to 0..1), rowStrokes?, columnStrokes?: {first, next, firstStroke?, nextStroke?: {weight?, color?, tint?, type?, gapColor?, gapTint?}, skipFirst?, skipLast?}, spaceBefore?, spaceAfter?: pt (clamped to -1000..1000), shortcut?: chord text such as "Cmd+Alt+1" (a chord another style holds is refused; "" clears), fromSelection?: bool (the style starts from the target table's borders, fills, strokes and spacing), story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target table; default: the selection)} → {name} — null for border, altRows, altCols, rowStrokes, columnStrokes, spaceBefore, spaceAfter or a region leaves it out of the style
```

### `style.table.delete`

**Delete Table Style**

```text
{name, replaceWith?: table style (default [Basic Table], which keeps the tables' look), preserveFormatting?: bool (default true; read only with [Basic Table]: false returns the options the style set and a table did not override to a new table's values, and strips the region cell styles it gave cells the same way)} — its tables and the styles based on it take the replacement; the styles based on it, and a replacement based on it, keep their look: each holds what it inherited and a new table's values for what its new parent adds, and the tables on them stay as they are → null, or {warnings: [text], lostLook} (as style.delete gives them) when a linked spreadsheet's table takes its look from it
```

### `style.table.duplicate`

**Duplicate Table Style**

```text
{name, to?: name of the copy (default "<name> copy"; made unique)} → {name}
```

### `style.table.edit`

**Table Style Options…**

```text
{name, rename?: new name (every use follows), basedOn?: a table style that doesn't descend from this one, header?, body?, footer?, leftColumn?, rightColumn?: cell style names, headerSameAsBody?, footerSameAsBody?, leftColumnSameAsBody?, rightColumnSameAsBody?: bool (the region takes the body's cell style), border?: {weight?, color?, tint?, type?, gapColor?, gapTint?}, borders?: {top?, left?, bottom?, right?} (each a stroke as border, over the default edge, or null to leave that edge out of the style), altRows?, altCols?: {first, firstColor, firstTint?, next, nextColor, nextTint?, skipFirst?, skipLast?} (tints clamp to 0..1), rowStrokes?, columnStrokes?: {first, next, firstStroke?, nextStroke?: {weight?, color?, tint?, type?, gapColor?, gapTint?}, skipFirst?, skipLast?}, spaceBefore?, spaceAfter?: pt (clamped to -1000..1000), shortcut?: chord text such as "Cmd+Alt+1" (a chord another style holds is refused; "" clears)} → {name} — null removes an attribute from the style; tables using the style follow (a rename or shortcut alone leaves their overrides)
```

### `style.table.redefine`

**Redefine Table Style**

```text
{story?, table?} → {name, attrs: [attribute names]} — the target table's style ([Basic Table] for a table with none) takes the table's values for the options it sets and the table overrides; tables using it or a style based on it take those options and keep their cells and other options
```

### `style.table.setDefault`

**Set Default Table Style**

```text
{name: a table style ([Basic Table] resets)} → {name} — the style table.insert and table.convertFromText apply when they name none
```

## swatch

### `swatch.addColorTheme`

**Color Theme…**

```text
{colors: [one to five RGB hex colours], name?: group name} → {name, swatches} — adds the previewed palette as one undoable swatch group
```

### `swatch.addToSwatches`

**Add to Swatches**

```text
{swatch?: name (default: the selection's fill), target?: fill|stroke, name?: new name} — makes an unnamed colour a swatch
```

### `swatch.addUnnamed`

**Add Unnamed Colors**

```text
{} — every unnamed colour used becomes a swatch
```

### `swatch.create`

**New Color Swatch…**

```text
{name?, color: "#rrggbb"|{c,m,y,k}(0..100)|[r,g,b](0..255)|{model: rgb|cmyk|gray, …}(0..1), spot?: bool} | {name? ("New Gradient Swatch"), gradient: {kind?: linear|radial, stops: [{location: 0–100, swatch?: a colour swatch's name | color?, opacity?: 0–100, midpoint?: 13–87}]}} → {name}
```

### `swatch.delete`

**Delete Swatch**

```text
{name?: string, names?: [string]} — exactly one of them → {deleted}; unknown names are skipped, special swatches refuse; a deleted spot swatch's ink settings go with it
```

### `swatch.load`

**Load Swatches…**

```text
{path?|base64?, replace?: bool} — colour swatches from a swatch exchange (.ase) file; a name the file repeats gets a number ("Red 2") and an unnamed color is named by its value; names already in the document are kept unless `replace` → {added, replaced}
```

### `swatch.moveToGroup`

**Move to Color Group**

```text
{swatches: [names], group: name | null (top level)}
```

### `swatch.new`

**New Swatch**

```text
{swatch?: name, target?: fill|stroke} → {name} — the Swatches panel's New Swatch: `swatch` (default: the selection's fill or stroke) as a new swatch. An unnamed colour or gradient becomes a named one (a gradient: "New Gradient Swatch"), still applied; a named swatch is duplicated ("… copy"); with nothing selected and no `swatch`, a new colour swatch
```

### `swatch.newColorGroup`

**New Color Group**

```text
{name?, swatches?: [names]} — a Swatches panel folder (the swatches move into it) → {name}
```

### `swatch.options`

**Swatch Options…**

```text
{name, to?: new name, nameWithValue?: bool, color?: "#rrggbb"|{c,m,y,k}(0..100)|[r,g,b]|{gray}(0..100), spot?: bool, tint?: 0–1 (tint swatches), base?: colour swatch (tint swatches)} → {name} — every use follows a rename; [None], [Registration], [Black] and [Paper] keep their names
```

### `swatch.renameColorGroup`

**Color Group Options**

```text
{name, to}
```

### `swatch.save`

**Save Swatches for Exchange…**

```text
{path?, names?: [swatch names] (default: all colour swatches)} → {base64} or writes `path` (.ase)
```

### `swatch.ungroupColorGroup`

**Ungroup Color Group**

```text
{name} — its swatches go back to the top level
```

## table

### `table.clearCells`

**Clear Cells**

```text
{story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selected cells, else the caret's cell, else the table at the caret)} → {cleared: n}: empties each target cell's text, keeping its formatting, and turns graphic cells into empty text cells; rows and columns stay
```

### `table.convertColumnsToHeader`

**To Header Columns** · menu: Table › Convert Rows

```text
{story?, table?, cols?: [a, b] | col?, rows?: [a, b] | row? (the target cells; default: the selection)} → {headerColumns, side} — the target columns, at the left or right edge of the table or next to its header columns
```

### `table.convertFromText`

**Convert Text to Table** · menu: Table

```text
{columnSeparator?: tab|comma|paragraph|text (tab), rowSeparator?: paragraph|tab|comma|text (paragraph), columns?: number of columns when both separators are the same (1, at most 200), tableStyle?: name | null ([Basic Table]; absent: the default table style), width?: table width (default: the column)} — the selected paragraphs become a table, as InDesign's Convert Text to Table; the words tab, comma and paragraph name those separators, any other text is the separator itself → {table, rows, warnings?: [text] when the table doesn't show}
```

### `table.convertRowsToBody`

**To Body** · menu: Table › Convert Rows

```text
{story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)} — the target header rows next to the body, footer rows next to it, or both
```

### `table.convertRowsToFooter`

**To Footer** · menu: Table › Convert Rows

```text
{story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)} — the target rows, at the bottom of the table or right before its footer rows
```

### `table.convertRowsToHeader`

**To Header** · menu: Table › Convert Rows

```text
{story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)} — the target rows, at the top of the table or right after its header rows
```

### `table.convertToText`

**Convert Table to Text** · menu: Table

```text
{columnSeparator?: tab|comma|paragraph|text (tab), rowSeparator?: paragraph|tab|comma|text (paragraph), story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)} — the table becomes its cells' text, as InDesign's Convert Table to Text
```

### `table.delete`

**Delete Table** · menu: Table › Delete

```text
{story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)}
```

### `table.deleteColumn`

**Delete Column** · menu: Table › Delete

```text
{story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)} — the columns of the target cells
```

### `table.deleteRow`

**Delete Row** · menu: Table › Delete

```text
{story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)} — the rows of the target cells
```

### `table.distributeColumns`

**Distribute Columns Evenly** · menu: Table

```text
{story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)}
```

### `table.distributeRows`

**Distribute Rows Evenly** · menu: Table

```text
{story?, table?, rows?: [a,b] | row?, cols?: [a,b] | col?} — equal fixed heights preserving the selected rows' composed total height; may overset cell text; unmerge row-spanning cells first
```

### `table.dragTracks`

**Add or Remove Rows or Columns**

```text
{story?, table?, frame?, axis: column|row, index, delta} — the Alt-drag of the border after column/row `index` (logical columns) by `delta` points, toward the end or bottom positive. A delta of 3 or more adds one column/row of that size after `index` (a row keeps its mode); 1.5 times the track or more adds round(delta ÷ size) copies of it. A negative delta on the end or bottom edge removes the trailing columns/rows whose middle lies past the moved edge; one column and one body row stay, header rows are never removed. New tracks are formatted like `index`. Refuses a locked `frame` → {added: n} | {removed: n}
```

### `table.dropCells`

**Drag Rows or Columns**

```text
{frame, from: [x, y], to: [x, y], copy?: bool (false)} — selected whole rows (or columns) dragged from `from` move to the row (column) at `to`, or with `copy` their copies go before it (when it comes before them) or after it → {moved, to} | {copied, to}; otherwise a text drag
```

### `table.extendSelection`

**Extend Cell Selection**

```text
{dir: left|right|up|down} → {range}: moves the selected range's corner opposite the anchor cell one cell that way (with no cells selected, starts from the current cell)
```

### `table.get`

**Get Table**

```text
{story?, table?, rows?: [a,b] | row?, cols?: [a,b] | col?, cells?: bool (false leaves out the cells)} → rows, columns, headerRows, footerRows, bodyRows, headerColumns, headerColumnsSide, cells (text, spans, fill, style, direct: true when `style` was applied to the cell itself and not given by its table style, unlinked: true when the cell's link to its styles is broken, tables: ids of the tables anchored in the cell), options, caption: {position, paragraphs: [{index, text}]}, parent ({table, row, col} of the cell holding a nested table, else null), oversetCells: [[row, col], …] (owner cells whose contents don't fit, from the composed table). Supplied `story` and `table` values must be nonnegative integer IDs. When a table ID occurs in multiple stories, supply `story` with `table`.
```

### `table.getCellDiagonal`

**Get Cell Diagonal Lines**

```text
{story?, table?, rows?, cols?} → {lines, weight, color, tint, type, gapColor, gapTint, overprint, gapOverprint, inFront} of the target cells' diagonal lines (a value that differs between them is null), with story, table, rows: [a, b] and cols: [a, b] naming the target cells
```

### `table.getCellOptions`

**Get Cell Options**

```text
{story?, table?, rows?, cols?} → {insets: [t,l,b,r], graphicInsets: [t,l,b,r] (a graphic cell's content-box insets: the text insets where none are set), vj, paragraphSpacingLimit, firstBaseline, firstBaselineMin, rotation, clipText, clipGraphic, fill, fillTint, fillOverprint, graphicCells: count, rowHeight, rowMode, maxHeight, keepWithNext, start, columnWidth, overset: count of target cells that are overset} of the target cells, their rows and their columns (a value that differs between them is null, each inset side on its own), with story, table, rows: [a, b] and cols: [a, b] naming the target cells
```

### `table.getCellStroke`

**Get Cell Stroke**

```text
{story?, table?, rows?, cols?, edges?} → {weight, color, tint, type, gapColor, gapTint, overprint, gapOverprint, fill, fillTint, edges: count} of the chosen edges of the target cells; a value that differs between them is null
```

### `table.goToRow`

**Go to Row…** · menu: Table

```text
{row: number (from 1, counted within the section), section?: header|body|footer (default: body), story?, table?}: selects the row → {story, table, range, page: the document page showing the row (from 1), spread: {kind: doc|parent, index} of the spread showing it, rowBounds: [x0, y0, x1, y1] of the row on that spread; each null when the row is overset, and page on a parent spread}
```

### `table.insert`

**Create Table**

```text
{rows?: body rows (4, at most 500), cols? | columns? (4, at most 200), headerRows? (0), footerRows? (0, each at most 100), headerColumns? (0 to columns - 1), headerColumnsSide?: left|right, tableStyle?: name | null ([Basic Table]; absent: the default table style), width? (default: the text column less the paragraph's indents), direction?: leftToRight|rightToLeft (default: the direction of the paragraph at the insertion point), rect?: [x0, y0, x1, y1] in spread coordinates, spread? (0)} — at the text insertion point, styled in the same step; in a table cell the table nests in that cell (at most 8 deep); with `rect`, in a new text frame that the table fills (no insertion point needed, `width` ignored, the result adds `frame`) → {story, table, parent: {table, row, col} | null, warnings?: [text] when the table doesn't show}
```

### `table.insertColumn`

**Insert Column** · shortcut: `Cmd+Alt+9`

```text
{where?: left|right, count? (1; a whole number from 1 to 1000, the column limit), width?, story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)}
```

### `table.insertColumnLeft`

**Insert Column Left** · menu: Table › Insert

```text
{count? (1; a whole number from 1 to 1000, the column limit), width?, story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)}
```

### `table.insertColumnRight`

**Insert Column Right** · menu: Table › Insert

```text
{count? (1; a whole number from 1 to 1000, the column limit), width?, story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)}
```

### `table.insertRow`

**Insert Row** · shortcut: `Cmd+9`

```text
{where?: above|below, count? (1; a whole number from 1 to 10000, the row limit), story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)}
```

### `table.insertRowAbove`

**Insert Row Above** · menu: Table › Insert

```text
{count? (1; a whole number from 1 to 10000, the row limit), story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)}
```

### `table.insertRowBelow`

**Insert Row Below** · menu: Table › Insert

```text
{count? (1; a whole number from 1 to 10000, the row limit), story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)}
```

### `table.layout`

**Get Table Layout**

```text
{story?, table?} → rows: [{row, kind: header|body|footer, repeated (a repeated header or footer copy), frame, page (document page, from 0; null on a parent page), column (text column in the frame), rect}] in story order; cells: [{row, col, rowSpan, colSpan, repeated, frame, page, rect, overset (the text doesn't fit), clipped (a graphic reaches past the cell's inset box), fill: {color, tint} | null, edges: {top, left, bottom, right}}]; overset: indices of the rows not placed. Read from the composition, as drawn: fills after alternating fills, edges after styles, alternating strokes and overrides. A side is null when nothing is drawn on it, one stroke {weight, color, tint, type, gapColor, gapTint}, or else a list of the drawn stretches, each a stroke with its `page` and `rect` (part of the side is drawn, or its neighbours draw different strokes). Each rect is [x, y, w, h] in points on its page (a rotated frame gives the bounding box); `page` and `rect` are null in a frame no spread places (an anchored frame whose host frame doesn't show it).
```

### `table.merge`

**Merge Cells** · menu: Table

```text
{story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)} — merge the target cell range
```

### `table.moveColumn`

**Move Column**

```text
{from?, to, story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)} (0-based; from defaults to the target column)
```

### `table.moveRow`

**Move Row**

```text
{from?, to, story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)} (0-based; from defaults to the target row) — like dragging a row
```

### `table.moveToCell`

**Move to Cell**

```text
{to: firstInRow|lastInRow|firstInColumn|lastInColumn|firstRowInFrame|lastRowInFrame} → {row, col, frame}: puts the caret at the start of that cell of the current row, column or frame (header and footer rows repeated in a frame are not counted)
```

### `table.nextCell`

**Next Cell**

```text
{}
```

### `table.options`

**Table Options**

```text
{direction?: leftToRight|rightToLeft, border?: {weight?, color?, tint?, type?, gapColor?, gapTint?} (each side keeps the properties left out), spaceBefore?, spaceAfter? (-1000 to 1000 pt), bodyRows? (1-500, or up to the current count when larger: added or removed at the end of the body), columns? (1-200, or up to the current count when larger: added or removed at the logical end), headerRows?, footerRows? (0-100: raising adds blank rows at the top or bottom, lowering turns the rows next to the body into body rows), repeatHeader?, repeatFooter? (false: shown once), headerBreak?, footerBreak?: everyColumn|oncePerFrame|oncePerPage, skipFirstHeader?, skipLastFooter?, headerColumns? (0 to columns - 1), headerColumnsSide?: left|right, strokeOrder?: bestJoins|rowsInFront|columnsInFront|legacy, caption?: {paragraphs?: 0-20, position?: before|after, style?: paragraph style name for added paragraphs}, altRows?: {first, firstColor, firstTint, next, nextColor, nextTint, skipFirst, skipLast} | null, altCols?: … | null, rowStrokes?: {first?, next?, firstStroke?: {weight?, type?, color?, tint?, gapColor?, gapTint?}, nextStroke?: {…}, skipFirst?, skipLast?} | null (absent fields keep the current pattern), columnStrokes?: … | null, preserveLocal?: bool | {altRows?, altCols?, rowStrokes?, columnStrokes?, border?: bool} (default true; false clears the cells' own fills and edges where altRows, altCols, rowStrokes, columnStrokes or border, given non-null, govern; the object decides per pattern, a missing key true), story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)}
```

### `table.pasteAfter`

**Paste After** · menu: Table

```text
{story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target; default: the selection)} — the rows or columns copied with Edit › Copy go in after the target's last row or column: as columns onto whole columns, as rows onto whole rows, else as copied → {pasted, kind: rows|columns, turned, warnings?: the shortcuts of incoming styles that were not kept}
```

### `table.pasteBefore`

**Paste Before** · menu: Table

```text
{story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target; default: the selection)} — the rows or columns copied with Edit › Copy go in before the target's first row or column: as columns onto whole columns, as rows onto whole rows, else as copied → {pasted, kind: rows|columns, turned, warnings?: the shortcuts of incoming styles that were not kept}
```

### `table.placeGraphic`

**Convert Cell to Graphic Cell** · menu: Table

```text
{path? | base64?, name?: with base64, embed? (keep the bytes in the document; default: an image from a path links to its file), fit?: proportional|fill|none (default proportional; when every row the cell spans is At Least, proportional and fill scale the image to the cell's width and the row grows to it; in a fixed-height row they fit or fill the cell; none places it at 100 % at the top left), story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)} — an image in the target cell (its text is kept but hidden)
```

### `table.prevCell`

**Previous Cell**

```text
{}
```

### `table.resizeBorder`

**Resize Row or Column**

```text
{story?, table?, frame?, axis: column|row, index, delta? | size?, keepTableSize?: bool} — moves the border after column/row `index` by `delta` (or makes that column/row `size` wide/high); later columns/rows move along. The last index is the table's end/bottom edge. keepTableSize: on an inner border the next column/row gives or takes the change; on the edge all columns/rows scale proportionally. A dragged row becomes At Least. Refuses a locked `frame`
```

### `table.resizeTable`

**Resize Table**

```text
{story?, table?, frame?, width? | dx?, height? | dy?, proportional?: bool} → {width, height} (the stored totals) — scales the whole table: columns to `width` points in all (or by `dx`), rows' laid-out heights to `height` (or by `dy`); give at least one, `dx`/`dy` win over `width`/`height`. proportional: both use the factor further from 1. No column or row goes below 3 pt or above 10000 pt, and a row keeps its height mode. Refuses a table laid out in more than one frame or column, and a locked `frame`
```

### `table.select`

**Select Cells**

```text
{story?, table?, frame?, rows?: [a,b] | row?, cols?: [a,b] | col?, what?: cell|row|column|table|header|body|footer|headerColumns (header, body, footer: all rows of that section; headerColumns: all rows of the header columns)}
```

### `table.selectBodyRows`

**Body Rows** · menu: Table › Select

```text
{story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)}
```

### `table.selectCell`

**Select Cell** · menu: Table › Select · shortcut: `Cmd+/`

```text
{} → {story, table, range}: selects the cell with the caret (a merged cell as one); with several cells selected, the anchor cell
```

### `table.selectColumn`

**Select Column** · menu: Table › Select

```text
{story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)}
```

### `table.selectFooterRows`

**Footer Rows** · menu: Table › Select

```text
{story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)}
```

### `table.selectHeaderColumns`

**Header Columns** · menu: Table › Select

```text
{story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)}
```

### `table.selectHeaderRows`

**Header Rows** · menu: Table › Select

```text
{story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)}
```

### `table.selectRow`

**Select Row** · menu: Table › Select

```text
{story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)}
```

### `table.selectTable`

**Select Table** · menu: Table › Select

```text
{story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)}
```

### `table.setCell`

**Cell Options**

```text
{fill?: swatch, tint?: 0..1, fillOverprint?: bool, insets?: n | [t,l,b,r] | {top?, left?, bottom?, right?} (0..8640; an object sets only the sides it names), graphicInsets?: n | [t,l,b,r] | {top?, left?, bottom?, right?} | null (a graphic cell's content-box insets; null follows insets), clipText?: bool, clipGraphic?: bool (Clip Contents to Cell for text and graphic cells), vj? | verticalJustification?: top|center|bottom|justify, paragraphSpacingLimit?: pt 0..8640, firstBaseline?: ascent|capHeight|leading|xHeight|fixed|emboxHeight, firstBaselineMin?: pt, rotation?: 0|90|180|270 (Cell Options › Text › Rotation, clockwise), text?, stroke?: {weight?, color?: swatch, tint?: 0..1, type?: solid|dashed|dotted|thickThin|thinThick|thinThin|thickThick|thinThickThin|thickThinThick|wavy|hashed | {kind:…}, gapColor?: swatch, gapTint?: 0..1, overprint?: bool, gapOverprint?: bool, edges?: name | [names] (all|outer|inner|top|left|bottom|right|innerHorizontal|innerVertical; default all)}, diagonal?: {lines?: none|topLeft|topRight|crossed (Cell Options › Diagonal Lines: top left to bottom right, top right to bottom left, or both), weight?, color?, tint?, type?, gapColor?, gapTint?, overprint?, gapOverprint? (as stroke), inFront?: bool (true: Diagonal In Front, false: Content In Front)}, rowOptions?: {height?: 0..10000, mode?: atLeast|exactly, maxHeight?: 0..10000, keepWithNext?: bool, start?: anywhere|nextColumn|nextFrame|nextPage|nextOddPage|nextEvenPage (a table in a story's text, not one nested in a cell: there only anywhere)} (the target rows), columnOptions?: {width?: 3..10000} (the target columns), story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)} — top/left/bottom/right are the target range's outer sides, innerHorizontal/innerVertical the lines between its rows/columns; one undo step
```

### `table.setColumnWidth`

**Column Width**

```text
{width, story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)}
```

### `table.setKeepOptions`

**Keep Options**

```text
{start?: anywhere|nextColumn|nextFrame|nextPage|nextOddPage|nextEvenPage, keepWithNext?: bool, story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)} → {rows, changed, skipped (header and footer rows), merged (rows inside cells merged across rows that Start Row skips: they move with the row above), start? (the Start Row set, when it changed a row)} — Start Row and Keep with Next Row of the target body rows; Start Row applies to a table in a story's text, not one nested in a cell (there only anywhere, which clears a stored start)
```

### `table.setRowHeight`

**Row Height**

```text
{height?, mode?: atLeast|exactly, maxHeight?: 0..10000 (the most an At Least row grows to), story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection); at least one of height, mode, maxHeight}
```

### `table.sortRows`

**Sort** · menu: Table

```text
{column?: 0-based (default: the target cell's), descending?: bool, thenBy?: 0-based column (second key for rows the first leaves equal; null: none), thenDescending?: bool, story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)} — sorts the body rows inside the target rows when they are two or more, else all body rows; numbers by value, then text (case-insensitive), then empty cells last → {sorted: n}
```

### `table.splitHorizontally`

**Split Cell Horizontally** · menu: Table

```text
{story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)} — each target cell becomes two, one above the other
```

### `table.splitVertically`

**Split Cell Vertically** · menu: Table

```text
{story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)} — each target cell becomes two, side by side
```

### `table.styleOverrides`

**Table Style Overrides**

```text
{story?, table?, rows?: [a,b] | row?, cols?: [a,b] | col?} → {table: {style, overrides: [table option names]}, cells: {style: name | "(Mixed)", direct: whether `style` was applied to the cells themselves and not given by the table style | "(Mixed)", region: winning region style | null, overrides: [cell attribute names]}} — cell overrides are the union over the target cells; both lists in vocabulary order
```

### `table.textCell`

**Convert Cell to Text Cell** · menu: Table

```text
{story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)} — drop the target cells' graphics
```

### `table.toggleSelection`

**Toggle Text and Cell Selection**

```text
{} — Esc in a table: the insertion point or text in a cell selects that cell; selected cells select the text of the first one; a graphic cell stays selected as a cell
```

### `table.unmerge`

**Unmerge Cells** · menu: Table

```text
{story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)}
```

## text

### `text.delete`

**Delete Text**

```text
{forward?: bool, word?: bool}
```

### `text.deleteSurrounding`

**Delete Surrounding Text**

```text
{before?: int, after?: int, bytes?: bool, commit?: string} — removes the text around the selection (an input method's delete-surrounding), keeps the selection and its direction, and with `commit` types that text over it: one undo step
```

### `text.exitToFrame`

**Select Frame**

```text
{}
```

### `text.extendTo`

**Extend Text Selection**

```text
{frame, point, unit?: word|line|paragraph|story} — moves the selection's focus to the point; with `unit`, after a text.selectAt, the selection grows by whole units from the unit first selected (a drag after a double, triple or quadruple click)
```

### `text.insert`

**Type**

```text
{text, raw?: bool (no typographer's quotes)} — replaces the selected text; a lone break character in a body cell of a table in a story's text sets the row's Start Row instead
```

### `text.move`

**Move Caret**

```text
{dir: left|right|up|down|lineStart|lineEnd|storyStart|storyEnd, extend?, word?}
```

### `text.placeCaret`

**Place Caret**

```text
{frame, point: [x,y] (spread coords)} — converts empty frames to text frames
```

### `text.release`

**Release**

```text
{frame, point, moved: bool, copy?: bool} — ends a press in text: a drag that started in the selected text moves (copy: duplicates) it to the point; a click places the caret
```

### `text.removeFromThread`

**Remove Frame from Thread**

```text
{frame?} — takes `frame` (default: the selected text frame) out of its thread: the frames before and after it join up and keep the text, `frame` stays empty
```

### `text.select`

**Select Text**

```text
{story, anchor, focus} (UTF-8 byte offsets into the story text, as find.find reports them: á or — counts 2 or 3)
```

### `text.selectAt`

**Select Text Unit**

```text
{frame, point, unit: word|line|paragraph|story} — what a double, triple, quadruple or quintuple click selects: the word (or run of spaces) under the point, its line, its paragraph with the paragraph return, or the whole story
```

### `text.selectParagraph`

**Select Paragraph**

```text
{frame, point} — the paragraph under the point, without its paragraph return
```

### `text.selectSentence`

**Select Sentence**

```text
{frame, point} — the sentence under the point
```

### `text.selectStory`

**Select Story**

```text
{frame, point} — all the text of the story under the point, threaded frames included
```

### `text.selectWord`

**Select Word**

```text
{frame, point} — the word (or run of spaces) under the point
```

### `text.thread`

**Thread Text Frames**

```text
{from?, to?, rect?: [x0,y0,x1,y1] (spread coords), spread?, autoflow?: bool} — threads frame `to` right after frame `from` (between `from` and the frame that followed it, if any). `to` is an empty frame or a text frame nothing threads into yet; its text joins the end of the story. Give `rect` in place of `from` or `to` to thread a new text frame made there on `spread`: `{from, rect}` adds it after `from`, `{rect, to}` in front of `to`. autoflow: then thread a frame per column on the pages that follow, adding pages at the end of the document until the story fits. Selects the frame that joined the thread. → {story, from, to, overset, pagesAdded}
```

### `text.unthread`

**Break Thread**

```text
{frame?, side?: after|before} — breaks the thread after (or before) `frame` (default: the selected text frame). The frames from the break on stay threaded to each other but become empty; the text stays in the story, overset if the earlier frames can't hold it
```

## toc

### `toc.entries`

**Table of Contents Entries**

```text
{entries | styles, scope?: "currentDocument"|"entireBook"} → [{level, text, page, document?}] without changing the document
```

### `toc.generate`

**Table of Contents…** · menu: Layout

```text
{style?: saved TOC style to start from (the other params override its settings; `entries`/`styles` may then be left out), entries: [{style, level?: 1 (1-9), entryStyle?: paragraph style of its entries (default "TOC Level n"), pageNumber?: "after"|"before"|"none", separator?: text between entry and number (default a tab), pageNumberStyle?: character style of the page number, separatorStyle?: character style of the separator, sort?: bool (Sort Entries in Alphabetical Order: among their siblings, each with the entries under it)}] | styles: [names] (levels 1, 2, …), title?: "Contents", titleStyle?: paragraph style of the title (default "TOC Title"), pageNumbers?: true, scope?: "currentDocument"|"entireBook" (Book order; bounded stabilization for Generate/Update; one Entire Book table per book), createBookmarks?: bool (generate PDF bookmarks, Current Document only: Entire Book destinations span documents; keeps the setting of the style, else of the table it regenerates, when omitted, which is off for a new table), allowOutside?: bool (Entire Book: may rewrite chapters outside the book's folder, see book.outsideFolder), replace?: true (regenerate in place the table of contents of the same scope made from the same TOC style, or without `style` from no style: the one the selection is in, else the first; false, or no such table, makes a new frame), page?: 1-based page for a new frame (its margins; a new Entire Book table with no `rect` takes that page's empty primary text frame instead), rect?: [x0,y0,x1,y1] (spread coords)} → {story, entries}; an Entire Book table also returns tocs: [{story, entries}], passes, fresh, pendingSave (the TOC document must be saved) and history, and is refused, as book.refreshToc is, when the book file is missing, was changed by another session or can't be compared
```

### `toc.sourceStyles`

**Table of Contents Source Styles**

```text
{scope?: "currentDocument"|"entireBook"} → {styles, bookAvailable, bookError?} the paragraph styles a table of contents can list: those of this document, with bookAvailable and bookError saying whether it is a chapter of the open book; with scope entireBook, those of every chapter in the book instead, or an error (no result) when the document is not a chapter of the open book or a chapter can't be read
```

### `toc.style.delete`

**Delete TOC Style**

```text
{name} — delete a saved TOC style; tables of contents made from it keep their settings and no longer name a style → {name, styles: count}
```

### `toc.style.save`

**Save TOC Style**

```text
{name: 1-256 characters (replaces a saved style of that name), entries | styles, title?: "Contents", titleStyle?, pageNumbers?: true, scope?: "currentDocument"|"entireBook", createBookmarks?: false (Current Document only)} — the settings `toc.generate` takes, saved as a TOC style → {name, styles: count}
```

### `toc.styles`

**TOC Styles**

```text
{} → [{name, title, titleStyle?, entries, pageNumbers, createBookmarks?, scope?, idmlIncludeBookDocuments?}] the saved TOC styles
```

### `toc.update`

**Update Table of Contents** · menu: Layout

```text
{allowOutside?: bool (Entire Book: may rewrite chapters outside the book's folder, see book.outsideFolder)} — regenerate the table of contents the selection is in, else every table of contents (an Entire Book one through bounded Book stabilization, which also returns passes, fresh, pendingSave and history, and is refused, as book.refreshToc is, when the book file is missing, was changed by another session or can't be compared) → {story, entries (of the first), tocs: [{story, entries}]}
```

## tool

### `tool.list`

**List Tools**

```text
{}
```

### `tool.polygonSettings`

**Polygon Settings…**

```text
{sides?: 3–100, starInset?: 0–100 (%)} → the settings new polygons use
```

### `tool.select`

**Select Tool**

```text
{tool: selection|directSelection|type|rectangleFrame|…}
```

## transform

### `transform.again`

**Transform Again** · menu: Object › Transform Again · shortcut: `Cmd+Alt+3`

```text
{individually?: bool, sequence?: bool, ids?} — repeat the last transform (or the whole sequence applied to this selection), on the selection as a whole or on each object about its own centre
```

### `transform.clear`

**Clear Transformations** · menu: Object › Transform

```text
{ids?} — remove rotation, shear and scaling (the object keeps its centre)
```

### `transform.flip`

**Flip** · menu: Object › Transform

```text
{axis: horizontal|vertical, ref?: 0..8 (reference point of the selection bounds, default 4: centre; with one object or group, 4 is the object's own centre, not its bounding box's), ids?}
```

### `transform.info`

**Transform Values**

```text
{ids?} → {scaleX, scaleY (%), rotation, shear (°), content?: the same for a placed graphic} of the first target
```

### `transform.move`

**Move** · menu: Object › Transform

```text
{dx, dy, copy?: bool, ids?, toSpread?, content?: bool (move the placed graphic or pasted-in items inside each frame; the frame stays. Default: whether the selection is content, when neither ids nor copy is given)} → {moved, ids: the objects moved (with copy, the copies)}
```

### `transform.resize`

**Resize**

```text
{from: rect, to: rect, content?: bool (scale content), distribute?: bool (Live Distribute: objects keep their size, their centres spread with the bounds), own?: bool (from and to are in each object's own space, before its rotation: a turned object resizes along its own axes), ids?}
```

### `transform.rotate`

**Rotate** · menu: Object › Transform

```text
{angle (degrees, CCW), ref?: 0..8 (reference point of the selection bounds, default 4: centre; with one object or group, 4 is the object's own centre, not its bounding box's), ids?}
```

### `transform.scale`

**Scale** · menu: Object › Transform

```text
{sx, sy, ids?} (about the selection centre)
```

### `transform.set`

**Transform Panel**

```text
{x?, y? (measured from the rulers' zero point, view.zeroPoint), width?, height?, scaleX? (%), scaleY? (%), rotation? (°), shear? (°), ref?: 0..8, ids?, content?: bool (the placed graphic inside each frame; the frame stays. Default: whether the selection is content, when no ids are given), bounds?: [x0, y0, x1, y1] (content: the graphic's new bounds on the spread, as its handles drag it)} — reference-point based geometry; rotation and shear are absolute (Transformations are Totals decides whether nested objects measure them on the pasteboard)
```

### `transform.shear`

**Shear** · menu: Object › Transform

```text
{angle (degrees), axis?: horizontal|vertical (default horizontal: points slide sideways), ref?: 0..8 (reference point of the selection bounds, default 4: centre; with one object or group, 4 is the object's own centre, not its bounding box's), origin?: [x, y] (spread coords: the point that stays, overriding ref; the Free Transform tool passes the middle of the edge across from the dragged handle, or the selection's centre with Alt held), own?: bool (the axis and origin are in each object's own space, for a turned object; without origin, ref is a point of each object's own box), ids?}
```

## trap

### `trap.assign`

**Assign Trap Preset**

```text
{preset: name, pages?: "all" or a range such as "2-4, 6, 12-" (default "all"), pageNumbering?: section|absolute = section (`section` reads page numbers as the page box shows them, `absolute` as positions)} → {preset, pages: [1-based positions], warnings?}: the pages use that trap preset of the document. `[Default]` takes their assignment away; `[No Trap Preset]` leaves them untrapped. Parent pages have no trap preset
```

### `trap.assignments`

**Trap Assignments**

```text
{} → [{page: 1-based position, label: the page's name, preset: the assigned name, or null, effective: the preset used, trapped: bool, missing?: true (the document has no preset of the assigned name), unreadable?: true (it has one that this version can't read), defaultUnreadable?: true (the page uses `[Default]`, and this version can't read the document's own settings for it, so the built-in ones apply), warning?}], one per document page. A page without an assignment, or whose preset is missing or unreadable, uses `[Default]`
```

### `trap.bookConflicts`

**Trap Preset Conflicts**

```text
{} → [{name, documents: [paths as the book stores them]}]: the trap presets that documents of the open book hold under one name with different settings, with the documents that hold them. `[Default]` counts where documents have their own settings for it. The documents are read from their files, so save them first
```

### `trap.presetDelete`

**Delete Trap Presets**

```text
{names: [string], replacement?: preset name} → {deleted, reassigned: how many pages}: deletes trap presets of the document; pages assigned to them get `replacement`, which a preset in use needs. Nothing is deleted when a name is missing or built-in
```

### `trap.presetDuplicate`

**Duplicate Trap Preset**

```text
{name, newName?} → {name, warnings?}: copies a trap preset in the document, named `<name> copy`, `<name> copy 2`… unless `newName` is given; a copy of a built-in is named `Trap Preset 1`, `Trap Preset 2`…
```

### `trap.presetLoad`

**Load Trap Presets**

```text
{path?|base64?, name? (the file name; a preset file's stem names its preset), onConflict?: rename|replace|skip = rename, dryRun?: bool} → {kind, added, replaced, renamed: [{from, to}], skipped, unchanged, errors: [{name, message}], warnings?}: adds the trap presets a DesignCraft document keeps, or the one in a preset file (.json), to the active document. The built-ins aren't loaded: a document's own `[Default]` is skipped, and a warning says so. IDML trap presets aren't read. A preset of the document that this version can't read is never replaced: the incoming one takes another name, or is left out with `skip`. `dryRun: true` loads nothing and returns {conflicts: [names]}, the names the active document has with other settings
```

### `trap.presetReset`

**Reset Default Trap Preset**

```text
{} → {}: `[Default]` has its built-in settings again in the active document
```

### `trap.presetSave`

**Save Trap Preset**

```text
{name, settings?: {widthDefault?, widthBlack? (pt, 0–100; 0: no such trap), joinStyle?: miter|round|bevel, endStyle?: miter|overlap, placement?: center|choke|spread|neutralDensity, objectsToImages?, imagesToImages?, imagesInternally?, oneBitImages?: bool, step?, blackColor? (%, 1–100), blackDensity? (0.001–10), slidingTrap?, colorReduction? (%, 0–100)}, newName?, basedOn?: preset name (default `[Default]`, or its built-in settings when this version can't read the document's own), replace?: bool = true} → {name, warnings?}: changes the given settings of a trap preset of the document, and its name with `newName`; pages assigned to it follow. A name the document doesn't have makes a preset with the settings of `basedOn`. `[Default]` takes settings of its own in this document but keeps its name; `[No Trap Preset]` can't be changed. `replace: false` refuses a name that exists
```

### `trap.presetUnused`

**Unused Trap Presets**

```text
{} → [names]: the document's trap presets that no page uses; the built-ins are left out
```

### `trap.presets`

**Trap Presets**

```text
{} → [{name, source: builtIn|document, overridden?: true (the document has its own settings for `[Default]`), unreadable?: true (it has some that this version can't read, so `settings` are the built-in ones; trap.presetReset removes them), used: how many pages it is assigned to, summary: [text], settings}]: `[Default]`, `[No Trap Preset]`, then the document's trap presets
```

### `trap.sheet`

**Trap Areas of a Sheet**

```text
{spread: 0-based index} → [{page: 1-based position, rect: [x, y, width, height] (pt, in the spread), preset: the preset used, trapped: bool, missing?: true, unreadable?: true, defaultUnreadable?: true (as in trap.assignments)}]: the parts of the spread's sheet, left to right, that its pages' trap presets govern. Together they cover the pages, the bleed and the slug; two pages meet at the spine
```

### `trap.status`

**Trapping Status**

```text
{} → {engine: none|builtIn (what traps separated output: `none` means trap presets are saved but change no output), presets: how many the active document has of its own, unreadable?: how many more it holds that this version can't read}
```

## type

### `type.align`

**Align**

```text
{align: left|center|right|leftJustified|…|null} (required)
```

### `type.alignCenter`

**Align Center** · shortcut: `Cmd+Shift+C`

```text
{}
```

### `type.alignLeft`

**Align Left** · shortcut: `Cmd+Shift+L`

```text
{}
```

### `type.alignRight`

**Align Right** · shortcut: `Cmd+Shift+R`

```text
{}
```

### `type.allCaps`

**All Caps** · shortcut: `Cmd+Shift+K`

```text
{}
```

### `type.autoTateChuYoko`

**Auto Tate-Chu-Yoko**

```text
{digits?: 0..10 (0 = off), includeRoman?: bool} — in vertical text, set runs of up to `digits` half-width digits (and roman letters) across one em, for the selected paragraphs
```

### `type.bold`

**Bold** · shortcut: `Cmd+Shift+B`

```text
{on?: bool} — the family's bold style, keeping italic (style linking); toggles when `on` is left out
```

### `type.changeCase`

**Change Case** · menu: Type

```text
{case: upper|lower|title|sentence} — the selected text, or the stories of selected frames (formatting kept)
```

### `type.char`

**Character Formatting**

```text
{attrs: {fontFamily?, fontStyle?, size?, leading?: {kind:auto}|{kind:points,value}, tracking?, kerning?, hScale?, vScale?, baselineShift?, fill?, strokeWeight? (pt, 0..800), capitalization?, underline?, …}} → null, or, after a fontFamily or fontStyle change, {warnings} naming each font the text now resolves to that isn't available (still applied; a substitute draws the text)
```

### `type.createOutlines`

**Create Outlines** · menu: Type · shortcut: `Cmd+Shift+O`

```text
{ids?} — text frames become compound paths of their glyphs (one per line and text colour, grouped when several, so Ungroup separates the lines) → {ids}
```

### `type.feature`

**Set OpenType Features**

```text
{features: {tag: true|false, …}} — turns OpenType features on or off across the selected text, keeping each run's other features
```

### `type.fillWithPlaceholder`

**Fill with Placeholder Text** · menu: Type

```text
{frame?, story?}
```

### `type.gridSettings`

**Grid Settings**

```text
{alignment?: none|romanBaseline|emTop|emCenter|emBottom|icfTop|icfBottom, firstLineOnly?: bool, gyoudori?: 0..100 (0 = auto), paragraphGyoudori?: bool} — how the selected paragraphs sit on the baseline grid
```

### `type.italic`

**Italic** · shortcut: `Cmd+Shift+I`

```text
{on?: bool} — the family's italic style, keeping the weight (style linking); toggles when `on` is left out
```

### `type.justify`

**Justify Left** · shortcut: `Cmd+Shift+J`

```text
{}
```

### `type.justifyAll`

**Justify all lines** · shortcut: `Cmd+Shift+F`

```text
{}
```

### `type.kenten`

**Kenten**

```text
{on?: bool, kind?: sesameDot|whiteSesameDot|fisheye|blackCircle|smallBlackCircle|bullseye|blackTriangle|whiteTriangle|whiteCircle|smallWhiteCircle|custom, character?: text (custom kind), font?: family (custom kind), fontStyle?, size?: pt (null: half the text size), distance?: pt, position?: aboveRight|belowLeft, alignment?: center|start, xScale?: %, yScale?: %, fill?: swatch ("": the text's), fillTint?: %, stroke?: swatch, strokeTint?: %, strokeWeight?: pt, overprintFill?: auto|on|off, overprintStroke?: auto|on|off} — emphasis marks beside the selected characters (toggles by default; any setting turns them on)
```

### `type.kernPair`

**Kerning**

```text
{kerning: {kind: metrics|optical|none}|{kind: manual, value: 1/1000 em}|null} — at a caret in text, the pair at the caret (the character before the caret takes it); at the start of a story or paragraph, the next typing; a selection or frames take it like `type.char`
```

### `type.kernStep`

**Kerning/Tracking Step**

```text
{steps?: n (default 1; negative tightens), amount?: 1/1000 em (in place of steps × the document's kerningIncrement)} — with a caret, the manual kerning between the characters at the caret (from the pair's manual value, else 0); with a selection, the tracking of the selected text
```

### `type.leadingStep`

**Leading Step**

```text
{amount?: points (default 2; negative tightens)} — the leading of the selected text, in points; starting from the resolved value (size × the paragraph's Auto Leading percentage) when it was Auto
```

### `type.onPath`

**Type on a Path**

```text
{id: path, text?, start?: distance along the path, flip?, align?: baseline|ascender|descender|center} → {story} — the text cursor goes into it
```

### `type.openType`

**OpenType**

```text
{feature?: dlig|frac|ordn|swsh|titl|calt|zero|ssNN|any tag, on?: bool (default: toggle), figures?: tabularLining|proportionalOldstyle|proportionalLining|tabularOldstyle|default, stylisticSets?: [1–20]} → {features, figures}
```

### `type.openTypeFeatures`

**OpenType Features**

```text
{} → the OpenType features and stylistic sets the selected text's fonts offer, each with its applied and available state (none, some or all of the selection)
```

### `type.para`

**Paragraph Formatting**

```text
{mirrorAlign?: bool (with a direction in attrs that differs from a paragraph's own and no align, the paragraph's alignment mirrors too: left and right swap, and left-justified and right-justified swap), attrs: {align?, leftIndent?, rightIndent?, spaceBefore?, spaceAfter?, sameParaStyleSpacing? (pt, each 0..15552), firstLineIndent?, lastLineIndent? (pt, each -15552..15552), wordSpaceMin?/wordSpaceDesired?/wordSpaceMax? (0..10, 1 = 100%), letterSpaceMin?/…Desired?/…Max? (-1..5), glyphScaleMin?/…Desired?/…Max? (0.5..2) (each row Minimum ≤ Desired ≤ Maximum), autoLeading? (0..5 of the type size), singleWordJustify?: left|center|right|fullyJustified, dropCapLines?, dropCapChars?, dropCapStyle?, dropCapAlignLeft?, dropCapScaleDescenders?, hyphenate?: bool (default true), composer?, opticalMargin?: bool (hang at each character's own size; a story with story.options opticalMargin overrides it), ignoreOpticalMargin?: bool (no hang in the paragraph), tabs?, ruleAbove?/ruleBelow?: {on?, weight?, color?, tint?, columnWidth?, offset?, leftIndent?, rightIndent?} (only the named rule fields change), …}}
```

### `type.pathOptions`

**Type on a Path Options…** · menu: Type › Type on a Path

```text
{id?, start?, end?: distance along the path or null (the path's end), flip?, align?: baseline|ascender|descender|center, delete?: true (Delete Type from Path)} — start and end are the brackets: start ≤ end, both on the path
```

### `type.pickUpFormat`

**Apply Text Attributes (Eyedropper)**

```text
{frame, point} — the Eyedropper with text selected: the character and paragraph formatting (styles and overrides) of the text under the point go to the selected text
```

### `type.romanWordBreak`

**Roman Word Break**

```text
{on?: bool} — roman words in the selected paragraphs may break between any two letters, without a hyphen (toggles by default)
```

### `type.rotateRoman`

**Rotate Roman Characters in Vertical Text**

```text
{on?: bool} — half-width characters stand upright in vertical text, for the selected paragraphs (toggles by default)
```

### `type.ruby`

**Ruby**

```text
{text?, type?: group|perCharacter, alignment?: left|center|right|fullJustify|jis|equalAki|oneAki, position?: aboveRight|belowLeft, xOffset?, yOffset? (pt), font?, fontStyle? ("" = the text's), size? (pt; null = half the text size), xScale?, yScale? (%), openTypePro?: bool, autoTcyDigits?: 0-9, autoTcyIncludeRoman?: bool, autoTcyAutoScale?: bool, overhang?: none|oneRuby|halfRuby|oneChar|halfChar|noLimit, parentSpacing?: noAdjustment|bothSides|aki121|equalAki|fullJustify, autoAlign?: bool, autoScaling?: bool, adjustLeading?: bool, scalingPercent? (%), fill?, stroke? (swatch; "" = the text's), fillTint?, strokeTint? (%; null = the text's), strokeWeight? (pt; null = the text's), overprintFill?, overprintStroke?: auto|on|off} — the reading set over the selected text and how it is placed; empty text removes it. Per-character ruby separates the readings with U+3000
```

### `type.selectionAttrs`

**Selection Attributes**

```text
{mixed?: bool} → resolved character/paragraph attributes at the text selection; `ownChars`: what the text has of its own over its paragraph (its character style's attributes and its overrides, what a character style made from the selection sets); with mixed, paraMixed lists the paragraph attributes that differ across the selected paragraphs; the selection's start as `selectedText` (one line, up to 60 characters); `rightToLeftText`: whether the paragraph at the selection's start (in any selected frame) holds right-to-left (Arabic, Hebrew, …) letters; `storyOptions` {opticalMargin, opticalMarginSize, direction, vertical} of the selected stories (null where they differ)
```

### `type.shatai`

**Shatai**

```text
{magnification?: % (0 = off), angle?: degrees, adjustRotation?: bool, adjustTsume?: bool} — slant the selected characters by compressing them across a direction
```

### `type.sizeDown`

**Decrease Point Size** · shortcut: `Cmd+Shift+,`

```text
{}
```

### `type.sizeUp`

**Increase Point Size** · shortcut: `Cmd+Shift+.`

```text
{}
```

### `type.storyDirection`

**Story Direction**

```text
{vertical: bool} — the stories of the text selection or the selected frames: vertical lines run top to bottom and follow each other right to left, in every frame of the thread
```

### `type.swapFillStroke`

**Swap Text Fill and Stroke**

```text
{} — swap each selected character's resolved fill/stroke and tints; at a caret, swap the next typing's colors
```

### `type.tabs.add`

**Add Tab**

```text
{position (pt from the column's left edge), align?: left|center|right|char, leader? (≤ 8 characters), alignOn? (one character), style?} → {index, tabs} — a stop at the same position is replaced
```

### `type.tabs.change`

**Change Tab**

```text
{index, align?: left|center|right|char, leader?, alignOn?, style?} → {index, tabs}
```

### `type.tabs.clear`

**Clear All Tabs**

```text
{style?} → {tabs}
```

### `type.tabs.get`

**Get Tabs**

```text
{style?} → {tabs, leftIndent, firstLineIndent, rightIndent, width, frame?, column?: [x0,y0,x1,y1] (frame inner space)} — the first selected paragraph's (or the style's) stops and indents, and the width of its text column
```

### `type.tabs.move`

**Move Tab**

```text
{index, position, style?} → {index, tabs}
```

### `type.tabs.remove`

**Delete Tab**

```text
{index, style?} → {tabs}
```

### `type.tabs.repeat`

**Repeat Tab**

```text
{index, width?, style?} → {index, tabs} — repeats the distance from the previous stop (or the left indent) to this one up to the column width less the right indent
```

### `type.tateChuYoko`

**Tate-Chu-Yoko**

```text
{on?: bool} — set the selected text horizontally within one em of a vertical line (toggles by default)
```

### `type.underline`

**Underline** · shortcut: `Cmd+Shift+U`

```text
{}
```

### `type.warichu`

**Warichu**

```text
{on?: bool, lines?: int, size?: number, lineSpacing?: number, align?: auto|left|center|right|justify, charsBeforeBreak?: int, charsAfterBreak?: int} — set the selection as an inline note in smaller lines inside one line height (toggles by default)
```

## variables

### `variables.convertAllToText`

**Convert to Text**

```text
{name} — every instance of the variable in the document becomes plain text of the value it shows on its page (Text Variables › Convert to Text); the variable stays defined
```

### `variables.convertToText`

**Convert Variable to Text** · menu: Type › Text Variables

```text
{} — the variable instances in the selected text become plain text of the value each shows on its page; the variables stay defined
```

### `variables.define`

**Define Text Variable…** · menu: Type › Text Variables

```text
{name, type: custom|lastPageNumber|chapterNumber|fileName|creationDate|modificationDate|outputDate|runningHeader, text? (a string; a number or a boolean is shown as typed, anything else is refused), format?, style?, use?: firstOnPage|lastOnPage, character?, section?, extension?, before?, after?} — creates or replaces by name
```

### `variables.delete`

**Delete Text Variable**

```text
{name} — instances become plain text of their current value
```

### `variables.insert`

**Insert Variable** · menu: Type › Text Variables

```text
{name} — at the text insertion point
```

### `variables.list`

**Text Variables**

```text
{} → [{index, name, type, …, value (page 1)}]
```

## view

### `view.lockColumnGuides`

**Lock Column Guides** · menu: View › Grids & Guides

```text
{on?: bool (default: toggle)} → {locked} — locked column guides can't be dragged; saved with the document (IDML ColumnGuideLocked), on in new documents
```

### `view.lockZeroPoint`

**Lock Zero Point**

```text
{on?: bool (default: toggle)} → {locked} — a locked zero point can't be dragged, moved or reset
```

### `view.zeroPoint`

**Ruler Zero Point**

```text
{at?: [x, y] (points right of and below the ruler origin — document.preferences rulerOrigin: spread|page|spine; kept on the pasteboard), reset?: bool} → {zeroPoint: [x, y], locked}; with neither, reports it. Not an undo step; refused while locked
```

## xml

### `xml.addUntagged`

**Add Untagged Items** · menu: Window › Utilities › Tags

```text
{} — tags untagged text frames Story (a story once) and graphics, groups and objects with alt text Figure, in layout order, after the existing structure → {stories, figures}
```

### `xml.deleteDtd`

**Delete DTD**

```text
{}
```

### `xml.deleteElement`

**Delete Element**

```text
{node: {element} | {item}} — an element that holds others goes and its children take its place; a story or frame is untagged
```

### `xml.deleteTag`

**Delete Tag**

```text
{name} — tagged objects are untagged; structure elements with the tag go, the children of one that holds others taking its place
```

### `xml.loadDtd`

**Load DTD…** · menu: Window › Utilities › Tags

```text
{path | text} — keep the DTD for validation and add a tag for each declared element; the root takes the first element's name unless already named → {elements}
```

### `xml.mapStyle`

**Map Styles to Tags**

```text
{style: paragraph style, tag | null} — that style's paragraphs export as `<tag>` elements and import back with it
```

### `xml.moveElement`

**Move Element**

```text
{node: {element} | {item}, parent?: structure element id | null (the root), index: position among the parent's children once the node is out}
```

### `xml.newElement`

**New Element** · menu: Window › Utilities › Tags

```text
{tag?: string (default Article), parent?: structure element id (default: the root), index?: position among the parent's children (default: the end), wrap?: [{element} | {item}] (these move into it, and it takes the place of the first)} → {element}
```

### `xml.newTag`

**New Tag** · menu: Window › Utilities › Tags

```text
{name, color?: [r, g, b]}
```

### `xml.setAttribute`

**Set Attribute**

```text
{node: {element} | {item}, name, value: string | null (removes it)}
```

### `xml.structure`

**Structure**

```text
{} → {root, elements: [{tag, id, kind, text?}] (tagged frames in structure order, a story once), tree: [{element, tag, role, depth, kind: story|item|element|text, text, frame, attrs: [[name, value]]}] (pre-order)}
```

### `xml.tag`

**Tag Frame**

```text
{tag (made if new; null untags), ids? (default: the selection), element?: structure element id (retag an element that holds others)} — a text frame's tag goes to every frame of its story
```

### `xml.tagText`

**Tag Text**

```text
{tag | null (untag)} — the selected text becomes an inline element
```

### `xml.tags`

**Tags**

```text
{} → {root, tags: [{name, color}], presets: [{name, color, role, used}], styleMap: [[style, tag]], dtd: bool} — `used`: the preset is one of the document's tags
```

### `xml.validate`

**Validate from Root Element**

```text
{} — check the structure (as exported) against the loaded DTD → {valid, problems: [{path, message}]}
```

## xref

### `xref.defineFormat`

**Define Cross-Reference Format…** · menu: Type › Hyperlinks & Cross-References

```text
{name, definition} — building blocks: <fullPara />, <paraText />, <paraNum />, <pageNum />, <txtAnchrName />, <chapNum />, <fileName />, <partialPara delim=":" includeDelim="false" />; creates or replaces
```

### `xref.formats`

**Cross-Reference Formats**

```text
{} → [{name, definition}]
```

### `xref.insert`

**Insert Cross-Reference…** · menu: Type › Hyperlinks & Cross-References

```text
{anchor? | paragraph?: text to find (first paragraph containing it) | story?: with para? | para?: 0-based paragraph of `story`, format?: name (default Full Paragraph & Page Number)} — at the insertion point; the text updates itself as the destination moves
```

### `xref.list`

**Cross-References**

```text
{} → [{story, pos, target, format, text}]
```

### `xref.setFormat`

**Set Cross-Reference Format**

```text
{story, index, format}
```
