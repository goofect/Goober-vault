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

The renderer defers applying `--text-size` and `--font-text` until the rendered
Live Preview probe passes. These values remain available from the loader for
the probe, but do not alter editor typography while any target WebView is
untested.

## Rendered line-box probe

Open `app/src/features/theme/live-preview-probe.html` in a real browser WebView
served from the app root. The probe switches between two text sizes and font
families, moves the cursor to every document line, and compares the rendered
`.cm-line` rectangles from `getBoundingClientRect()` with the initial
measurements. It reports the user agent, measured heights, and pass/fail for
each switch and cursor move. The document is a fixed in-memory fixture. The
probe page alone applies the candidate fixed line box (`--editor-text-size`,
`--editor-line-height`); the app editor is unchanged.

| WebView | Result |
| --- | --- |
| macOS WKWebView | not run |
| Windows WebView2 | not run |
| Linux WebKitGTK | not run |
