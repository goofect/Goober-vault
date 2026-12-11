#!/bin/sh
# Type-checks and lints the platform branches for another OS from this machine.
#
#   sh tools/cross-check/run.sh windows   # every workspace crate, x86_64-pc-windows-gnu
#   sh tools/cross-check/run.sh linux     # notes-core and notes-cli, x86_64-unknown-linux-gnu
#
# `cargo clippy` never links, so the C dependencies (bundled SQLite, blake3) and Tauri's
# resource compiler are replaced by stubs in this folder that write empty outputs. That
# proves the Rust code compiles for the target; it does not build or run a binary there.
# The Tauri host is left out for Linux because its build needs the GTK system libraries.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
export PATH="$HOME/.cargo/bin:$here/bin:$PATH"
export CARGO_TARGET_DIR="$root/target/cross"

case "${1:-}" in
  windows)
    target=x86_64-pc-windows-gnu
    var=x86_64_pc_windows_gnu
    set -- --workspace
    ;;
  linux)
    target=x86_64-unknown-linux-gnu
    var=x86_64_unknown_linux_gnu
    set -- -p notes-core -p notes-cli
    ;;
  *)
    echo "usage: sh tools/cross-check/run.sh windows|linux" >&2
    exit 2
    ;;
esac

rustup target list --installed | grep -qx "$target" || rustup target add "$target"
export "CC_$var=$here/stub-cc.sh"
export "AR_$var=/usr/bin/ar"

cd "$root"
cargo clippy "$@" --all-targets --target "$target" -- -D warnings
