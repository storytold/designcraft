"""Independently verify app receipts, CUPS requests and captured PDFs."""

import collections
import json
import pathlib
import re
import subprocess
import sys

root = pathlib.Path(sys.argv[1])
rasters = pathlib.Path(sys.argv[2])
default = json.loads((root / 'default.json').read_text())
explicit = json.loads((root / 'explicit.json').read_text())
assert default['queueDefault'] == explicit['queueDefault'] == 'iso_a4_210x297mm'
for key in ('media', 'sides', 'print-color-mode'):
    assert not any(arg.startswith(key + '=') for arg in default['result']['command']), default

patterns = {
    'sides': 'two-sided-short-edge',
    'print-color-mode': 'monochrome',
    'media': 'na_letter_8.5x11in',
}
assert explicit['params']['media'] == patterns['media']
for key, value in patterns.items():
    assert f'{key}={value}' in explicit['result']['command'], explicit

for case, data in [('default', default), ('explicit', explicit)]:
    receipt, = data['result']['submissions']
    assert re.fullmatch(r'request id is craft-print-capture-\d+', receipt['receipt']), receipt
    log = (root / f'{case}.ipp.log').read_text()
    color = 'monochrome' if case == 'explicit' else 'color'
    assert re.search(rf"cupsdProcessIPPRequest: print-color-mode \S+ '{color}'", log), (case, color)
    for key, value in patterns.items():
        # Match the actual job request received by cupsd, which also logs supported attributes.
        rx = rf"cupsdProcessIPPRequest: {re.escape(key)} \S+ '{re.escape(value)}'"
        assert bool(re.search(rx, log)) == (case == 'explicit'), (case, key, value)

    pdf = root / f'{case}.pdf'
    info = subprocess.check_output(['pdfinfo', str(pdf)], text=True)
    assert re.search(r'^Pages: +1$', info, re.M), info
    dims = re.search(r'^Page size:\s+([0-9.]+) x ([0-9.]+) pts', info, re.M)
    assert dims, info
    expected_size = (612, 792) if case == 'explicit' else (595.276, 841.89)
    assert all(abs(float(got) - want) < 0.1 for got, want in zip(dims.groups(), expected_size)), dims.groups()
    (root / f'{case}.pdfinfo').write_text(info)

    ppm = rasters / f'designcraft-{case}'
    subprocess.run(['pdftoppm', '-r', '72', '-singlefile', str(pdf), str(ppm)], check=True)
    magic, size, maximum, pixels = ppm.with_suffix('.ppm').read_bytes().split(b'\n', 3)
    assert magic == b'P6' and maximum == b'255', (magic, size, maximum)
    counts = collections.Counter(zip(pixels[::3], pixels[1::3], pixels[2::3]))
    # Poppler can render the white artboard of a raster PDF as RGB(254,254,254).
    art = [(pixel, area) for pixel, area in counts.most_common() if min(pixel) < 230]
    assert art and art[0][1] > 400, (case, art[:5])
    swatch, area = art[0]
    if case == 'explicit':
        assert all(r == g == b for r, g, b in counts), counts.most_common(8)
        assert 70 < swatch[0] < 180, swatch
    else:
        assert swatch[2] - swatch[0] > 100, swatch
    width, height = dims.groups()
    print(f'{case}: {width} x {height} pt PDF, swatch RGB{swatch} over {area} pixels, receipt and IPP request verified')
