# Linked artwork

A graphic placed from a file is linked to it. The document stores the link, a small preview (proxy) and the file's content hash, not the file's bytes. A large catalogue opens fast and its file stays small.

## What links and what embeds

| Placed from | Stored as |
|---|---|
| A file on disk (`file.place {path}`): rasters, PDF, EPS, SVG, PSD, and the other file types Place accepts | Linked |
| A PNG, JPEG, GIF, WebP, BMP or TIFF file of at most 48 KiB, by the type read from its bytes | Auto-embedded: the bytes are saved in the document and the link still follows the file |
| `file.place {path, embed: true}` | Embedded |
| Bytes with no file: paste, drag of bytes, base64 placements | Embedded |
| Any placement on the web build | Embedded |
| IDML and INDD imports | Linked, using the graphics the file references; the stored preview is the proxy when it shows the whole image, else the proxy is made from the file (a partial preview stands in only when that fails) |

Video and audio link as well, but have no image proxy (the poster frame is used when there is one). An SVG that references other files resolves them relative to the SVG's own path.

Placing reads each file once and links the graphic to it at once. The bytes just read stay in memory for drawing. When the file has a usable size and modification time, Place leaves both hashing and proxy generation to the background. If the time is missing or too recent to identify the bytes (within 2 seconds), Place records a hash from the bytes it already read so an immediate Save can still find the unchanged original. The background job makes any deferred hashes and proxies in placement order. Opening an IDML or INDD file does the same: its graphics link to their files at once, and the job makes their proxies after the document shows, except those whose package preview shows only part of the image, whose proxies are made during the open. A save before that job finishes makes any missing proxies; links with a usable fingerprint may still be saved without a hash. When reopened, those links are checked by size and time and hashed in the background.

Linked bytes are read when a render, export or check needs them. They are held in a shared cache of 512 MiB; a file larger than the cache is read for one use and not kept. A linked file larger than 1 GiB is not loaded.

## Proxies

A proxy is a copy of the image no larger than 1024 px on its long side: JPEG at quality 80 when the image is opaque, PNG when it has alpha, at most 512 KiB (the quality drops to fit). CMYK sources are converted through the colour management system. A placed PDF's proxy is a raster of the placed page.

The proxy is drawn while the original loads, and in place of the original when the link is Missing or Modified. The Links panel uses it for thumbnails. It is not a level of the image's display mip chain.

## Link status

| Status | Meaning |
|---|---|
| OK | A file at the link's path holds the recorded bytes. |
| Checking | Just after the document opens: the file is being looked for in the background, and hashed when it has the recorded size and another time. |
| Modified | A file exists, but its bytes differ from the recorded ones. |
| Missing | No file at either path, or a path that is not followed (a path on another computer, a device). Also an image with no data in the document that follows no file (an import that found no image data for it), even without a link. |
| Embedded | The bytes are in the document and no file is followed. |

An auto-embedded graphic (`autoEmbedded: true` in `links.list`, storage `embedded`) shows its file's status: OK, Modified after the file changes, Missing after it is removed. A missing one still draws from the bytes in the document, so exports don't warn about it, Preflight doesn't report it and `links.summary` leaves it out. Update reads the file again: at most 48 KiB it stays auto-embedded, larger it becomes linked. Embed makes it plainly embedded, no longer following the file.

Status comes from the content hash. A file with the recorded size and modification time is OK without a read. A file with the recorded size and another time is hashed on a background thread: a matching hash is OK and the new time is remembered, a different hash is Modified. Modification time alone is never trusted to decide Modified, because it is unreliable on network shares. A file whose file system reports no modification time is always told by its hash.

A Modified file's bytes are never adopted silently. The proxy stays on screen until you update or relink.

## Links panel commands

