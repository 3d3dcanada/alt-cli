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
# Relative names mean the folder you are in, not the one the script goes to.
absolute() { case "$1" in /*) echo "$1" ;; *) echo "$PWD/$1" ;; esac }
home="$(absolute "${ALT_TRIAL:-$HOME/alt-trial}")"
[ -z "${ALT_BINARY:-}" ] || ALT_BINARY="$(absolute "$ALT_BINARY")"
cd "$(dirname "$0")/.."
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

command -v python3 > /dev/null || echo "python3 is missing. Everything opens without it, but the practice project's check needs it."
"$ALT_BINARY" build-info > "$report/build.txt" 2>&1 || true
# The practice project has one small bug, a check that shows it, and undo.
[ -s "$home/practice.json" ] || alt practice > "$home/practice.json"
project="$(sed -n 's/^ *"project": "\(.*\)",\{0,1\}$/\1/p' "$home/practice.json")"
if [ ! -d "$project" ]; then
    echo "The practice project is gone. Delete $home/practice.json and run this again."
    exit 1
fi
cd "$project"
alt hardware > "$report/hardware.txt" 2>&1 || true
# With nothing connected yet this lists what is missing; that is no failure of the trial.
alt doctor --all 2>&1 | tee "$report/check.txt" || true
echo
echo "Saved in $report. It names your folders and sources; read it before you share it."
[ "${1:-}" = "--check" ] && exit 0
echo "Opening Alt. docs/PC_TRIAL.md says what to try, in order."
sleep 2
exec "$ALT_BINARY" --data-dir "$state"
