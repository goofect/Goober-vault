# W1 interaction probe

The local browser probe uses the app's command palette and CodeMirror
live-preview and hover-preview extensions with a neutral in-memory link
response. It reports command-to-next-task open-state latency over 30 samples and
verifies input focus; first-paint timing is not measured. It then reports the
selected anchor or rectangle path, placement, rectangle reads, Popover API
state, and scroll dismissal.

From `app/`, start `./node_modules/.bin/vite --host 127.0.0.1` and open
`http://127.0.0.1:1420/spikes/w1-overlays/index.html` in the browser being
measured. The results and unmeasured platform rows are in
`docs/spikes/w1-overlays.md`.