| Command | Does |
|---|---|
| `links.update` | Reloads modified links from their files (every link when none is named). A new hash and proxy are recorded; the placement keeps its size and transform. Undoable. |
| `links.relink {asset \| item \| story, path, findOthers?, preserveDimensions?}` | `asset` points every placement of a graphic at another file; `item` points only that placed graphic at it, and the graphic's other placements keep the old file. A placed PDF keeps its page. Each relinked placement takes the new file's size: a frame with auto-fit fits it again; otherwise, with Relink Preserves Image Dimensions on (Preferences › File Handling, or `preserveDimensions`), the new graphic fits the old graphic's box, centred and undistorted, and with it off it keeps the old scale, rotation and top-left corner and the frame crops it. Relinking to a flat raster (JPEG, PNG, GIF, WebP, BMP) clears the placements' layer options; a TIFF keeps them. With `findOthers`, when the relinked graphic was missing, the other missing graphics are relinked in the same undo step to files that hold their bytes where the relink's folder change moves them, or beside the new file; `others` counts those relinked and names those still missing. Fails if the file is missing, or if a placement of the graphic nests too deeply in the document to be reached. |
| `links.relinkFolder {dir?, extension?, assets?, missingOnly?}` | Looks for missing links in a folder (all links with `missingOnly: false`), or for the same name with another extension (Relink File Extension). A link that already names the file found is left alone (Update reads it when it changed). Returns `relinked`, `notFound` (the graphics named in `assets`, or missing, that have no such file; with `extension`, every graphic looked at that has no renamed file; otherwise, with `missingOnly: false`, only the graphics known to be missing without a look at their stored path, which may lie outside the folder: never read, or found missing when the document was opened) and `failed` (found files that could not be loaded; the other graphics still relink). Sizes, layer options and failures are as for `links.relink`. |
| `links.unlink {asset \| item \| story}` | The graphic stops following its file: the bytes the document has become embedded with no link record (a modified file's newer bytes are not read). A missing graphic keeps its preview (at most 1024 px) instead, with a warning; with no preview it fails. `item` unlinks only that placement. A story stops following its text file, as Embed does. Undoable. |
| `links.findMissing {dirs?, found?}` | Looks for each missing graphic by its file name in folder trees (20 000 files each): by default the document's folder, then the folders of its OK links, at most 8; an unsaved document has none. A file counts when it has the recorded size and bytes (a graphic that recorded neither is found by name). Every hit is relinked in one undo step, "Find Missing Links", with the size and layer-option rules of `links.relink`. Returns `relinked`, `notFound`, `failed` and `truncated`; with nothing found the document is untouched. A folder outside the automation read roots is refused. `found` hands over a search already made (the app's search on open); each graphic must still be missing and each file readable. Not on the web. |
| `links.summary` | Lists the missing graphics, the modified graphics and text files, and how many links are still being checked, by the statuses of `links.list`. A missing auto-embedded graphic is left out. |
| `links.embed` | Copies the linked file into the document. Fails when the file is missing or modified: update or relink first. The link record is kept so Unembed can restore it. |
| `links.unembed {asset, dir?}` | Links an embedded graphic to its original file when that file holds the same bytes. Otherwise it writes the bytes into `dir` (reusing a file there with the same bytes) and links that. Not available on the web. |
| `links.goTo {asset \| item \| story}` | Selects the frames that show the graphic, the one placed graphic, or the linked text. |

`links.list` reports each asset's `storage` (`linked` or `embedded`), `status` (`ok`, `checking`, `modified`, `missing`, `embedded`) and, for an auto-embedded graphic, `autoEmbedded: true`. Each of its `uses` has the placed graphic's `id`, which the `item` selector takes, except for a graphic anchored in text: give its `asset` instead. A use whose placement overrides the file's layer visibility also has `layers`, a list of `{name, visible}`.

## Finding missing links

In the Links panel, Link Options › Find Missing Links… lists one row per missing graphic, with the page of its first placement. For the selected row:

- **Search** looks for the graphic's file by name in the folder tree typed under "Search in:". A file found holds the graphic's bytes when the graphic recorded them, and becomes the candidate.
- **Link** relinks the graphic to the candidate; **Locate…** relinks it to a file you pick, the picker starting where Default Relink Folder says. With Relink others on (the same setting as Search for Missing Links in the Chosen Folder), the other missing graphics found from that file relink with it. Each relink is one undo step, and every graphic it relinked leaves the list.
- **Leave Offline** and **Leave All Offline** close rows without changing anything.

