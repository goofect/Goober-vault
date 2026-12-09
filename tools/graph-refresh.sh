#!/bin/sh
# Rebuilds the graph from scratch with no model (tools/graph-rebuild.py): the code, the docs, and the
# app's layer (Tauri commands, CSS variables) together, in a couple of seconds, zero tokens.
# Run it after code changes. To run it after every commit, add this line to .git/hooks/post-commit:
#   (tools/graph-refresh.sh >/dev/null 2>&1 &)
set -e
cd "$(git rev-parse --show-toplevel)"

# One refresh at a time: a second waits for its turn instead of racing the first.
lock=graphify-out/.refresh.lock
mkdir -p graphify-out
i=0
while ! mkdir "$lock" 2>/dev/null; do
  i=$((i + 1))
  [ $i -gt 120 ] && rm -rf "$lock" # a lock left by a killed run
  sleep 1
done
trap 'rmdir "$lock" 2>/dev/null' EXIT

py=python3
[ -f graphify-out/.graphify_python ] && py=$(cat graphify-out/.graphify_python)
# --model: first let Gemini read the docs that changed since their last reading (tools/model_pass.py, costs tokens).
if [ "$1" = "--model" ]; then
  "$py" tools/model_pass.py || echo "model pass failed: rebuilding without it" >&2
fi
"$py" tools/graph-rebuild.py >graphify-out/refresh.log 2>&1 || { echo "rebuild failed: graphify-out/refresh.log" >&2; exit 1; }
grep '^graph:' graphify-out/refresh.log
