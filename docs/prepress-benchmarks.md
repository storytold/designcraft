# Prepress benchmarks

The PDF export tests cover all 256 RGB greys into the working and generic CMYK profiles, all
256 K-only values across those CMYK profiles, and RGB greys with and without alpha. The oracle
is direct evaluation of the same ICC profile, intent and black-point compensation. The
PDF/X-4 integration test decodes the exported image and checks each ink within half a byte
level of the profile output. Run them with `cargo test -p designcraft-pdf`.

The transparent K-only TIFF test compares both export policies on the same input. It checks
the image inks and the soft mask independently. The IDML tint regression inspects the
exported package's definition and references, then reimports it and checks the editable
swatch and its uses in a page object and a text run. Run it with
`cargo test -p designcraft-idml a_named_tint`.

The shadow regressions use an original document with a Gold spot background. In PDF/X-1a,
a half-strength black Multiply shadow without a cached mask must leave Gold at full strength.
Read the two tints from the flattened DeviceN path. In PDF/X-4, check that selecting Screen
survives export both with and without a coverage mask.

Other useful patterns in the open PRs are to sample an affected area inside the exported bleed
and to compare an overprinting stroke with a plain stroke in the same parsed PDF. These keep
the test sensitive to the affected behavior without comparing the entire generated file.
[Bleed regression](https://github.com/storytold/designcraft/pull/4873) ·
[PDF inspection regression](https://github.com/storytold/designcraft/pull/4690)

## Ghent, Altona and ICC reference files

Download the assembled test pages from [Ghent Workgroup](https://gwg.org/resources/ghent-pdf-output-suite/).
Keep the archive and its extracted files outside the repository under the publisher's
[terms](https://gwg.org/terms-of-service/).

| Reference file | SHA-256 |
|---|---|
| [Ghent_PDF_Output_Suite_V50_Testpages.zip](https://gwg.org/wp-content/uploads/2026/05/Ghent_PDF_Output_Suite_V50_Testpages.zip) | `52d271ddd97dcb5778d1da2bdb3b86a66b96083b7f57ee3fd8ed2b5e5a5d7d29` |
| [Altona 2.0 Technical Page 2 PDF](https://eci.org/lib/exe/eci_altona-test-suite-v2_technical2_x4.pdf) | `57233105f699c6110bbeeeca769587ccfc8e543f1e58b791c812607bfefe294f` |
| [ICC CxF/X-4 sample PDF](https://archive.color.org/resources/ChunkyBar_CMS_CxF.PDF) | `1cce449f7fbfff4cb5b9b251b9088034ccb753814700bf5edaeeda10c66e2ada` |

Use Bash with `designcraft-cli`, `qpdf`, `jq` and `base64` on the path. Set `suite` below to
`ghent`, `altona` or `cxf`. Use the filenames below for the pinned files. Each run extracts
the source profile and writes one PDF and one JSON report per page in a fresh directory.
Use a release build for timing comparisons and record the build, machine and PDF settings.

```bash
set -euo pipefail
suite=ghent
case "$suite" in
  ghent)
    input=Ghent_PDF-Output-Test-V50_ALL_X4.pdf
    pages=6 expected=26 object=674 width=595.276 height=790.866
    destination='ISO Coated v2 300% (ECI)' ;;
  altona)
    input=eci_altona-test-suite-v2_technical2_x4.pdf
    pages=1 expected=6 object=4 width=841.889 height=1190.55
    destination='ISO Coated v2 300% (ECI)' ;;
  cxf)
    input=ChunkyBar_CMS_CxF.PDF
    pages=1 expected=7 object=5 width=1190.55 height=841.89
    destination='ISO Coated v2 (ECI)' ;;
  *) echo "Unknown suite $suite" >&2; exit 2 ;;
esac
input=$(realpath "$input")
output=$(mktemp -d)
printf '%s\n' "$output"
qpdf --json --json-object="$object" --json-stream-data=inline --decode-level=generalized "$input" \
  | jq -er --arg key "obj:$object 0 R" '.qpdf[1][$key].stream.data' | base64 -d > "$output/source.icc"
profile=$(jq -nc --arg path "$output/source.icc" '{path:$path}')
setup=$(jq -nc --argjson w "$width" --argjson h "$height" \
  '{width:$w,height:$h,facingPages:false,margins:0}')
for ((page=1; page<=pages; page++)); do
  placement=$(jq -nc --arg path "$input" --argjson page "$page" --argjson w "$width" \
    '{path:$path,pdfPage:$page,pdfCrop:"media",x:0,y:0,width:$w}')
  export=$(jq -nc --arg path "$output/$suite-$page.pdf" --arg dest "$destination" \
    '{path:$path,standard:"x4",created:1782864000,
      output:{conversion:"preserveNumbers",destination:$dest}}')
  designcraft-cli run --cmd "file.new=$setup" --cmd "color.loadProfile=$profile" \
    --cmd "file.place=$placement" --cmd "file.exportPdf=$export" > "$output/$suite-$page.jsonl"
done
```

Apply the built-in `designcraft-cli validate-pdf --standard x4` check to each output and
retain the reports from an independent PDF/X preflight tool. For rendering, use the same
output condition, overprint settings and RIP for the source and exports. Score the Ghent
patches individually using the supplied ReadMes and `ALL_REFERENCE.pdf`. Record pass, fail
or unmeasured by patch ID. An export that opens or passes syntax checks still needs this pass.

### Plate comparisons

Run this in the same shell after the export loop. Ghostscript writes a TIFF per ink.
ImageMagick compares decoded samples so TIFF metadata differences do not count.
The script reports all pixel differences at both resolutions before returning failure.
A missing plate or a tool error stops the run immediately.

```bash
different=0
for dpi in 72 300; do
  plates="$output/plates-$dpi"
  mkdir -p "$plates"
  render_inks() {
    gs -q -dSAFER -dBATCH -dNOPAUSE -sDEVICE=tiffsep -r"$dpi" -sOutputFile="$1" "$2"
  }
  render_inks "$plates/source-%d.tif" "$input"
  for ((page=1; page<=pages; page++)); do
    render_inks "$plates/export-$page.tif" "$output/$suite-$page.pdf"
  done
  sources=("$plates"/source-*'('*.tif)
  exports=("$plates"/export-*'('*.tif)
  test "${#sources[@]}" -eq "$expected"
  test "${#exports[@]}" -eq "$expected"
  for source in "${sources[@]}"; do
    printf '%s ' "$source"
    compare -metric AE "$source" "$plates/export-${source##*/source-}" null: || {
      status=$?
      if ((status != 1)); then exit "$status"; fi
      different=1
    }
    printf '\n'
  done
done
test "$different" -eq 0
```

### Smoke run and diagnosis

The six Ghent pages, Altona Technical Page 2 and the ICC spectral example all placed and
exported. All eight exports passed `qpdf --check` (version 12.4.3). DesignCraft's built-in
PDF/X-4 check reported Type 3 fonts and image interpolation on Ghent page 3. It reported no
issues on the other seven exports.

With Ghostscript 10.08.1 the initial run differed on every Ghent process plate at 72 dpi.
The embedded output profile matched the source byte for byte. Removing only the injected
`/DefaultCMYK` mappings from the exported resource dictionaries made all 24 match. The
mapping caused the RIP to treat untagged device inks as ICC colours even when Preserve
Numbers was selected. PDF/X-4 with Preserve Numbers now relies on the output intent for
those inks and leaves source mappings intact. Ordinary PDF and default PDF/X-4 exports
retain their existing behaviour.

The ICC sample exposed a separate placement error. At 300 dpi a width of 1190.55 pt produced
a scale of 0.99999994 and changed 12 plate samples. Matching the precision of the PDF
reader's dimensions before calculating the scale restored a one-to-one placement.

After both fixes all 39 individual plates matched at 72 and 300 dpi. For each file the
exported output intent contained the exact source ICC profile. The table gives the
one-page placement sizes and the profile object to extract from each pinned PDF.

| Source | Page size in points | ICC object | Process plates | Spot plates |
|---|---|---|---|---|
| Ghent, six pages | 595.276 × 790.866 | 674 | 24 | 2 |
| Altona Technical Page 2 | 841.889 × 1190.55 | 4 | 4 | 2 |
| ICC CxF/X-4 | 1190.55 × 841.89 | 5 | 4 | 3 |

Altona uses the same profile name as Ghent but the bytes differ.
These are source-to-export comparisons with one RIP. They do not establish conformity
or verify how that RIP interpreted the original patches.

The ICC sample remains a failing spot-metadata case. Placing the page omits both the spectral measurements and the ink mixing hints from the exported
output intent. The export report now names the placed file and warns about each loss.
The generated regression checks the two entries independently and includes a control with
the same names in ordinary text.

## Native drop shadow plate check

This synthetic control uses DesignCraft shapes. On a 240 × 140 pt page place two
60 pt squares at (20, 20) and (140, 20), both filled with [Black]. Give only the
first a drop shadow with distance 14 pt and size 4 pt. Export PDF/X-4 with Preserve
Numbers and separate with Ghostscript 10.08.1 `tiffsep` at 300 dpi.

| Sample in pixels from top left | Before, CMYK ink (0–255) | After, CMYK ink (0–255) |
|---|---|---|
| Shadowed square (200, 200) | 114, 95, 92, 236 | 0, 0, 0, 255 |
| Untreated control (700, 200) | 0, 0, 0, 255 | 0, 0, 0, 255 |
| Shadow alone (350, 200) | 84, 70, 64, 165 | 0, 0, 0, 174 |

Check that C, M and Y are empty across the page and the shadow still has black
coverage. Repeat with a Gold spot fill (alternate CMYK 0/30/90/10) on the first
square. Its centre should have full Gold and no process ink. If even the untreated
control gains CMY, check the RIP destination against the embedded output intent
before attributing the change to the effect.

## Additional release checks

| Reference | What to measure |
|---|---|
| [Altona 2.0 Technical Page 2](https://eci.org/doku.php_id=en_projects_ats.html) | Place and export the technical page, then review the transparency, overprint, layer, font and high-bit-depth patches using ECI's instructions. Review render differences case by case. |
| [GWG 2022 compliance files](https://gwg.org/subcommittees/compliancy-testing/) | Record expected and actual rule results, including valid controls, and identify which GWG variants and rules were exercised. |
| [ICC profile assessment](https://www.color.org/profiles/assessment/), [Fogra characterization data](https://fogra.org/en/information/work-tools/characterisation-data) and [ECI profiles](https://eci.org/doku.php_id%3Dde%3Adownloads.html) | Check profile identity, unchanged samples under Preserve Numbers, converted samples against the same profile pipeline, and colorimetric errors by patch. Report mean, 95th percentile and maximum ΔE00 for matched conditions. |
| [ICC CxF/X-4 spot example](https://www.color.org/cxf_test/) and [GWG Processing Steps](https://gwg.org/news-articles/processing-steps-test-suite/) | Check named inks and their spectral data, and verify that printing and finishing objects reach their intended layers or plates. |
| [Fogra contract proof](https://fogra.org/en/certification/prepress-technology/contract-proof-creation) | Measure a physical proof under ISO 12647-7 with the relevant licensed control wedge. |
| [Adobe IDML specification](https://community.adobe.com/havfw69955/attachments/havfw69955/indesign/632652/1/idml-specification.pdf), [indd-utils corpus](https://github.com/storytold/indd-utils) and [Paged's paired benchmark method](https://docs.paged.media/docs/idml/test-corpus/how-we-test/) | Validate the package and references against the matching schema version. Edit and reimport to check swatches, links and layout as editable data. Compare placement, text overflow and per-plate output with a paired reference PDF where available. |

For throughput, record elapsed export time, megapixels per second and peak memory on the
same machine and profiles. Include an RGB photograph, a neutral ramp repeated over a large
image, and an equivalent CMYK raster. Record raster size, destination, conversion policy,
intent and compression alongside results.
