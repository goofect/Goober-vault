# W1 overlay positioning probe

This probe measures the completion popup paths required by roadmap §8. The
fixtures use only neutral names. Browser results are local to this machine; a
platform or engine not run remains unmeasured.

## Results

| Check | macOS WKWebView | Chrome on macOS | Windows WebView2 | Linux WebKitGTK |
| --- | --- | --- | --- | --- |
| Feature probe for native anchor positioning | `position-area: block-end span-right` returned false; native path not run | same property returned false; native path not run | not run | not run |
| Rectangle fallback, one read through tooltip reposition | pass: one read after open and still one after forced reposition | pass: one read after open and still one after forced reposition | not run | not run |
| Fallback popup layout and Popover API | pass: visible popup, `showPopover()` open | pass: visible popup, `showPopover()` open | not run | not run |
| Fallback dismissal on scroll | pass | pass | not run | not run |
| Native CSS anchor placement | unmeasured because the required `position-area` value is unsupported | unmeasured for the same reason | not run | not run |
| Internal-link hover preview fallback positioning and dismissal | not run | not run | not run | not run |
| Internal-link hover preview native anchor placement | unmeasured | unmeasured | not run | not run |

## Run details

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
  dismissal on scroll. It has not been run in WKWebView, Chrome, WebView2, or
  WebKitGTK. Native anchor placement is unmeasured; the earlier completion
  popup measurements do not establish this popup's behavior. The JSDOM test
  passes but is not an engine result.
