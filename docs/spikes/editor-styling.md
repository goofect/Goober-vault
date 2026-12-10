# W2a editor styling probe (D102)

The standalone harness is in `app/spikes/editor-styling/`; it uses a real
CodeMirror `EditorView` and the production `noteEditorExtensions`. It is not a
shipped feature. Results below are from Edge 158.0.4370.61 on Windows in a
standalone headless browser. The Edge engine version matches the installed
WebView2 runtime, but this run did **not** use the app's Tauri WebView2 host.

| Criterion | Edge 158 standalone (Windows) | Tauri WebView2 | macOS WKWebView | Linux WebKitGTK |
|---|---|---|---|---|
| 1. Layer precedence | **pass** — layered editor and user-override `white-space` rules both lost to CodeMirror's unlayered `break-spaces`; the later user-override color won on the probe-owned class without `!important`. | not run — embedded host unavailable | not run | not run |
| 2. Reach of custom properties | **pass** — production extension token values reached editor background/text, font size/family, line height, cursor, selection, and completion popup. A probe-only theme extension demonstrated token styling for gutters and active line; pane-local surface/text tokens reached the nested editor. | not run — embedded host unavailable | not run | not run |
| 3. Switching without writes | **fail** — view states stayed stable, but two inline `style` mutations were observed on `.cm-content`: an unchanged `tab-size: 4px` write and removal of `height: 2239.06px` on the long editor. CDP `UpdateLayoutTree` trace count: 1 for each theme and density switch with the 100-line editor visible, and 1 for each with the 10,000-line editor visible. Durations were 1.263/1.234 ms (100 lines) and 0.856/1.092 ms (10,000 lines). | not run — embedded host unavailable | not run | not run |
| 4. App classes on decorations | **pass** — line and mark decoration classes were styled in `@layer editor`. The line's background conflicts with CodeMirror's active-line background; the winning route was the CodeMirror theme extension, not a layered built-in-class override. | not run — embedded host unavailable | not run | not run |
| 5. Pane-root scope | **pass** — custom properties set on `.pane-root` reached its editor and overrode inherited root tokens. Nested-transclusion isolation remains a W2b test, as specified. | not run — embedded host unavailable | not run | not run |

**D23 is reopened per D102. Stop W2a.2 here; do not work around the inline
writes by styling CodeMirror built-in classes.** The failure is from standalone
Edge 158.0.4370.61 (the installed WebView2 engine version), not the app's
embedded Tauri WebView2. That host and WKWebView/WebKitGTK remain `not run`; no
result is inferred for them. Screenshots in both root themes were inspected
from the standalone probe page; they are not app-window screenshots. A
recorded decision is needed before changing the styling approach or proceeding
with Stage 3 editor styling.
