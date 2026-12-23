#!/bin/sh
# Install sci: the binary of this machine from the GitHub release, checked against
# the release's SHA256SUMS, then the learned models of the chosen depth.
#
#   curl -fsSL https://codequal.jpesquet.tech/install.sh | sh
#   curl -fsSL https://codequal.jpesquet.tech/install.sh | sh -s -- --depth 2
#
#   --depth 0|1|2    models to install (default 1: 3 MB; 2 adds the 509 MB code encoder)
#   --version X.Y.Z  release to install (default: the one this script was published with)
#   --dir <path>     where the binary goes (default ~/.local/bin)
#   --from <path>    a directory that already holds the release files (offline install)
#
# Nothing else is changed: no shell profile is edited, no service is started.
set -eu

version=3.2.0
depth=1
dir="${HOME}/.local/bin"
from=""
repository="spreadzenox/semantic-codequal-mcp"

usage() {
  cat <<'EOF'
Install sci: the binary of this machine, then the learned models of the chosen depth.
  --depth 0|1|2    models to install (default 1: 3 MB; 2 adds the 509 MB code encoder)
  --version X.Y.Z  release to install
  --dir <path>     where the binary goes (default ~/.local/bin)
  --from <path>    a directory that already holds the release files (offline install)
EOF
}

while [ $# -gt 0 ]; do
  case "$1" in
    --depth) depth="${2:?--depth needs a value}"; shift 2 ;;
    --version) version="${2:?--version needs a value}"; shift 2 ;;
    --dir) dir="${2:?--dir needs a value}"; shift 2 ;;
    --from) from="${2:?--from needs a value}"; shift 2 ;;
    -h|--help) usage; exit 0 ;;
    *) echo "install.sh: unknown option $1" >&2; exit 2 ;;
  esac
done
case "$depth" in 0|1|2) ;; *) echo "install.sh: --depth must be 0, 1 or 2" >&2; exit 2 ;; esac

case "$(uname -s)-$(uname -m)" in
  Linux-x86_64) target=x86_64-unknown-linux-gnu ;;
  Linux-aarch64|Linux-arm64) target=aarch64-unknown-linux-gnu ;;
  Darwin-arm64) target=aarch64-apple-darwin ;;
  Darwin-x86_64) target=x86_64-apple-darwin ;;
  *) echo "install.sh: no sci release for $(uname -s) $(uname -m); build it with cargo instead" >&2; exit 2 ;;
esac

base="https://github.com/${repository}/releases/download/v${version}"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT INT TERM

# fetch <file name>: put one release file in the work directory.
fetch() {
  if [ -n "$from" ]; then
    cp "$from/$1" "$work/$1"
  else
    curl --fail --location --silent --show-error --proto '=https' --retry 3 \
      --output "$work/$1" "$base/$1"
  fi
}

digest() {
  if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1"; else shasum -a 256 "$1"; fi | awk '{print $1}'
}

archive="sci-${target}.tar.gz"
echo "sci ${version} for ${target}"
fetch "$archive"
fetch SHA256SUMS
expected="$(awk -v name="$archive" '$2 == name || $2 == "*" name {print $1}' "$work/SHA256SUMS")"
actual="$(digest "$work/$archive")"
if [ -z "$expected" ] || [ "$expected" != "$actual" ]; then
  echo "install.sh: checksum mismatch for $archive, nothing installed" >&2
  exit 1
fi
tar -xzf "$work/$archive" -C "$work"
mkdir -p "$dir"
# Rename into place so a running sci keeps its old file until it exits.
cp "$work/sci" "$dir/.sci.new"
chmod 755 "$dir/.sci.new"
mv "$dir/.sci.new" "$dir/sci"
echo "installed $dir/sci ($("$dir/sci" --version))"

if [ "$depth" != 0 ]; then
  if [ -n "$from" ]; then
    "$dir/sci" models install "$from/sci-models-depth1.tar.gz"
    if [ "$depth" = 2 ]; then "$dir/sci" models install "$from/sci-models-depth2.tar.gz"; fi
  else
    "$dir/sci" models install --depth "$depth"
  fi
fi

case ":${PATH}:" in
  *":$dir:"*) ;;
  *) echo "Add $dir to your PATH to call sci by name." ;;
esac
echo "Next, in your repository:  sci init --client claude   (or codex, cursor, opencode)"
