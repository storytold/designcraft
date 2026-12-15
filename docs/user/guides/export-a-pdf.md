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
4. Under **Compression**, set how **Color Images**, **Grayscale Images** and **Monochrome Images** are downsampled and compressed, and the **Image Quality:** of JPEG images.
5. Under **Marks and Bleeds**, tick **Include document bleed**, **Crop Marks**, **Bleed Marks** or **Page Information** as your printer asks. **Weight:** and **Offset:** set the marks.
6. Under **Output**, pick a **Color Conversion:** and a **Destination:**, the CMYK profile your printer asks for, or **sRGB IEC61966-2.1** for a file read on screen.
7. Under **Advanced**, pick a **Standard:** (**None**, **PDF/X-1a:2003**, **PDF/X-4** or **PDF/A-2b**) and decide on **Tagged PDF**.
8. Click **OK**, then choose where to save. The file name starts as your document's title with `.pdf`. The save dialog opens in your document's folder, or, if the document has never been saved, in the folder you last saved or exported to.

## Presets

Picking a preset fills in the other settings. Changing any setting by hand switches the preset to **Custom**.

| Preset              | Standard      | Images             | Colours           | Crop and bleed marks |
|---------------------|---------------|--------------------|-------------------|----------------------|
| Desktop Printing    | None          | 300 ppi, automatic | as they are       | off                  |
| Commercial Printing | None          | 300 ppi, automatic | as they are       | on                   |
| Screen and Email    | None          | 100 ppi, JPEG low  | converted to sRGB | off                  |
| PDF/X-1a:2003       | PDF/X-1a:2003 | 300 ppi, automatic | as they are       | on                   |
| PDF/X-4             | PDF/X-4       | 300 ppi, automatic | as they are       | on                   |
| PDF/A-2b            | PDF/A-2b      | 300 ppi, automatic | RGB               | off                  |

**Screen and Email** converts every colour to sRGB: CMYK and spot colours, gradients and CMYK images. The file then carries no CMYK profile, which keeps a short document small. The content of placed PDF files keeps its own colours; a placed PDF that uses CMYK still brings a CMYK profile into the file. Picking another preset turns the sRGB conversion off. The print presets leave a CMYK conversion you picked under **Output** as it is.

Every preset except PDF/X-1a:2003 keeps transparency live. DesignCraft remembers your last settings for next time.

## Other exports

The **File** menu also has **Export Page as PNG…** (Ctrl+E), **Export IDML…**, **Export EPUB…**, **Export EPUB (Fixed Layout)…**, **Export PDF (Interactive)…**, **Export HTML…**, **Export XML…**, **Export Text…** and **Print Booklet…**.
