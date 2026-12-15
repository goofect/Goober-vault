# W2a theme loader and Live Preview probe

## Theme file contract

The loader accepts the flat Appendix B theme format: a selected file contains
`id`, `name`, and `tokens`. `bindings.json` selects the filename ID, and the
device-local override still takes precedence.

The supported semantic tokens are `--surface-canvas`, `--surface-sidebar`,
`--ink-primary`, `--ink-muted`, `--border-subtle`, and `--color-accent`.
Optional typography tokens are `--text-size` and `--font-text`. Color values
are six-digit sRGB hex strings. Status colors are not themeable.

An unsupported `--color-danger` token produces an invalid-theme diagnostic
and falls back to the base tokens. The inherited status color `--danger` is
not contrast-checked against theme surfaces: it differs between light and dark
appearance and cannot be overridden, so no surface could satisfy both. If a supplied text foreground misses the
threshold, the loader searches up to 1,024 sRGB steps toward black
or white and uses the first passing adjustment. If no candidate passes, the
theme falls back with a contrast diagnostic. Theme files and Markdown are
never modified by loading or contrast adjustment.

The renderer applies `--text-size` and `--font-text` with every other theme token
(2026-12-15). Editor line boxes are fixed lengths that a theme cannot set (22.4px for body lines
in `app/src/features/editor/extensions.ts`, and one length per heading level in
`app/src/styles/editor.css`, at the values the default 14px text already had), so a
theme changes the text without moving a line. They are plain lengths rather than
tokens to keep the startup CSS inside its budget.

## Rendered line-box probe

Open `app/src/features/theme/live-preview-probe.html` in a real browser WebView
served from the app root (`npx vite` from `app/`, then
`/src/features/theme/live-preview-probe.html`). The probe switches between three
themes with different text sizes and font families (14px Arial, 11px monospace,
17px Georgia; on the Linux runs these resolved to Liberation Sans, DejaVu Sans Mono
and DejaVu Serif), moves the cursor to every document line in each, and compares the
rendered `.cm-line` rectangles from `getBoundingClientRect()` with the initial
measurements. It reports the user agent, measured heights, and pass/fail for each
switch and cursor move. The document is a fixed in-memory fixture with all six
heading levels, emphasis, inline code, a link, a list item and a task. Since
2026-12-15 the probe page has no CSS of its own: it measures the app's shipped
rules.

| WebView | Result |
| --- | --- |
| macOS WKWebView | pass (macOS 27.0.1, 2026-12-13), with the earlier candidate rules and a one-heading fixture; the shipped rules have not been re-run on macOS |
| Windows WebView2 | not run |
| Linux WebKitGTK | pass (2026-12-15): WebKitGTK 2.52.6 on Ubuntu 24.04 under Xvfb, in a standalone WebKitGTK WebView (the engine Tauri uses on Linux), not the Tauri app; 43 of 43 checks |

A headless Chromium 158 run on Linux also passed 43 of 43 (2026-12-15). Chromium is
WebView2's engine, but under D107 that is not a WebView2 result.

### What the shipped rules fix

The first macOS run failed: the heading line was 25.8 px with one theme and
22.7 px with the other. CodeMirror's `img.cm-widgetBuffer` beside hidden syntax
is 1em tall, which stands above a heading's fixed line box. The 2026-12-15
Chromium run with the wider fixture found two more cases, each about 1 px:

- The same buffer above a body line once the text is 17px or larger.
- An inline run in another font or size (inline code at 13px, a list bullet in
  a fallback font) sits on its own baseline offset, so its box pushed the line
  down. This happened at the default theme too: a line with inline code was
  1 px taller than its neighbours.

The shipped rules give the buffer `height: 0.7em` on the baseline for every line,
in the CodeMirror theme extension because CodeMirror's base theme is unlayered
(criterion 1 of `editor-styling.md`). Inline runs inside a line get
`line-height: 1`, so only the line's own fixed line box sets its height; KaTeX
math, footnotes, sup and sub keep their own metrics. Cursor appearance beside
hidden syntax was not checked; the cursor's line shows its syntax, so the
buffers are on other lines.

Windows WebView2 remains `not run`. Typography is applied on every platform
anyway (decided 2026-12-15 under the latitude the owner gave for the roadmap); a
WebView2 run should be added to this table when a Windows machine is available.
