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
done

python3 .github/qa/verify-print-options.py "$results" "$RUNNER_TEMP" | tee "$results/verification.log"
