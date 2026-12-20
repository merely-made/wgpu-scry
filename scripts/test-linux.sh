#!/usr/bin/env bash

set -uo pipefail

cd "$(dirname "$0")/.."

TIMEOUT="${TIMEOUT:-60}"

MODES=(
    --probe-only
    --snapshot-test
    --scripted
    --input-test
    --cookie-test
    --profile-test
    --scheme-test
    --popup-test
    --download-test
    --cursor-test
    --ime-test
    --drag-test
    --text-test
)

echo "==> building demo-linux"
cargo build -q -p demo-linux

passed=0
failed=0
failed_modes=()

for mode in "${MODES[@]}"; do
    echo
    echo "==> $mode"
    if perl -e 'alarm shift; exec @ARGV' "$TIMEOUT" \
        cargo run -q -p demo-linux -- "$mode"; then
        echo "  -> PASS"
        passed=$((passed + 1))
    else
        rc=$?
        if [[ $rc -eq 142 ]]; then
            echo "  -> FAIL (timed out after ${TIMEOUT}s)"
        else
            echo "  -> FAIL (exit $rc)"
        fi
        failed=$((failed + 1))
        failed_modes+=("$mode")
    fi
done

echo
echo "==> summary"
echo "  passed: $passed / ${#MODES[@]}"
echo "  failed: $failed"
if [[ $failed -gt 0 ]]; then
    for m in "${failed_modes[@]}"; do
        echo "    - $m"
    done
    exit 1
fi
echo "  all PASS"
