#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
rustc --edition=2021 --crate-type=lib --crate-name app "$ROOT/src/lib.rs" -o "$TMP/libapp.rlib"
rustc --edition=2021 --test "$ROOT/tests/run.rs" --extern app="$TMP/libapp.rlib" -L "$TMP" -o "$TMP/tests"
"$TMP/tests"
