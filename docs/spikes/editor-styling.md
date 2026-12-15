# W2a editor styling probe (D102)

The harness is in `app/spikes/editor-styling/`; it uses a real CodeMirror
`EditorView` and the production `noteEditorExtensions`. It is not a shipped
feature. The Windows run used the actual Tauri WebView2 host with Edge runtime
158.0.4370.61, a dedicated WebView2 profile, and isolated app-data paths; the
probe page opened no vault. Results are per D107. The earlier standalone Edge
run is diagnostic only and is not counted as a platform result.

| Criterion | Windows Tauri WebView2 | macOS WKWebView | Linux WebKitGTK |
|---|---|---|---|
| 1. Layer precedence | **pass** — layered editor and user-override `white-space` rules both lost to CodeMirror's unlayered `break-spaces`; the later user-override color won on an app-owned decoration class without `!important`. | **pass** — `break-spaces` won over the layered rules, and the user-override color won on the app class | **pass** — `break-spaces` won over the layered rules; the user-override color won on the app class (6 of 6 runs) |
| 2. Reach of custom properties | **pass** — production extension token values reached editor background/text, font size/family, line height, cursor, selection, and completion popup. A probe-only theme extension demonstrated token styling for gutters and active line; pane-local surface/text tokens reached its editor. | **pass** — every probed token value reached the editor, gutters, cursor, selection, active line, and completion popup | **pass** — every probed token reached the editor, cursor, selection and completion popup (6 of 6 runs) |
| 3. Switching without app writes | **pass** — view states stayed stable; no app-originated writes or `.cm-line` descendant style mutations. Current `.cm-content` keys were `{tab-size}` (allowlist: `padding-top`, `padding-bottom`, `min-height`, `tab-size`, `height`); one transient CodeMirror viewport `height` change was cleared before observer delivery, and an unchanged `tab-size: 4px` serialization was a no-op. Three CDP trials per switch each recorded one `UpdateLayoutTree`: median duration 2.603/2.219 ms (theme/density, 100 lines) and 2.407/2.297 ms (theme/density, 10,000 lines). | **pass** — view states stayed stable, with no `.cm-line` descendant or other editor style mutations; `.cm-content` keys stayed on the allowlist | **partial** — no `.cm-line` or other editor style writes and `.cm-content` keys on the allowlist in all 6 runs; in 1 of 6 runs an editor's `EditorState` changed during the switch, so that run failed the stable-state check. No recalculation count was taken |
| 4. App classes on decorations | **pass** — line and mark decoration classes were styled in `@layer editor`. The line's background conflicts with CodeMirror's active-line background; the winning route was the CodeMirror theme extension, not a layered built-in-class override. | **pass** — line and mark decoration classes were styled | **pass** — line and mark decoration classes were styled (6 of 6 runs) |
| 5. Pane-root scope | **pass** — custom properties set on `.pane-root` reached its editor and overrode inherited root tokens. Nested-transclusion isolation remains a W2b test, as specified. | **pass** — a `.pane-root` token set reached its editor | **pass** — a `.pane-root` token set reached its editor (6 of 6 runs) |

The Windows Tauri WebView2 probe passed all five criteria under revised D23.
The inline-style observer checked current `.cm-content` keys against the
allowlist, saw no `.cm-line` descendant mutations, allowed the transient
CodeMirror viewport height change, and logged the identical `tab-size`
serialization as a no-op. No app-originated editor style write was observed.
The theme/density commands update root attributes and notify size-sensitive
virtualizers.
Screenshots in light and dark root themes were inspected in the actual Tauri
window. W2a is verified on Windows and macOS under D107.

The macOS run was on 2026-12-14, macOS 27.0.1 arm64, in the Tauri WKWebView:
`npx tauri dev --no-watch --config spikes/editor-styling/tauri.spike.json` from
`app/`, with the result posted to the ignored
`app/spikes/stage-4/results/editor-styling.json`. No screenshot was inspected
and no style recalculation count was taken on macOS.

The Linux run was on 2026-12-15: WebKitGTK 2.52.6 (Ubuntu 24.04 package
`libwebkit2gtk-4.1-0`, the library Tauri links on Linux) in a standalone
WebKitGTK WebView under Xvfb, loading `spikes/editor-styling/index.html` from
`npx vite` in `app/`. It was not the Tauri app, and no screenshot was inspected.
The harness ran six times with the shipped W2a line-box rules and once without
them; criterion 3 failed its stable-state check in one of the six, which is why
that cell is `partial` rather than `pass`.

