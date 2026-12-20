#!/usr/bin/env bash

set -uo pipefail

if [[ "${STRESS:-0}" = "1" ]]; then
    CAPTURE=1
    VISIBLE=1
fi

cd "$(dirname "$0")/.."

if [[ "${CAPTURE:-0}" = "1" ]] && command -v caffeinate >/dev/null 2>&1; then
    caffeinate -u -t 5 &
    sleep 2
    caffeinate -dims -w $$ &
    echo "==> ScreenCaptureKit display-awake hold active"
fi

if [[ "${STRESS:-0}" = "1" ]]; then
    TIMEOUT="${TIMEOUT:-660}"
else
    TIMEOUT="${TIMEOUT:-60}"
fi

MODES=(
    --scripted
    --browser-test
    --interaction-state-test
    --pointer-input-test
    --incognito-test
    --download-test
    --profile-test
    --two-tabs
)

if [[ "${STRESS:-0}" = "1" ]]; then
    MODES=(--stress-test)
fi

if [[ "${CAPTURE:-0}" = "1" && "${STRESS:-0}" != "1" ]]; then
    MODES+=(--capture-test --capture-test+resize)
fi

if [[ "${CAPTURE_ACTIVITY:-0}" = "1" && "${STRESS:-0}" != "1" ]]; then
    MODES=(--capture-test --capture-test+resize)
fi

echo "==> building demo-mac"
if ! cargo build -q -p demo-mac; then
    exit 1
fi

DEMO_BIN="${CARGO_TARGET_DIR:-target}/debug/demo-mac"
if [[ ! -x "$DEMO_BIN" ]]; then
    echo "demo-mac executable not found at $DEMO_BIN" >&2
    exit 1
fi

DEMO_APP=""
if [[ "$(uname -s)" = "Darwin" && "${VISIBLE:-0}" = "1" ]]; then
    DEMO_APP="${SCRY_MAC_APP:-${CARGO_TARGET_DIR:-target}/debug/scry-demo-mac-hardware.app}"
    case "$DEMO_APP" in
        *.app) ;;
        *)
            echo "SCRY_MAC_APP must end in .app: $DEMO_APP" >&2
            exit 1
            ;;
    esac
    mkdir -p "$DEMO_APP/Contents/MacOS"
    cp "$DEMO_BIN" "$DEMO_APP/Contents/MacOS/demo-mac.new"
    chmod +x "$DEMO_APP/Contents/MacOS/demo-mac.new"
    mv -f "$DEMO_APP/Contents/MacOS/demo-mac.new" "$DEMO_APP/Contents/MacOS/demo-mac"
    plist="$DEMO_APP/Contents/Info.plist"
    rm -f "$plist"
    plutil -create xml1 "$plist"
    plutil -insert CFBundleExecutable -string demo-mac "$plist"
    plutil -insert CFBundleIdentifier -string org.merely.scry.hardware-demo "$plist"
    plutil -insert CFBundleName -string demo-mac "$plist"
    plutil -insert CFBundleDisplayName -string "Scry demo-mac hardware gate" "$plist"
    plutil -insert CFBundlePackageType -string APPL "$plist"
    plutil -insert CFBundleShortVersionString -string 0.7.0 "$plist"
    plutil -insert CFBundleVersion -string 1 "$plist"
    plutil -insert NSHighResolutionCapable -bool true "$plist"
    codesign_identity="${SCRY_MAC_CODESIGN_IDENTITY:--}"
    codesign_args=(
        --force
        --sign "$codesign_identity"
        --identifier org.merely.scry.hardware-demo
        --timestamp=none
    )
    if [[ "$codesign_identity" = "-" ]]; then
        codesign_args+=(
            --requirements '=designated => identifier "org.merely.scry.hardware-demo"'
        )
    fi
    if ! codesign "${codesign_args[@]}" "$DEMO_APP"
    then
        exit 1
    fi
    codesign --verify --deep --strict "$DEMO_APP"
    echo "==> code-signing identity: $codesign_identity"
    codesign -d -r- "$DEMO_APP" 2>&1
    echo "==> LaunchServices app: $DEMO_APP"
fi

stop_demo_app() {
    [[ -n "$DEMO_APP" ]] || return 0
    app_executable="$DEMO_APP/Contents/MacOS/demo-mac"
    while read -r pid command; do
        if [[ "$command" = *"$app_executable"* ]]; then
            kill "$pid" 2>/dev/null || true
        fi
    done < <(ps -ax -o pid= -o command=)
    return 0
}

