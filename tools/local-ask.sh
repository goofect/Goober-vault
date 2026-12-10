#!/bin/sh
# Asks a local model one question, optionally about some files. Output is a hint to check
# against the source, never a result to trust.
#
#   LOCAL_LLM_URL    server base URL, e.g. http://<host>:11434 (required; never commit it)
#   LOCAL_LLM_MODEL  model name (default qwen3-coder:30b)
#   LOCAL_LLM_TIMEOUT  seconds to wait for the whole answer (default 300)
#
# Usage: tools/local-ask.sh "question" [file ...]
set -eu

[ $# -ge 1 ] || { echo "usage: $0 \"question\" [file ...]" >&2; exit 2; }
: "${LOCAL_LLM_URL:?set LOCAL_LLM_URL, for example http://<host>:11434}"
model=${LOCAL_LLM_MODEL:-qwen3-coder:30b}
timeout=${LOCAL_LLM_TIMEOUT:-300}

question=$1
shift
prompt=$question
for file in "$@"; do
  [ -f "$file" ] || { echo "not a file: $file" >&2; exit 2; }
  prompt="$prompt

=== $file ===
$(cat "$file")"
done

body=$(jq -n --arg model "$model" --arg prompt "$prompt" \
  '{model: $model, stream: false, temperature: 0.1,
    messages: [{role: "system", content: "Answer briefly. Cite file paths and line text for every claim. Say \"not found\" when the input does not show it."},
               {role: "user", content: $prompt}]}')

reply=$(curl -sS --connect-timeout 5 --max-time "$timeout" \
  -H 'Content-Type: application/json' -d "$body" \
  "${LOCAL_LLM_URL%/}/v1/chat/completions") || {
  echo "local model unreachable at \$LOCAL_LLM_URL (is the PC awake and the server listening?)" >&2
  exit 1
}
printf '%s' "$reply" | jq -er '.choices[0].message.content' || {
  echo "unexpected reply: $reply" >&2
  exit 1
}
