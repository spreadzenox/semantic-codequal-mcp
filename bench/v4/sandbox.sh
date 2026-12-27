#!/usr/bin/env bash
# sandbox.sh <root> <repo dir> <home dir> <python env or -> <tools dir> <gateway socket or -> <command…>
#
# Runs a command in its own user, mount, pid and network namespaces: no network but the model
# gateway, no file of the host but the system's programs (read only), the repository on /work,
# a throwaway home, and the tools of the arm on /tools. <root> is an empty directory.
# LEND=<file> in the environment is bound over .codex/auth.json of that home: lent, never copied.
set -eu
if [ "${IN_SANDBOX:-}" != 1 ]; then
  exec env -i PATH=/usr/bin:/bin:/usr/sbin:/sbin LEND="${LEND:-}" IN_SANDBOX=1 unshare -rmnpiu --fork --kill-child "$0" "$@"
fi
root=$1 repo=$2 home=$3 env=$4 tools=$5 door=$6
shift 6
mount -t tmpfs -o size=64m,mode=755 none "$root"
cd "$root"
mkdir -p usr etc proc dev tmp work home/agent env tools run
mount --rbind -o ro /usr usr
mount -o remount,bind,ro usr
for d in bin sbin lib lib64; do ln -s "usr/$d" "$d"; done
printf 'root:x:0:0:agent:/home/agent:/bin/bash\n' > etc/passwd
printf 'root:x:0:\n' > etc/group
printf '127.0.0.1 localhost\n' > etc/hosts
cp -L /etc/ld.so.cache etc/
[ -d /etc/alternatives ] && cp -rP /etc/alternatives etc/
mkdir -p etc/ssl && cp -rL /etc/ssl/certs etc/ssl/ 2>/dev/null || true
for n in null zero random urandom full tty; do touch dev/$n; mount --bind /dev/$n dev/$n; done
mkdir dev/shm; mount -t tmpfs -o size=256m none dev/shm
ln -s /usr/share/zoneinfo/UTC etc/localtime; echo Etc/UTC > etc/timezone
ln -s /proc/self/fd dev/fd; ln -s /proc/self/fd/1 dev/stdout; ln -s /proc/self/fd/2 dev/stderr
mkdir -p "$home/.tmp"
mount --bind "$home/.tmp" tmp
mount --bind "$repo" work
mount --bind "$home" home/agent
[ -z "$LEND" ] || { touch "$home/.codex/auth.json"; mount --bind "$LEND" home/agent/.codex/auth.json; }
[ "$env" = - ] || { mount --bind "$env" env; mount -o remount,bind,ro env; }
[ "$tools" = - ] || { mount --bind "$tools" tools; mount -o remount,bind,ro tools; }
ip link set lo up
if [ "$door" != - ]; then
  touch run/door; mount --bind "$door" run/door
fi
mount -t proc proc proc
mkdir .old; pivot_root . .old; umount -l /.old; rmdir /.old
mount -o remount,ro / 2>/dev/null || true
cd /work
if [ "$door" != - ]; then
  /usr/bin/socat TCP-LISTEN:4000,bind=127.0.0.1,fork,reuseaddr UNIX-CONNECT:/run/door &
  for _ in $(seq 50); do (exec 3<>/dev/tcp/127.0.0.1/4000) 2>/dev/null && break; sleep 0.05; done
fi
path=/usr/bin:/bin:/usr/sbin
[ "$env" = - ] || path=/env/bin:$path
exec env -i HOME=/home/agent PATH="$path" LANG=C.UTF-8 TERM=dumb USER=agent PYTHONDONTWRITEBYTECODE=1 \
  GIT_AUTHOR_NAME=agent GIT_AUTHOR_EMAIL=agent@localhost GIT_COMMITTER_NAME=agent GIT_COMMITTER_EMAIL=agent@localhost \
  "$@"
