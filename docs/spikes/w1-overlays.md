# W1 overlay positioning probe

This probe measures the completion popup paths and command-palette open latency
required by the W1 workstream. The fixtures use only neutral names. Browser results are
local to this machine; a platform or engine not run remains unmeasured.

## Results

The 2026-12-08 runs below found `position-area: block-end span-right`
unsupported. That value mixes logical and physical keywords, so it is invalid;
the app now uses `block-end span-inline-end`. On 2026-12-13, in an offscreen
WKWebView on macOS 27.0.1, both popups took the native anchor path: the link
preview passed the harness (no target rectangle read, placed under the link,
closed on scroll), and the completion popup sat 4 px under the caret. The
window was unfocused, so the completion run forced the cursor visible.
Chrome, Windows and Linux were not rerun.

The table records the earlier runs.

| Check | macOS WKWebView | Chrome on macOS | Windows WebView2 | Linux WebKitGTK |
| --- | --- | --- | --- | --- |
| Feature probe for native anchor positioning | `position-area: block-end span-right` returned false; native path not run | same property returned false; native path not run | not run | not run |
| Rectangle fallback, one read through tooltip reposition | pass: one read after open and still one after forced reposition | pass: one read after open and still one after forced reposition | not run | not run |
| Fallback popup layout and Popover API | pass: visible popup, `showPopover()` open | pass: visible popup, `showPopover()` open | not run | not run |
| Fallback dismissal on scroll | pass | pass | not run | not run |
| Native CSS anchor placement | unmeasured because the required `position-area` value is unsupported | unmeasured for the same reason | not run | not run |
| Internal-link hover preview fallback positioning and dismissal | not run | pass in headless Chrome: one target rectangle read, expected position, popup visible in viewport, Popover open, excerpt rendered, scroll dismissal | not run | not run |
| Internal-link hover preview native anchor placement | unmeasured | unmeasured: `position-area: block-end span-right` unsupported | not run | not run |
| Command-palette command-to-open-state latency | pass, 2026-12-14: median 8 ms, p95 8 ms, max 8 ms across 30 samples; focus verified | measured: median 4 ms, p95 4.1 ms, max 4.1 ms across 30 samples; focus verified | not run | not run |

## Run details

- On 2026-12-14, macOS 27.0.1/arm64, the harness ran in the Tauri WKWebView
  (`npx tauri dev --no-watch --config spikes/w1-overlays/tauri.spike.json` from
  `app/`). The internal-link preview took the native anchor path: no target
  rectangle read, inside the viewport, Popover open, excerpt rendered, closed on
  scroll. Palette open latency was 8 ms. Other builds were running on the
  machine, so the timing is not an idle-machine figure. The table below still
  records the earlier preview runs.

- Run on 2026-12-08 local time (2026-12-09 UTC), macOS 27.0.1, arm64. The
  WKWebView run used `npm run spike:stage4`; Chrome 157.0.8089.0 used
  `node spikes/stage-4/run.mjs --browser` and the harness page with
  `engine=chrome`.
- Both engines reported `anchor-name`, `anchor-scope`, `position-anchor`, and
  `position-try-fallbacks: flip-block` supported, but
  `position-area: block-end span-right` unsupported. The app correctly selects
  the measured rectangle path in these environments. No native placement result
  is inferred.
- In WKWebView the fallback popup measured 258.5 × 26.1 CSS pixels and remained
  visible after positioning. It opened as an automatic native popover and
  closed when the editor scrolled. Chrome reported the same pass conditions.
- Raw runner output is in ignored `app/spikes/stage-4/results/tauri-webview.json`
  and `app/spikes/stage-4/results/chrome.json`; it is generated data and is not
  committed.
- The internal-link hover preview added on 2026-12-09 is covered by a JSDOM
  fallback test that verifies one target-rectangle read, excerpt text, and
  dismissal on scroll. The current Chrome measurement below covers only the
  rectangle fallback. It has not been run in WKWebView, WebView2, or WebKitGTK.
  Native anchor placement is unmeasured; the earlier completion popup
  measurements do not establish this popup's behavior. The JSDOM test passes
  but is not an engine result.
- On 2026-12-09 UTC, `app/spikes/w1-overlays/harness.ts` passed in headless
  Chrome 157.0.8103.52 on macOS 27.0.1/arm64. Background networking was
  disabled; the preview content came from the local harness hook. The browser
  reported `anchor-name`, `anchor-scope`, `position-anchor`, and
  `position-try-fallbacks: flip-block` supported, while
  `position-area: block-end span-right` was unsupported. The rectangle path
  read the target once and placed the 352 × 53.8 CSS-pixel popup at (89.16,
  152.75), matching the fallback calculation and staying within the viewport.
  The Popover API opened, the expected excerpt rendered, and a scroll dismissed
  the popup. This does not measure the native anchor path or WKWebView behavior
  for the internal-link preview; those remain unmeasured.
- In the same local Chrome run, command-palette latency measured the time from
  invoking the registered opener to the next event-loop task with the dialog
  open and its input focused. Four warmups preceded 30 samples: median 4 ms,
  p95 4.1 ms, maximum 4.1 ms. This reports open-state latency, not first paint;
  palette first-paint timing and other engines remain unmeasured.
