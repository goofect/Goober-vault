# W1 internal-link preview probe

The local browser probe uses the app's CodeMirror live-preview and hover-preview
extensions with a neutral in-memory link response. It reports the selected
anchor or rectangle path, placement, rectangle reads, Popover API state, and
scroll dismissal.

From `app/`, start `./node_modules/.bin/vite --host 127.0.0.1` and open
`http://127.0.0.1:1420/spikes/w1-overlays/index.html` in the browser being
measured. The results and unmeasured platform rows are in
`docs/spikes/w1-overlays.md`.
