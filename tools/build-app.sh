#!/usr/bin/env bash
# Build the installable desktop app for this machine, in one command.
#
#   tools/build-app.sh            # installers for this OS (release build)
#   tools/build-app.sh --debug    # faster, unoptimised build
#
# Output: target/release/bundle/ (target/debug/bundle/ with --debug).
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
export PATH="$HOME/.cargo/bin:$PATH"

need() {
  command -v "$1" >/dev/null 2>&1 || { echo "missing: $1 ($2)" >&2; exit 1; }
}
need cargo "install Rust from https://rustup.rs"
need node "install Node 24 or newer"
need npm "install Node 24 or newer"
need wasm-bindgen "cargo install wasm-bindgen-cli --version 0.2.130 --locked"

node_major="$(node -p 'process.versions.node.split(".")[0]')"
if [ "$node_major" -lt 24 ]; then
  echo "Node 24 or newer is required (found $(node --version))." >&2
  exit 1
fi

# The editor's Markdown parser is a WASM module built from source.
if command -v rustup >/dev/null 2>&1; then
  rustup target add wasm32-unknown-unknown >/dev/null
fi

if [ "$(uname -s)" = "Linux" ] && command -v pkg-config >/dev/null 2>&1 \
  && ! pkg-config --exists webkit2gtk-4.1; then
  cat >&2 <<'EOF'
missing: WebKitGTK 4.1 development files. On Debian or Ubuntu:
  sudo apt-get install build-essential curl file libayatana-appindicator3-dev \
    libssl-dev libwebkit2gtk-4.1-dev libxdo-dev librsvg2-dev wget
EOF
  exit 1
fi

cd "$root/app"
npm ci
# `tauri build` runs `npm run build` (which builds the WASM module first), then bundles.
npm run tauri -- build "$@"

echo
echo "Installers:"
find "$root/target" -path '*/bundle/*' -not -path '*/tools/*' -type f \
  \( -name '*.deb' -o -name '*.rpm' -o -name '*.AppImage' -o -name '*.dmg' \
     -o -name '*.msi' -o -name '*-setup.exe' \) -print
