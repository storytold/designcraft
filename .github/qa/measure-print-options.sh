#!/usr/bin/env bash
set -euo pipefail

# Use the proven private scheduler and PDF file queue from the shared CUPS harness.
# This batch exercises DesignCraft's real file.print commands after the shared setup.
shared=shared-print/crates/print/examples/print_acceptance/cups_capture.sh
grep -Fxq 'failed=0' "$shared"
awk '/^failed=0$/ { exit } { print }' "$shared" >"$RUNNER_TEMP/cups-setup.sh"
source "$RUNNER_TEMP/cups-setup.sh" "$PWD/target/debug/examples/print_options_qa" "$PWD/print-options-output"

# Keep the two color choices observable even when the generic driver advertises monochrome
# as its built-in default. This queue preset lives in the harness's private CUPS client home.
timeout 10s lpoptions -p "$queue" -o print-color-mode=color | tee "$results/client-defaults.log"

for case in default explicit; do
    sudo -n test ! -e "$capture"
    sudo -n install -m 0600 /dev/null "$capture"
    offset=$(wc -l <"$results/scheduler.log")
    timeout 75s "$harness" "$case" "$queue" | tee "$results/$case.json"
    job_id=$(python3 - "$results/$case.json" <<'PY'
import json, re, sys

data = json.load(open(sys.argv[1]))
assert data['result']['pages'] == 1, data
receipt, = data['result']['submissions']
job = re.search(r'craft-print-capture-\d+', receipt['receipt'])
assert job, receipt
print(job.group())
PY
    )
    for elapsed in {1..60}; do
        completed=$(timeout 10s lpstat -W completed -o "$queue")
        if sudo -n test -s "$capture" && awk -v id="$job_id" '$1 == id { seen=1 } END { exit !seen }' <<<"$completed"; then
            sudo -n cat -- "$capture" >"$results/$case.pdf"
            sudo -n rm -- "$capture"
            tail -n "+$((offset + 1))" "$results/scheduler.log" >"$results/$case.ipp.log"
            break
        fi
        sleep 1
    done
    pdfinfo "$results/$case.pdf" >"$results/$case.pdfinfo"
    grep -Eq '^Pages: +1$' "$results/$case.pdfinfo"
    pdftoppm -r 72 -singlefile "$results/$case.pdf" "$RUNNER_TEMP/designcraft-$case"
done

python3 - "$results" "$RUNNER_TEMP" <<'PY' | tee "$results/verification.log"
import collections, json, pathlib, re, sys

root = pathlib.Path(sys.argv[1])
rasters = pathlib.Path(sys.argv[2])
default = json.loads((root / 'default.json').read_text())
explicit = json.loads((root / 'explicit.json').read_text())
assert default['queueDefault'] == explicit['queueDefault'], (default, explicit)
for key in ('media', 'sides', 'print-color-mode'):
    assert not any(arg.startswith(key+'=') for arg in default['result']['command']), default
for opt in ('sides=two-sided-short-edge', 'print-color-mode=monochrome', 'media='+explicit['params']['media']):
    assert opt in explicit['result']['command'], explicit

patterns = {
    'sides': 'two-sided-short-edge',
    'print-color-mode': 'monochrome',
    'media': explicit['params']['media'],
}
for case in ('default', 'explicit'):
    log = (root / f'{case}.ipp.log').read_text()
    color = 'monochrome' if case == 'explicit' else 'color'
    assert re.search(rf"cupsdProcessIPPRequest: print-color-mode \S+ '{color}'", log), (case, color)
    for key, value in patterns.items():
        # Check the job request received by cupsd, rather than supported/default attributes.
        rx = rf"cupsdProcessIPPRequest: {re.escape(key)} \S+ '{re.escape(value)}'"
        assert bool(re.search(rx, log)) == (case == 'explicit'), (case, key, value)
    info = (root / f'{case}.pdfinfo').read_text()
    dims = re.search(r'^Page size:\s+([0-9.]+) x ([0-9.]+) pts', info, re.M)
    assert dims, info
    expect_size = (612, 792) if case == 'explicit' else (595.276, 841.89)
    assert all(abs(float(got)-want) < 0.1 for got, want in zip(dims.groups(), expect_size)), dims.groups()
    magic, size, maximum, pixels = (rasters / f'designcraft-{case}.ppm').read_bytes().split(b'\n', 3)
    assert magic == b'P6' and maximum == b'255', (magic, size, maximum)
    counts = collections.Counter(zip(pixels[::3], pixels[1::3], pixels[2::3]))
    del counts[(255, 255, 255)]
    swatch, area = counts.most_common(1)[0]
    assert area > 400, (case, swatch, area)
    if case == 'explicit':
        assert all(r == g == b for r, g, b in counts), counts.most_common(8)
        assert 70 < swatch[0] < 180, swatch
    else:
        assert swatch[2] - swatch[0] > 100, swatch
    print(f'{case}: {dims.group(1)} × {dims.group(2)} pt PDF, swatch RGB{swatch} over {area} pixels, spooler receipt and request attributes verified')
PY
