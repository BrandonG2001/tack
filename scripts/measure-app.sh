#!/usr/bin/env bash
# Measure the release build of Tack against the budgets in docs/performance.md: time to the
# first window, memory with no and with 10 open notes, idle CPU, and the program's size.
#
# Each run starts a throwaway portable copy (a temporary folder with tack and a tack_data
# folder of generated notes), so your own notes and settings are never touched. The copy is
# stopped and deleted afterwards. Run `cargo build --release` first.
#
# Usage: scripts/measure-app.sh [PROGRAM]   (target/release/tack by default)
# Needs xdotool to see the windows, so Tack runs under X11 (XWayland on a Wayland desktop).
# Exits with 1 if a measurement is over its budget.
set -euo pipefail
exe=$(realpath "${1:-$(dirname "$0")/../target/release/tack}")
command -v xdotool > /dev/null || { echo "Install xdotool first" >&2; exit 2; }

# Budgets: keep in step with docs/performance.md.
startup_budget_ms=1000
base_memory_budget_mb=80
note_memory_budget_mb=2
idle_cpu_budget_ms=50
# Larger than on Windows: Linux builds carry X11, Wayland, D-Bus and fontconfig code.
size_budget_mb=13
open_notes=10

# A notes file (format version 3) with $1 open notes out of 20.
notes_json() {
    local open=$1 index rect separator=""
    printf '{"version":3,"next_id":20,"notes":['
    for index in $(seq 0 19); do
        if ((index < open)); then
            rect="{\"x\":$((40 + 30 * index)).0,\"y\":$((40 + 30 * index)).0,\"width\":300.0,\"height\":300.0}"
        else
            rect=null
        fi
        printf '%s{"id":%d,"text":"# Note %d\\nSome **bold** text\\n- [ ] a task","color":"Yellow",' \
            "$separator" "$index" "$index"
        printf '"open":%s,"always_on_top":false,"rect":%s,"modified":null,"starred":false,' \
            "$( ((index < open)) && echo true || echo false)" "$rect"
        printf '"trashed":null}'
        separator=,
    done
    printf ']}\n'
}

# Milliseconds since boot, in steps of 10. Not `date`: the wall clock can jump (WSL resyncs
# it), which made startup times negative.
now_ms() {
    local uptime
    read -r uptime _ < /proc/uptime
    echo $((10#${uptime/./}0))
}

# The CPU time a process has used, in milliseconds (user and system, from /proc).
cpu_ms() {
    local fields
    read -ra fields < "/proc/$1/stat"
    # Fields 14 and 15 (from 1) are user and system time in clock ticks; the name in field 2
    # has no spaces ("(tack)"), so the indexes hold.
    echo $(( (fields[13] + fields[14]) * 1000 / $(getconf CLK_TCK) ))
}

# Private memory in RAM, in MB: RssAnon, the closest match to Windows' "Memory" column.
memory_mb() {
    awk '/^RssAnon:/ { printf "%.1f", $2 / 1024 }' "/proc/$1/status"
}

# Start a portable copy with $1 open notes; prints "startup_ms memory_mb idle_cpu_ms".
measure_run() {
    local open=$1 dir pid start first="" windows
    dir=$(mktemp -d)
    mkdir "$dir/tack_data"
    cp "$exe" "$dir/tack"
    notes_json "$open" > "$dir/tack_data/notes.json"
    start=$(now_ms)
    # Without WAYLAND_DISPLAY the windows open under X11, where xdotool can see them.
    env -u WAYLAND_DISPLAY "$dir/tack" > /dev/null 2>&1 &
    pid=$!
    while :; do
        windows=$(xdotool search --onlyvisible --pid "$pid" 2> /dev/null | wc -l || true)
        if [[ -z $first ]] && ((windows >= 1)); then first=$(($(now_ms) - start)); fi
        ((windows >= open + 1)) && break
        if (($(now_ms) - start > 20000)); then
            kill "$pid"; rm -rf "$dir"; echo "Tack showed no windows in 20 s" >&2; exit 2
        fi
        sleep 0.01
    done
    # Let the windows finish their first frames, then measure at rest.
    sleep 3
    local before after memory
    before=$(cpu_ms "$pid")
    sleep 5
    after=$(cpu_ms "$pid")
    memory=$(memory_mb "$pid")
    kill "$pid"
    wait "$pid" 2> /dev/null || true
    rm -rf "$dir"
    echo "$first $memory $((after - before))"
}

failed=0
# Print a measurement and whether it is within its budget.
check() {
    local name=$1 value=$2 budget=$3 unit=$4 verdict=ok
    if awk -v value="$value" -v budget="$budget" 'BEGIN { exit !(value > budget) }'; then
        verdict="OVER BUDGET"
        failed=1
    fi
    printf '%-34s %8s %-3s (budget %s %s)  %s\n' "$name" "$value" "$unit" "$budget" "$unit" \
        "$verdict"
}

read -r startup base_memory idle_list < <(measure_run 0)
read -r _ notes_memory idle_notes < <(measure_run "$open_notes")
per_note=$(awk -v a="$notes_memory" -v b="$base_memory" -v n="$open_notes" \
    'BEGIN { printf "%.2f", (a - b) / n }')
size=$(awk -v bytes="$(stat -c %s "$exe")" 'BEGIN { printf "%.2f", bytes / 1048576 }')

check "Start to first window" "$startup" "$startup_budget_ms" ms
check "Memory, list window only" "$base_memory" "$base_memory_budget_mb" MB
check "Memory per open note ($open_notes open)" "$per_note" "$note_memory_budget_mb" MB
check "CPU while idle for 5 s" "$((idle_list > idle_notes ? idle_list : idle_notes))" \
    "$idle_cpu_budget_ms" ms
check "Program size" "$size" "$size_budget_mb" MB
exit "$failed"