The dialog closes when no row is left. It is desktop only, and its menu row is disabled when nothing is missing.

## Save format

A document with any linked asset is written as format version 5; otherwise the version stays 2, 3 or 4 as the content needs. Older readers reject version 5 as too new.

- A linked asset is saved as its record (absolute path, path relative to the document, size, modification time, SHA-256 hash) plus `proxies/<id>.jpg` or `.png`. The original is never written into the file.
- The relative path is recomputed for the save's destination, so a document and its Links folder can move together.
- Automatic recovery snapshots use the same layout. A save or snapshot makes the proxy of a linked graphic that has none yet; recovery snapshots make it on their background thread.
- **Save a Copy** with `embedLinks: true` copies every linked file in, making a portable document. A linked file that cannot be read stops that save with an error.

## Opening

Opening reads no original and asks nothing of the file system: a background check looks for each link at its absolute path, then at its path relative to the document. A match on size and time is OK without a read; other candidates of the recorded size are hashed. When both paths exist, the file whose hash matches wins.

When that check finds missing graphics, Preferences › File Handling › Find Missing Links When Opening decides what happens, once per opened document:

- **Find and Relink Automatically** (the default) searches the document's folder and the folders of its OK links on a background thread, as `links.findMissing` does, and relinks what it finds in one undo step, "Find Missing Links", which marks the document modified. The status line reports "Found {count} missing links near the document". The window shows at once; the search never holds it up.
- **Ask First** searches only when "Search Near Document" is chosen in the warning.
- **Don't Search** searches nothing.

Then, with Check Links When Opening Documents on (the default), a document with missing or modified links opens the "Missing or Modified Links" warning once. It counts and names the problems and offers Update Modified Links, Find Missing Links…, Relink to Folder… and Close.

## Old files with embedded images

A document saved before version 5 embeds every placed file. When such a document is opened from a path, each embedded asset that has a link whose file exists at the same size is compared byte for byte with that file in the background. Confirmed assets get a hash and proxy, and the next save writes them as links. After that save their bytes are released from memory. Assets whose file is missing or different stay embedded.

The status line reports once: "N images will be saved as links to their files (Links ▸ Embed keeps a copy)". `links.embed` undoes the migration for one image.

## Packages, export and preflight

- **Package** and **Copy Link(s) To** copy the original files disk to disk into `Links/` and relink to the copies, hash-checked. A linked asset stays linked, now to its copy. A missing or unreadable file is left as a missing link; no empty file is written in its place.
- **Before PDF export, EPUB export and Print**, a document with missing or modified graphics asks first ("Links Need Attention"): Update and Continue, Continue Anyway, or Cancel back to the export settings. While links are still being checked the output goes ahead. Batch export, book export and commands run headless never ask; `links.summary` gives the same facts.
- **Export** (PDF, flattened output, EPS and the other formats, alpha wraps) uses the file on disk. When the link is Modified, the export uses the current file and warns. When the file is Missing, the export uses the proxy (a preview of at most 1024 px) and warns by name; with no proxy the image is skipped and the export warns ("image `x` was skipped: …"). A placed PDF whose layers are hidden or overridden is left out instead of drawn from the proxy, which shows every layer. HTML, EPUB, PowerPoint and IDML read linked files the same way; Package and Copy Link(s) To warn when they copy a Modified file.
- **Preflight** reports `missingLink` (error) for Missing links, with the reason when the path is refused, and `modifiedLink` for Modified ones ("exports use the file as it is now").

## Web builds

The web build cannot read files, so it embeds everything it places (none of it auto-embedded), cannot unembed and cannot search folders for missing links (`links.findMissing` fails with "the web version can't search folders; use Relink to Folder…"). Links › Relink… and Relink to Folder… take files from the browser's file and folder pickers instead (`links.relinkFiles`): a missing graphic takes the file whose path ends most like its link, and the bytes become the document's copy. A document with linked assets opens with their proxies. Saving it on the web keeps the link records as version 5 and warns: "N linked files are saved as links only: the web version can't read them to embed them".
