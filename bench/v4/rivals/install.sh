#!/bin/bash
# install.sh <dir>: the rivals, from their official releases, checked by digest. Needs the network;
# nothing else here does. About 1.9 GB, of which 548 MB for the model of `jscpd --semantic`.
set -euo pipefail
mkdir -p "$1"; cd "$1"; here=$PWD
get() { # name url sha256
  mkdir -p "$1"; curl -fsSL --retry 5 -o "$1/.archive" "$2"
  echo "$3  $1/.archive" | sha256sum -c --quiet
}
unpack() { [ -e "$1/.done" ] && return; get "$@"; tar xzf "$1/.archive" -C "$1" --no-same-owner; rm "$1/.archive"; touch "$1/.done"; }
G=https://github.com
unpack jscpd $G/kucherenko/jscpd/releases/download/v5.4.4/jscpd-linux-x64-gnu.tar.gz 14c45e3a679b358548d7c27b2c495bb24cd11bd2619b65cbe4dacffca9655941
unpack dupehound $G/Rafaelpta/dupehound/releases/download/v0.1.2/dupehound-x86_64-unknown-linux-gnu.tar.gz 05c86a8a88733eb31d74739a9ac432701ca30559b92375373f8ee400d2d0b9d4
unpack fossil $G/yfedoseev/fossil-mcp/releases/download/v0.1.8/fossil-mcp-linux-x86_64-0.1.8.tar.gz fe5c4a2d173c0b904c6cc5fd79e30a6c24c4f0ae226ac612ae4a5bdc11234961
unpack cbm $G/DeusData/codebase-memory-mcp/releases/download/v0.13.0/codebase-memory-mcp-linux-amd64-portable.tar.gz 1d5faa15a19db9237fc5ccba5820f9c8c097b9e5001e28e99df7af98614c7681
unpack jre $G/adoptium/temurin21-binaries/releases/download/jdk-21.0.13.1%2B2/OpenJDK21U-jre_x64_linux_hotspot_21.0.13.1_2.tar.gz 18f44fab9065217f3ba61d0eef8a7b5f3c3713aa7293001b0d4ac10ede3850f0
ln -sfn jdk-21.0.13.1+2-jre jre/current
if [ ! -e pmd/.done ]; then
  get pmd $G/pmd/pmd/releases/download/pmd_releases/7.30.0/pmd-dist-7.30.0-bin.zip 14fbf34dbcb51e895e27c33898cd6d7e9d028b1cc22ae23a5e8b100f7538446e
  python3 -I -c 'import zipfile; zipfile.ZipFile("pmd/.archive").extractall("pmd")'
  chmod +x pmd/pmd-bin-7.30.0/bin/pmd; rm pmd/.archive; touch pmd/.done
fi
for tool in semble==0.9.2 semgrep==1.190.0; do
  name=${tool%%=*}
  [ -e "$name/.done" ] && continue
  python3 -m venv "$name" 2>/dev/null || uv venv -q -p python3.13 "$name"
  if [ -x "$name/bin/pip" ]; then "$name/bin/pip" install -q --only-binary :all: "$tool"; else uv pip install -q -p "$name/bin/python" --only-binary :all: "$tool"; fi
  touch "$name/.done"
done
mkdir -p cache/home
# The embedding models: semble's two, then jscpd's, which checks its own digest.
quiet="env -i PATH=/usr/bin:/usr/local/bin:/bin HOME=$here/cache/home HF_HUB_DISABLE_TELEMETRY=1 HF_HUB_DISABLE_PROGRESS_BARS=1"
for model in blink-code-16M-int8 shimmer; do
  [ -e cache/$model/README.md ] || $quiet HF_HOME="$here/cache/hf" semble/bin/python -I -c \
    "from huggingface_hub import snapshot_download as get; get('minishlab/$model', local_dir='cache/$model')"
done
[ -d cache/jscpd/models ] || $quiet JSCPD_CACHE_DIR="$here/cache/jscpd" jscpd/jscpd --semantic-download
echo "the rivals are in $here"
