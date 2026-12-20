#!/usr/bin/env bash
# Report a Linux cold start and its memory. Report-only: always exits 0.
set -u -o pipefail

output_dir="${1:?usage: startup-report.sh OUTPUT_DIR [BINARY]}"
binary="${2:-_build/crates/app/tablepro}"
app_id="${TABLEPRO_APP_ID:-app.tablepro.TablePro.Devel}"
app_path="/${app_id//./\/}"
commit="${GITHUB_SHA:-}"
arch="$(uname -m)"

mkdir -p "$output_dir"
report_path="$output_dir/startup-linux.json"
tmp=$(mktemp -d "${TMPDIR:-/tmp}/tablepro-startup.XXXXXX")
pid=""
failure=""
startup_ms=""
rss_bytes=""
peak_bytes=""

cleanup() {
    if [ -n "$pid" ] && kill -0 "$pid" 2>/dev/null; then
        kill -TERM "$pid" 2>/dev/null || true
        for _ in $(seq 1 50); do
            kill -0 "$pid" 2>/dev/null || break
            sleep 0.1
        done
        if kill -0 "$pid" 2>/dev/null; then
            kill -KILL "$pid" 2>/dev/null || true
        fi
        wait "$pid" 2>/dev/null || true
    fi
    rm -rf "$tmp"
}
trap cleanup EXIT

write_report() {
    if [ -n "$failure" ]; then
        printf '{"version":1,"platform":"linux","commit":"%s","arch":"%s","startup_ms":null,"rss_bytes":null,"peak_rss_bytes":null,"error":"%s"}\n' \
            "$commit" "$arch" "$failure" > "$report_path"
    else
        printf '{"version":1,"platform":"linux","commit":"%s","arch":"%s","startup_ms":%s,"rss_bytes":%s,"peak_rss_bytes":%s,"error":null}\n' \
            "$commit" "$arch" "$startup_ms" "$rss_bytes" "$peak_bytes" > "$report_path"
    fi

    if [ -n "${GITHUB_STEP_SUMMARY:-}" ]; then
        {
            printf '### Cold start report (Linux)\n\n'
            if [ -n "$failure" ]; then
                printf 'Could not measure: %s\n' "$failure"
            else
                printf '| Metric | Value |\n| --- | ---: |\n'
                printf '| Time to first window | %s ms |\n' "$startup_ms"
                printf '| Resident memory | %s MiB |\n' "$((rss_bytes / 1024 / 1024))"
                printf '| Peak resident memory | %s MiB |\n' "$((peak_bytes / 1024 / 1024))"
            fi
        } >> "$GITHUB_STEP_SUMMARY"
    fi
}

name_has_owner() {
    gdbus call --session \
        --dest org.freedesktop.DBus \
        --object-path /org/freedesktop/DBus \
        --method org.freedesktop.DBus.NameHasOwner \
        "$app_id" 2>/dev/null | grep -q 'true'
}

window_open() {
    gdbus call --session \
        --dest "$app_id" \
        --object-path "$app_path/window" \
        --method org.freedesktop.DBus.Introspectable.Introspect \
        2>/dev/null | grep -q '<node name="'
}

if [ ! -x "$binary" ]; then
    failure="the app binary is missing or not executable"
else
    mkdir -p "$tmp/data" "$tmp/config" "$tmp/state" "$tmp/cache" "$tmp/empty" "$tmp/runtime"
    chmod 700 "$tmp/runtime"
    if [ -z "${GSETTINGS_SCHEMA_DIR:-}" ]; then
        schema_dir="$(dirname "$binary")/../../data"
        if [ -d "$schema_dir" ]; then
            GSETTINGS_SCHEMA_DIR=$(cd "$schema_dir" && pwd)
            export GSETTINGS_SCHEMA_DIR
        fi
    fi
    export LC_ALL=C.UTF-8
    export GSETTINGS_BACKEND=memory
    export GSK_RENDERER=cairo
    export GTK_A11Y=test
    export GDK_BACKEND=x11
    export XDG_DATA_HOME="$tmp/data"
    export XDG_DATA_DIRS="$tmp/empty"
    export XDG_CONFIG_HOME="$tmp/config"
    export XDG_STATE_HOME="$tmp/state"
    export XDG_CACHE_HOME="$tmp/cache"
    export XDG_RUNTIME_DIR="$tmp/runtime"

    "$binary" >"$tmp/stdout" 2>"$tmp/stderr" &
    pid=$!
    start_ms=$(date +%s%3N)
    deadline=$((start_ms + 90000))
    visible=""
    while :; do
        if ! kill -0 "$pid" 2>/dev/null; then
            wait "$pid" 2>/dev/null || true
            pid=""
            failure="the app exited before opening a window"
            break
        fi
        if name_has_owner && window_open; then
            visible=1
            break
        fi
        now=$(date +%s%3N)
        if [ "$now" -ge "$deadline" ]; then
            failure="no window within 90 seconds"
            break
        fi
        sleep 0.025
    done

    if [ -n "$visible" ]; then
        startup_ms=$(( $(date +%s%3N) - start_ms ))
        sleep 0.5
        rss_kb=$(awk '/^VmRSS:/ {print $2}' "/proc/$pid/status" 2>/dev/null)
        peak_kb=$(awk '/^VmHWM:/ {print $2}' "/proc/$pid/status" 2>/dev/null)
        if [ -z "$rss_kb" ]; then
            rss_kb=$(ps -o rss= -p "$pid" 2>/dev/null | tr -d ' ')
        fi
        if [ -z "$peak_kb" ]; then
            peak_kb="$rss_kb"
        fi
        if [ -n "$rss_kb" ] && [ -n "$peak_kb" ]; then
            rss_bytes=$((rss_kb * 1024))
            peak_bytes=$((peak_kb * 1024))
        else
            failure="could not read the app's memory"
        fi
    fi
fi

write_report
exit 0