demo_app_running() {
    [[ -n "$DEMO_APP" ]] || return 1
    app_executable="$DEMO_APP/Contents/MacOS/demo-mac"
    while read -r _pid command; do
        if [[ "$command" = *"$app_executable"* ]]; then
            return 0
        fi
    done < <(ps -ax -o pid= -o command=)
    return 1
}
trap stop_demo_app EXIT

run_mode() {
    log="$1"
    shift
    if [[ -z "$DEMO_APP" ]]; then
        perl -e 'alarm shift; exec @ARGV' "$TIMEOUT" \
            "$DEMO_BIN" "$@" >"$log" 2>&1
        return $?
    fi

    : >"$log"
    open_args=(-n -F --stdout "$log" --stderr "$log")
    data_root="${SCRY_DEMO_DATA_ROOT:-${CARGO_TARGET_DIR:-$PWD/target}}"
    if [[ "$data_root" != /* ]]; then
        data_root="$PWD/$data_root"
    fi
    open_args+=(--env "SCRY_DEMO_DATA_ROOT=$data_root")
    for key in $(compgen -e); do
        case "$key" in
            MTL_* | RUST_* | SCRY_* | WGPU_* | WEBKIT_*)
                open_args+=(--env "$key=${!key}")
                ;;
        esac
    done
    stop_demo_app
    open "${open_args[@]}" "$DEMO_APP" --args "$@"
    rc=$?
    if [[ $rc -ne 0 ]]; then
        stop_demo_app
        return $rc
    fi

    deadline=$((SECONDS + TIMEOUT))
    launch_deadline=$((SECONDS + 5))
    saw_process=0
    while [[ $SECONDS -lt $deadline ]]; do
        if grep -Eq 'demo-mac: .*: (PASS|FAIL)|SCRY_STRESS_(DONE|FAIL)' "$log"; then
            stop_demo_app
            return 0
        fi
        if demo_app_running; then
            saw_process=1
        elif [[ $saw_process -eq 1 ]]; then
            return 0
        elif [[ $SECONDS -ge $launch_deadline && -s "$log" ]]; then
            return 0
        fi
        sleep 0.1
    done
    stop_demo_app
    return 142
}

passed=0
failed=0
failed_modes=()

for mode in "${MODES[@]}"; do
    echo
    echo "==> $mode"
    args=("$mode")
    if [[ "$mode" = "--capture-test+resize" ]]; then
        args=(--capture-test --resize-test)
    fi
    if [[ "${CAPTURE_ACTIVITY:-0}" = "1" ]]; then
        args+=(--capture-activity)
    fi
    if [[ "${VISIBLE:-0}" = "1" && "$mode" != "--two-tabs" ]]; then
        args+=(--visible)
    fi
    log="${TMPDIR:-/tmp}/scry-demo-mac-$$-${mode#--}.log"
    if [[ "${STRESS:-0}" = "1" && -n "${SCRY_MAC_APP_LOG:-}" ]]; then
        log="$SCRY_MAC_APP_LOG"
    fi
    if run_mode "$log" "${args[@]}"; then
        rc=0
    else
        rc=$?
    fi
    if [[ -f "$log" ]]; then
        cat "$log"
    fi
    if [[ "${STRESS:-0}" = "1" ]]; then
        pass_pattern='SCRY_STRESS_DONE frames=[1-9][0-9]* elapsed_ms=(600000|[6-9][0-9]{5}|[1-9][0-9]{6,})'
    else
        pass_pattern='demo-mac: .*: PASS'
    fi
    if [[ $rc -eq 0 ]] && grep -Eq "$pass_pattern" "$log"; then
        echo "  -> PASS"
        passed=$((passed + 1))
    else
        if [[ $rc -eq 142 ]]; then
            echo "  -> FAIL (timed out after ${TIMEOUT}s)"
        elif [[ $rc -eq 0 ]]; then
            echo "  -> FAIL (PASS receipt absent)"
        else
            echo "  -> FAIL (exit $rc)"
        fi
        failed=$((failed + 1))
        failed_modes+=("$mode")
    fi
    if [[ "${STRESS:-0}" != "1" ]]; then
        rm -f "$log"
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
