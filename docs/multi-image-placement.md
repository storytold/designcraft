# Multiple images and contact sheets

Choose **File > Place** (Cmd+D on macOS) and select several images, or drop a selection of images from your file manager onto the document. Multiple images load into a placement cursor in the order supplied by the file picker (or the drop). The cursor shows the next image's thumbnail and, beside it, how many are loaded ("(6)").

- Click to place the next image at its natural size.
- Drag to draw its frame: it keeps the image's proportions, and shows the scale beside the pointer.
- Click an existing graphic frame to replace its contents.
- While drawing, Right/Left add/remove columns and Up/Down add/remove rows; hold Cmd (macOS) or Ctrl (Windows/Linux) with Right/Left or Up/Down to adjust the column or row gap (add Shift for 10× steps). Release to place a grid in row order with 6-point default gutters. Extra images remain in the cursor; unused grid cells create no empty frames. A drag too small for the grid's cells shows and places one frame instead, as an ordinary drag does.
- Press Escape to drop the current image and load the next one; Escape on the last image ends placing. Selecting another tool cancels the remaining placement.
- When no drag is in progress, Right/Down and Left/Up cycle the loaded images: the next or previous one becomes the current one.
- Switching to or opening a document, or closing the active one, also cancels it, and goes back to the Selection tool.

For larger selections, choose **File > Place Contact Sheet…** after loading the images. Set columns, rows, gutter and page margin. All remaining images are fitted proportionally and centered in equal frames across as many new pages as needed. The default is 3 columns by 4 rows. New pages use the last document page's size and have no parent-page artwork. The entire contact sheet is one undo step.

A single selected file retains the normal Place behavior, including filling a selected frame and PDF import options. Several files go to the place cursor whatever is selected, even with a PDF first. A multi-page PDF in a batch pauses the batch at its import options; once confirmed, it queues after the images loaded before it and the rest of the batch follows. Cancelling them ends the batch, and the images already loaded stay. The place cursor holds up to 1000 images, counting those already in it when a batch adds to them. Rows and columns each range from 1 to 100. A batch containing an unreadable image fails without replacing the existing queue or changing the document. An invalid grid or contact-sheet area also leaves the document and queue unchanged.

## Dropping files

- When the drop position is known, one image dropped on an empty or graphic frame fills it or replaces its image. A drop elsewhere on the canvas places the image at its natural size, unless images are already queued.
- If you drop just one of the supported images below on the main window and the app receives no position (as can happen with Explorer on Windows), it loads the place cursor instead. Click the intended frame to fill it, or click the page to make a new frame.
- Several images dropped together load into the place cursor in the order they came, wherever they are dropped.
- Images that load the place cursor queue after any images it already holds.
- DesignCraft, IDML and InDesign documents open; text files (.txt, .docx, .rtf, .md) and spreadsheets go into a new frame where they are dropped; a PDF is placed where it is dropped (or fills the frame under it); swatch exchange (.ase) files load their swatches.

Each placed image links to its file (see [linked-artwork.md](linked-artwork.md)). Images supplied as `base64` bytes are embedded, as on the web.

Images here are PNG, JPEG, GIF, WebP, BMP, TIFF, SVG, PSD and EPS files.

## Automation

All placement behavior is available through the engine, CLI, control channel and MCP:

```json
{"command":"place.load","params":{"files":[{"path":"/images/one.png"},{"path":"/images/two.jpg"}]}}
{"command":"place.load","params":{"files":[{"path":"/images/three.png"}],"append":true}}
{"command":"place.grid","params":{"rect":[36,36,576,756],"columns":3,"rows":4,"gutter":6}}
{"command":"place.grid","params":{"rect":[36,36,576,756],"columns":3,"rows":4,"columnGutter":12,"rowGutter":4}}
{"command":"place.contactSheet","params":{"columns":3,"rows":4,"gutter":6,"margin":36}}
{"command":"place.skip","params":{}}
{"command":"place.cycle","params":{"dir":1}}
{"command":"place.cancel","params":{}}
```

`place.cancel` clears every loaded image at once.

Each source can instead supply `base64` and `name`, including on the web. `append` queues the images after those already loaded instead of replacing them. `place.grid` consumes only the images that fit; `place.contactSheet` consumes the entire queue. Undo removes placed frames/pages together, while the cursor remains at its current position in the queue: Undo does not put a placed image back on the cursor. The UI command `app.placeDialog` takes `paths` for a File > Place of several files without the dialog.

## Placing text files with the place cursor

Text files (`.txt`, `.docx`, `.rtf`, `.md`) and spreadsheets (`.xlsx`, `.xls`, `.ods`) placed via **File > Place** or **File > Place with Import Options…** when no text insertion point is active and no target text or unassigned enclosed frame is selected—or when placed in a multi-file or mixed image-and-text batch—also load into the place cursor:

- The cursor displays a preview card with a text badge, the opening snippet of the text, and the remaining item count `(N)` when multiple items are queued.
- Clicking empty canvas places a column-width text frame (or Shift-clicks to autoflow); dragging draws a sized text frame with live `W:` / `H:` dimensions and snaps; clicking an existing text or unassigned enclosed frame places the text inside it (clicking an incompatible or locked frame leaves the cursor loaded).
- Arrow keys (`place.cycle`), `place.skip` (including `Escape`), `place.grid`, `place.contactSheet`, and `place.cancel` handle queued text and mixed image/text items in order.
