#!/bin/bash
# run.sh <sci binary> [work dir]: the whole comparison, for the binary given.
#
# The rivals do not change: their answers and their times are kept in the work dir and in
# results/, and only sci runs again (under an hour on the small shared machine). A new work dir runs
# everyone: many hours there, most of them for `jscpd --semantic`.
# What the new sci says and nobody has judged yet is listed at the end: the tables count only
# judged pairs. FAST=1 leaves the times out. Heavy steps go through $CAP (capped.sh when it is there).
set -euo pipefail
cd "$(dirname "$0")"
cache=~/.cache/sci-bench; work=${2:-$cache/rivals}; out=results
[ -x "${1:?usage: run.sh <sci binary> [work dir]}" ] || { echo "not a program: $1" >&2; exit 2; }
mkdir -p "$out" "$work/sci"
[ -x $cache/capped.sh ] && CAP="$cache/capped.sh 2500M" || CAP=
[ -e "$work/jscpd/.done" ] || ./install.sh "$work"
cp -f "$1" "$work/sci/sci"
sha256sum "$1" | cut -c1-16 > "$out/sci.sha256"
[ -d "$work/trees" ] || python3 trees.py
[ -e "$work/rewrites/questions.json" ] || python3 rewrites.py build $cache/search $cache/dev "$work/rewrites"
unseen=$work/unseen; mkdir -p "$unseen" "$work/clean"
[ -d "$unseen/trees" ] || python3 unseen.py fetch "$unseen"
[ -e "$work/clean/unseen" ] || ln -s ../unseen/trees "$work/clean/unseen"
cp -f unseen-questions.json "$unseen/questions.json"
# The smaller repository of each language and both in Python: twenty minutes each for this one.
slow=(python/rentruewang__bocoel python/batiste__django-page-cms go/drone__drone-go php/travisghansen__kubernetes-pfsense-controller
  typescript/nivandres__intl-t rust/adriangb__pgpq javascript/svgdotjs__svgdom cpp/ml-explore__mlx-c c/NabuCasa__silabs-firmware-builder
  csharp/container-desktop__container-desktop ruby/nats-io__nats-pure.rb)

echo "== the rivals, where an answer is missing"
$CAP python3 scan.py "$work" "$work/trees" "$work/raw" --skip sci
$CAP python3 rewrites.py run "$work" "$work/rewrites" "$work/raw2" --few --skip sci "sci, words"
$CAP python3 scan.py "$work" "$work/clean" "$work/raw-clean" --chosen --only jscpd "PMD CPD" codebase-memory
$CAP python3 rewrites.py run "$work" "$unseen" "$unseen/raw" --only semble "semble, words" codebase-memory "codebase-memory, words" "codebase-memory, as text"
$CAP python3 rewrites.py run "$work" "$unseen" "$unseen/raw" --only "jscpd --mcp, low bars" --repos "${slow[@]}"
echo "== sci"
$CAP python3 scan.py "$work" "$work/trees" "$work/raw" --only sci --again
$CAP python3 rewrites.py run "$work" "$work/rewrites" "$work/raw2" --only sci "sci, words" --again --jobs 2
$CAP python3 scan.py "$work" "$work/clean" "$work/raw-clean" --chosen --only sci --again
$CAP python3 rewrites.py run "$work" "$unseen" "$unseen/raw" --only sci "sci, words" --again --jobs 2

echo; echo "# 1. Duplicated code in a repository"
[ -e settings.json ] || python3 evaluate.py tune "$work/raw" "$work/trees" $cache/pairs > "$out/settings.md"
python3 evaluate.py report "$work/raw" "$work/trees" "$out/duplicates.json" | tee "$out/duplicates.md"
echo; python3 newer.py clean "$work/raw" "$work/trees" "$work/raw-clean" "$work/clean" "$out/clean.json" | tee "$out/clean.md"
echo; python3 newer.py bars "$work/raw" "$work/trees" "$work/raw-clean" "$work/clean" "$out/bars.json" | tee "$out/bars.md"
echo; echo "# 2. Functions rewritten blind"
python3 unseen.py report "$unseen" "$1" "$out/unseen.json" | tee "$out/unseen.md"; echo
python3 rewrites.py report "$work/rewrites" "$work/raw2" "$out/rewrites.json" | tee "$out/rewrites.md"
if [ -z "${FAST:-}" ]; then
  echo; echo "# 3. Asked at the time of the edit"
  [ -e "$out/before.json" ] && only="--only sci" || only=
  $CAP python3 before.py "$work" $cache/dev "$work/before" "$out/before.json" --rounds 2 $only | tee "$out/before.md"
  echo; echo "# The cost of a report"
  [ -e "$out/cost.json" ] && only="--only sci" || only=
  $CAP python3 cost.py "$work" "$work/trees" "$work/cost" "$out/cost.json" $only | tee "$out/cost.md"
fi
echo; python3 evaluate.py sample "$work/raw" "$work/trees" "$work/judging"
python3 newer.py sheets "$work/raw" "$work/trees" "$work/raw-clean" "$work/clean" "$work/judging-unseen"
