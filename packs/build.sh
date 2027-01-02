#!/bin/bash
# Rebuilds the packs of the binary and THIRD-PARTY.md from the official releases.
#
#     packs/build.sh [directory for the declarations, about 400 MB]
#
# Needs Python 3.12, cargo and the network. The versions are pinned in each script;
# nothing that is fetched is run. `cargo run --example pack` says what is kept of it.
set -euo pipefail
cd "$(dirname "$0")/.."
stubs=${1:-target/declarations}
mkdir -p "$stubs"
cargo build --release -p sci-engine --example pack
cargo build --release -p sci-resolve --example gem_rbs
cargo build --release -p sci-lang-swift --example declare
cargo build --release -p sci-libs --example standard
built=${CARGO_TARGET_DIR:-target}/release/examples
# Again when a server does not answer.
build() {
    for wait in 10 60 300; do
        python3 -I "packs/$1.py" "${@:2}" && return
        sleep $wait
    done
    return 1
}

build c "$stubs/c"
build go "$stubs/go"
build typescript "$stubs/typescript"
build python "$stubs/python"
build csharp "$stubs/csharp"
build csharp "$stubs/csharp" --net 8
build java "$stubs/java"
build kotlin "$stubs/kotlin"
build jvm "$stubs/jvm"
build php "$stubs/php" --cache "$stubs/php-src"
build php "$stubs/php-testing" --cache "$stubs/php-src" --pack testing
build php "$stubs/php-laravel" --cache "$stubs/php-src" --pack laravel
build ruby "$stubs/ruby" --writer "$built/gem_rbs"
build rust all "$stubs/rust"
build swift "$stubs/swift" --declare "$built/declare"

"$built/pack" "$stubs" crates/sci-engine/packs
# What `sci-libs` searches. `calls.json`: how many of 2,134 packages and 90 projects call each function,
# counted by `sci-libs/examples/uses.rs` on what `bench/v4/libs/fetch.py` fetched, then `bench/v4/libs/called.py`.
build standard "$stubs" "$stubs/standard"
mkdir -p "$stubs/standard/out"
"$built/standard" "$stubs" "$stubs/standard" "$stubs/standard/out" packs/standard/calls.json packs/standard/asked.txt
cp "$stubs"/standard/out/*.bin crates/sci-libs/std/
# The vectors beside them (`std/*.near`) follow the order of the functions: make them again with `bench/v4/libs/near`.
build notice "$stubs" > THIRD-PARTY.md
ls -l crates/sci-engine/packs
