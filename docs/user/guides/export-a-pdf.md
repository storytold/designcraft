---
title: Export a PDF
description: Export your DesignCraft document as a PDF for desktop printing, a print shop, screen or archive.
order: 40
verified: 0.22.0
---

Choose **File**, then **Export PDF…**, pick a **Preset**, click **OK** and name the file.

Shortcuts on this page use Ctrl. On macOS, use Cmd instead of Ctrl.

## Steps

1. Open the **File** menu and choose **Export PDF…**.
2. In the **Export PDF** dialog, pick a **Preset:** (see the table below).
3. Pick a **Standard:** (**None**, **PDF/X-1a:2003**, **PDF/X-4** or **PDF/A-2b**) if your printer asks for one. The list on the left opens the other settings, section by section.
4. Under **General**, leave **Page Range:** as `all`, or type the pages you want, for example `1-3,5`. **Spreads** and **Tagged PDF** are checkboxes in the same section.
5. Under **Compression**, set each of **Color Images**, **Grayscale Images** and **Monochrome Images**: **Downsampling:**, **Resolution (ppi):** and **For images above (ppi):**. Color and grayscale images also have **Compression:** and **Image Quality:**. Set **Downsampling:** to **No downsampling** to keep an image class at its full resolution.
6. Under **Marks and Bleeds**, tick **Crop Marks**, **Bleed Marks**, **Registration Marks**, **Color Bars** or **Page Information** as your printer asks. **Weight:** and **Offset:** set the marks. The file has the document's bleed while **Use Document Bleed Settings** is on; turn it off to type the export's own bleed. **Include Slug Area** adds the document's slug and what lies in it.
7. Under **Output**, **Color Conversion:** converts the colors to the **Destination:** profile. **Load Profile…** adds your printer's CMYK profile (`.icc` or `.icm`) to the list, and **Rendering Intent:** sets how colors the press can't print are brought in.
8. Under **Summary**, check the settings and any warnings.
9. Click **OK**, then choose where to save. The file name starts as your document's title with `.pdf`. The save dialog opens in your document's folder, or, if the document has never been saved, in the folder you last saved or exported to.

## Presets

Picking a preset fills in the other settings. Changing any setting by hand switches the preset to **Custom**.

| Preset              | Standard | Color and grayscale images        | Monochrome images | Crop marks | Bleed marks |
|---------------------|----------|-----------------------------------|-------------------|------------|-------------|
| Desktop Printing    | None     | 300 ppi, Automatic, Maximum       | 1200 ppi          | off        | off         |
| Commercial Printing | None     | 300 ppi, Automatic, Maximum       | 1200 ppi          | on         | on          |
| Screen and Email    | None     | 100 ppi, JPEG, Low                | 300 ppi           | off        | off         |
| PDF/X-1a:2003       | PDF/X-1a:2003 | 300 ppi, Automatic, Maximum  | 1200 ppi          | on         | on          |
| PDF/X-4             | PDF/X-4  | 300 ppi, Automatic, Maximum       | 1200 ppi          | on         | on          |
| PDF/A-2b            | PDF/A-2b | 300 ppi, Automatic, Maximum       | 1200 ppi          | off        | off         |

In the image columns, the values are the resolution that images are downsampled to (**Bicubic**, for images above 1.5 times that resolution), then **Compression:** and **Image Quality:**.

Every preset except **PDF/X-1a:2003** keeps transparency live; PDF/X-1a:2003 flattens it at high resolution. DesignCraft remembers your last settings for next time.

To keep your own settings, click **Save Preset…** and give them a name. The preset is then in the **Preset:** list and in **File**, then **Package…**. **Delete Preset** removes the saved preset that is picked.

## Other exports

The **File** menu also has **Export Page as PNG…** (Ctrl+E), **Export IDML…**, **Export EPUB…**, **Export EPUB (Fixed Layout)…**, **Export PDF (Interactive)…**, **Export HTML…**, **Export XML…**, **Export Text…** and **Print Booklet…**.
