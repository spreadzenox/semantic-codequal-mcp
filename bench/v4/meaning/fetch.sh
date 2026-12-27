#!/bin/bash
# fetch.sh <repo> <branch> <lang> <out.zst>: functions of one repository; nothing else is kept.
# MEANING_CORPUS: the example of that name of sci-engine, built.
set -u
out=$4; [ -e "$out" ] && exit 0
d=$(mktemp -d ${TMPDIR:-/tmp}/meaning.XXXX); trap 'rm -rf $d' EXIT
curl -sfL --max-time 90 --max-filesize 60000000 -A generic "https://codeload.github.com/$1/tar.gz/$2" -o $d/x.tgz || exit 1
mkdir $d/r; tar xzf $d/x.tgz -C $d/r --strip-components=1 --no-same-owner 2>/dev/null
rm $d/x.tgz; find $d/r -type l -delete
set -o pipefail; GIT_CEILING_DIRECTORIES=$d nice -n 15 timeout 120 "${MEANING_CORPUS:-./meaning_corpus}" $d/r 4000 | zstd -q -f -6 -T1 -o $out.part && mv $out.part $out
