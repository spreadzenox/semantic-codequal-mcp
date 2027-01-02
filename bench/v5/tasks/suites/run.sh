#!/bin/bash
# Do the tests of a repository run without a network? For each line of list.txt: install online, then try offline, in a container.
one() { # repo commit
  local n=${1//\//__}-${2:0:7} w=/tmp/w/${1//\//__}-${2:0:7}; mkdir -p "$w/src" "$w/h"; cd "$w/src" || exit
  git init -q; git fetch -q --depth 1 "https://github.com/$1" "$2" && git checkout -q FETCH_HEAD || { echo "$n not fetched"; return; }
  . "$JOB/kinds.sh"; recipe "$1"
  local box=(docker run --rm --memory 6g -v "$w/src:/work" -v "$w/h:/h" -e HOME=/h -e CI=1 -e RUSTUP_HOME=/h/rustup -e CARGO_HOME=/h/cargo -e GOPATH=/h/go -e BUNDLE_PATH=/h/b -e EnableWindowsTargeting=true -e GIT_CONFIG_COUNT=1 -e GIT_CONFIG_KEY_0=safe.directory -e "GIT_CONFIG_VALUE_0=*" -w /work)
  [ -z "$system" ] || { printf 'FROM %s\nRUN apt-get update -q && apt-get install -yq %s\n' "$image" "$system" | docker build -qt "with-${n,,}" - > /dev/null; image=with-${n,,}; }
  local s=$(date +%s); timeout 1500 "${box[@]}" "$image" bash -c "$install" > "$OUT/$n.install" 2>&1; local i=$?
  timeout 1500 "${box[@]}" --network none "${later:-$image}" bash -c "$try" > "$OUT/$n.log" 2>&1; local t=$?
  echo "$n install=$i tests=$t $(($(date +%s) - s))s | $(grep -aE "$sum" "$OUT/$n.log" | tail -4 | tr '\n' ';' | sed 's/\x1b\[[0-9;]*m//g' | cut -c1-400)" | tee -a "$OUT/results.txt"
  for f in "$OUT/$n.install" "$OUT/$n.log"; do tail -c 20000 "$f" > "$f.t"; mv "$f.t" "$f"; done
  sudo rm -rf "$w"
}
export -f one; export JOB=$PWD/job
xargs -P 2 -L 1 bash -c 'one "$@"' _ < job/list.txt
