#!/bin/sh
# cage.sh <tools> <tree> <out> <command...>: run a tool without network and without our home.
# It sees /mnt/tools and /mnt/tree (read only, unless RW=1) and /mnt/out; user namespaces, no root needed.
# /tmp is its own too: codebase-memory keeps a daemon there, that two runs would share.
exec env -i RW="$RW" PATH=/usr/bin:/bin LANG=C.UTF-8 unshare -rnm /bin/sh -c '
set -e
mount -t tmpfs -o mode=755 tmpfs /mnt; mkdir /mnt/tools /mnt/tree /mnt/out
mount --bind "$1" /mnt/tools; mount -o remount,ro,bind /mnt/tools
mount --bind "$2" /mnt/tree; [ -n "$RW" ] || mount -o remount,ro,bind /mnt/tree
mount --bind "$3" /mnt/out; mount -t tmpfs tmpfs /home; mount -t tmpfs -o mode=1777 tmpfs /tmp
export HOME=/mnt/out TMPDIR=/mnt/out; cd /mnt/tree; shift 3; exec "$@"' sh "$@"
