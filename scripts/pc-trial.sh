#!/usr/bin/env bash
# Build this checkout and try it on your own computer, apart from the Alt you use now.
#
#   bash scripts/pc-trial.sh            build, check everything, open Alt
#   bash scripts/pc-trial.sh --check    build and check only
#
# Everything it makes is in ~/alt-trial (or $ALT_TRIAL). Your installed Alt, its settings and
# conversations stay as they are. Agents you signed in to elsewhere stay signed in: their
# sign-in belongs to the vendor's program, not to Alt.
set -euo pipefail
cd "$(dirname "$0")/.."
home="${ALT_TRIAL:-$HOME/alt-trial}"
state="$home/state"
report="$home/report-$(date +%Y%m%d-%H%M%S)"
umask 077
mkdir -p "$state" "$report"

if [ -z "${ALT_BINARY:-}" ]; then
    command -v cargo > /dev/null || {
        echo "Rust is missing. Install it from https://rustup.rs, open a new terminal, then run this again."
        exit 1
    }
    echo "Building. The first time takes several minutes."
    CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-4}" cargo build --locked --release
    ALT_BINARY="$PWD/target/release/alt"
fi
alt() { "$ALT_BINARY" --data-dir "$state" "$@"; }

"$ALT_BINARY" build-info > "$report/build.txt" 2>&1 || true
# The practice project has one small bug, a check that shows it, and undo.
[ -s "$home/practice.json" ] || alt practice > "$home/practice.json"
cd "$(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))["project"])' "$home/practice.json")"
alt hardware > "$report/hardware.txt" 2>&1 || true
# With nothing connected yet this lists what is missing; that is no failure of the trial.
alt doctor --all 2>&1 | tee "$report/check.txt" || true
echo
echo "Saved in $report. It names your folders and sources; read it before you share it."
[ "${1:-}" = "--check" ] && exit 0
echo "Opening Alt. docs/PC_TRIAL.md says what to try, in order."
sleep 2
exec "$ALT_BINARY" --data-dir "$state"
