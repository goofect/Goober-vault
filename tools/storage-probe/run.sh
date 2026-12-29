#!/bin/sh
# Runs the D50/D65 storage probe against a real network mount (macOS only).
#
#   sh tools/storage-probe/run.sh
#
# Serves target/storage-probe/share over WebDAV on 127.0.0.1 with tools/storage-probe/dav.py
# (Python standard library only), mounts it with mount_webdav, runs
# session::tests::storage_detection_platform_probe with NOTES_STORAGE_PROBE_NETWORK_DIR set,
# then unmounts and stops the server. NOTES_STORAGE_PROBE_SYNC_PATH and
# NOTES_STORAGE_PROBE_PLACEHOLDER_FILE pass through when set. Results go in
# docs/spec/storage-and-sync.md.
#
# The app running this (Terminal, VS Code, ...) needs Network Volumes access in
# System Settings > Privacy & Security > Files & Folders, or every read and write on
# the mount fails with "Operation not permitted".
set -eu

root=$(cd "$(dirname "$0")/../.." && pwd)
work="$root/target/storage-probe"
port="${NOTES_DAV_PORT:-18734}"
mkdir -p "$work/share" "$work/mnt"

python3 -I "$root/tools/storage-probe/dav.py" "$work/share" "$port" &
server=$!
cleanup() {
  diskutil unmount "$work/mnt" >/dev/null 2>&1 || umount "$work/mnt" 2>/dev/null || true
  kill "$server" 2>/dev/null || true
}
trap cleanup EXIT INT TERM

tries=0
until curl -s -o /dev/null -X OPTIONS "http://127.0.0.1:$port/"; do
  tries=$((tries + 1))
  [ "$tries" -ge 50 ] && { echo "WebDAV server did not start on port $port" >&2; exit 1; }
  sleep 0.1
done

/sbin/mount_webdav -S -v notes-probe "http://127.0.0.1:$port/" "$work/mnt"
mount | grep -F "$work/mnt"

cd "$root"
PATH="$HOME/.cargo/bin:$PATH" NOTES_STORAGE_PROBE_NETWORK_DIR="$work/mnt" \
  cargo test -p notes-core --lib storage_detection_platform_probe -- --ignored --nocapture
