---
title: Export a PDF
description: Export your DesignCraft document as a PDF for desktop printing, a print shop, screen or archive.
order: 40
verified: 0.7.1
---

Choose **File**, then **Export PDF…**, pick a **Preset**, click **OK** and name the file.

Shortcuts on this page use Ctrl. On macOS, use Cmd instead of Ctrl.

## Steps

1. Open the **File** menu and choose **Export PDF…**.
2. In the **Export PDF** dialog, pick a **Preset:** (see the table below).
3. Under **General**, leave **Page Range:** as `all`, or type the pages you want, for example `1-3,5`. **Spreads** is a checkbox in the same section.
4. Under **Compression**, set each kind of image: **Color Images**, **Grayscale Images** and **Monochrome Images**. **Downsampling:** and the two resolutions reduce images placed above **For images above (ppi):** to **Resolution (ppi):**. **Compression:** and **Image Quality:** choose JPEG or lossless for color and grayscale images; monochrome images are always lossless.
5. Under **Marks and Bleeds**, tick **Include document bleed**, **Crop Marks**, **Bleed Marks** or **Page Information** as your printer asks. **Weight:** and **Offset:** set the marks.
6. Under **Output**, leave **Color Conversion:** at **No Color Conversion**, or pick **Convert to Destination** to turn RGB colors and images into the CMYK profile under **Destination:**. **Convert to Destination (Preserve Numbers)** converts RGB but keeps the numbers of CMYK colors. Placed PDF and SVG files keep their own colors, and the export warns about them.
7. Under **Advanced**, pick a **Standard:** (**None**, **PDF/X-1a:2003**, **PDF/X-4** or **PDF/A-2b**). With a PDF/X standard and a color conversion, the destination profile becomes the file's output intent. PDF/A-2b files stay RGB.
8. Under **Transparency Flattener**, pick a **Preset:** and decide on **Tagged PDF**.
9. Click **OK**, then choose where to save. The file name starts as your document's title with `.pdf`. The save dialog opens in your document's folder, or, if the document has never been saved, in the folder you last saved or exported to.

## Presets

Picking a preset fills in the other settings. Changing any setting by hand switches the preset to **Custom**.

| Preset              | Standard      | Color and grayscale images            | Crop marks | Bleed marks |
|---------------------|---------------|---------------------------------------|------------|-------------|
| Desktop Printing    | None          | 300 ppi above 450, Automatic, Maximum | off        | off         |
| Commercial Printing | None          | 300 ppi above 450, Automatic, Maximum | on         | on          |
| Screen and Email    | None          | 100 ppi above 150, JPEG, Low          | off        | off         |
| PDF/X-1a:2003       | PDF/X-1a:2003 | 300 ppi above 450, Automatic, Maximum | on         | on          |
| PDF/X-4             | PDF/X-4       | 300 ppi above 450, Automatic, Maximum | on         | on          |
| PDF/A-2b            | PDF/A-2b      | 300 ppi above 450, Automatic, Maximum | off        | off         |

Monochrome images go to 1200 ppi above 1800 (300 above 450 for **Screen and Email**). The presets leave **Output** as it is.

**PDF/X-1a:2003** also sets the transparency flattener to High Resolution, which draws pages with transparency at 300 ppi; the other presets keep transparency live. **Automatic** keeps a JPEG as JPEG and writes other images lossless. DesignCraft remembers your last settings for next time.

## Other exports

The **File** menu also has **Export Page as PNG…** (Ctrl+E), **Export IDML…**, **Export EPUB…**, **Export EPUB (Fixed Layout)…**, **Export PDF (Interactive)…**, **Export HTML…**, **Export XML…**, **Export Text…** and **Print Booklet…**.
