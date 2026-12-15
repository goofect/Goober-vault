# Stage 4 editor spike (7.1)

The gate for Stage 4 (`docs/implementation-roadmap.md` §7.1). Each cell is `not run`,
`pass`, `partial`, or `fail`, with the number measured. Nothing in Stage 4 beyond the
spike is built until the gate review is done. Fixtures use neutral names (`Alpha`,
`entry`, `item`).

## How it was run

- **Harness:** `app/spikes/stage-4/`, not shipped:
  - The page runs every measurement by itself and posts the results back to the spike
    server.
  - `spike.test.ts` holds the correctness checks; it runs with `npm test` in jsdom.
  - `comrak-wasm/` builds the core's Comrak, with the core's parse options, to WASM,
    plus a native bench.
  - Run it with `npm run spike:stage4` from `app/`, which:
    1. builds the WASM and runs the native bench;
    2. measures the Lezer bundle;
    3. starts the real Tauri app on the harness page;
    4. waits for the results, then closes the app.
  - `node spikes/stage-4/run.mjs --browser` serves the page for any other engine
    instead.
- **Why not WebDriver:** `tauri-driver` supports only Windows and Linux; macOS WKWebView
  has no WebDriver. The self-running page works the same on every OS.
- **macOS run (2026-12-07, baseline `011d887`):**
  - Machine: Mac16,13 (Apple M4), macOS 27.0.1, Tauri WKWebView.
  - On battery with **Low Power Mode on**, so WebKit capped animation frames at 30 fps,
    a worst case. Frame cadence therefore says nothing about the workload. Instead the
    harness measures each frame's main-thread work: from its animation-frame callback
    to the first task after rendering, so style, layout and CodeMirror's measure cycle
    all count. That is compared with the 16.7 ms budget of a 60 fps frame.
  - WKWebView rounds `performance.now()` to 1 ms. Per-call times below 1 ms are
    averages over hundreds of calls.

## Ledger

| Check | Target | macOS | Windows | Linux |
| --- | --- | --- | --- | --- |
| Two views of one note: changes and saves converge | converge, no lost edits | pass: current WKWebView reports convergence and shared undo; prior 90 interleaved edits from 3 views converge (jsdom and WKWebView), and a stale save conflicts | not run | not run |
| Selections stay usable per view | no jumps or loss | pass: each view's selection maps through the others' edits (jsdom) | not run | not run |
| Shared undo across views | one history | pass: undo or redo from any view walks one history back to the original (jsdom and WKWebView) | not run | not run |
| External changes follow 7.6 (clean reload, dirty conflict, own writes) | as specified | pass: own write recognised by token; clean session reloads every view and slice, selections outside the change kept, reload not undoable; dirty session keeps its draft and records the conflict (jsdom, in-memory disk) | not run | not run |
| Block slice and nested cross-note embed: mapping through edits before, inside, after | exact | pass: slice edits land in the note; bounds stay exact for edits before, inside, after, and at both edges (from the slice: inside; from outside: outside); undo reaches the slice; deleting the block detaches it; a nested embed's edits go to its own note (jsdom) | not run | not run |
| Slice-split check: Comrak WASM (D16) | latency, size, cold start | pass: 464,667 B (144,372 B gzip); cold start 13 ms; check 0.002–0.014 ms per slice; split detected correctly. Needs `'wasm-unsafe-eval'` in `script-src` | not run | not run |
| Slice-split check: IPC with optimistic apply and revert (D16) | round-trip latency | pass: slice round trip p50 0 ms, p95 1 ms, max 4 ms; whole-note p95 1 ms, max 1 ms | not run | not run |
| Typing in a ~10,000-word note with debounced `LiveDoc` (D44) | p95 frame budget held | pass: 10,690 words; per-keystroke work p50 4 ms, p95 6 ms, max 18 ms (1/300 above 16.7 ms); debounced WASM reparse p95 3 ms | not run | not run |
| Incremental reparse, only if the row above fails | differential test passes | not needed: p95 remains below 16.7 ms | — | — |
| 50 mirrored blocks with viewport-bounded live editors (D7) | no layout thrash | pass: scroll work p95 3 ms static and 4 ms live; max 4 ms static and 5 ms live | not run | not run |
| Static → live handoff keeps caret, selection and IME | no jump, no loss | partial: latest handoff 15 ms and caret kept; IME only simulated — real IME remains unmeasured | not run | not run |
| WASM Comrak vs `@lezer/markdown` size and parse time | numbers recorded | pass: Lezer GFM 76,999 B minified (21,852 B gzip), Comrak WASM 464,667 B (144,372 B gzip); on the 64,083 B note Lezer 5.1 ms, Comrak WASM 0.5 ms, native 0.283 ms | not run | not run |
| Block decorations from a `StateField`; `eq()` DOM reuse; atomic ranges; IME (D23) | each confirmed | partial: StateField block widgets kept their DOM through 20 edits (jsdom and WKWebView); hidden markers are atomic ranges and the cursor steps over them (jsdom); the IME guard maps decorations instead of rebuilding them while composing, checked only with synthetic events | not run | not run |

## Latest macOS recheck

- **Run:** `npm run spike:stage4`, local 2026-12-09, macOS 27.0.1 arm64,
  Tauri WKWebView. The harness wrote its raw result to the ignored
  `app/spikes/stage-4/results/tauri-webview.json`.
- **Correctness:** the WebView reported two-view convergence, shared undo, and widget
  reuse as true. `npx vitest run spikes/stage-4/spike.test.ts` passed all 10 tests,
  including per-view selections, external changes, nested embeds, and slice bounds.
- **D16:** Comrak WASM was 464,667 B (144,372 B gzip), cold start 13 ms, with per-slice
  checks from 0.002 to 0.014 ms. IPC slice round trip was p50 0 ms, p95 1 ms,
  max 4 ms; whole-note round trip was p95 1 ms, max 1 ms.
- **D44:** at 10,690 words, keystroke work was p50 4 ms, p95 6 ms, max 18 ms;
  1/300 samples exceeded 16.7 ms. The p95 stayed within budget. Debounced WASM
  reparse was p95 3 ms; native full parse was 0.283 ms.
- **D7:** for 50 mirrors, scroll work was p95 3 ms static and 4 ms live, max 4 ms
  and 5 ms. Static-to-live handoff took 15 ms and kept the caret. IME remains
  **unmeasured** beyond synthetic composition.
- **Parser comparison:** on the 64,083 B corpus, Lezer full parse was 5.1 ms,
  Comrak WASM was 0.5 ms, and Comrak native was 0.283 ms. Lezer GFM remained
  76,999 B minified (21,852 B gzip); Comrak WASM remained 464,667 B (144,372 B gzip).
- **Still unmeasured:** real IME behavior and Windows WebView2 and Linux WebKitGTK runs.
  No result is inferred for those environments.

## Findings for the gate review

- **D16:** both paths are far inside budget on macOS.
  - **WASM:** the latest check is synchronous at ≤ 0.014 ms, so a splitting edit is rejected
    before it applies, with no revert flicker. The costs are 141 KiB gzip in the app
    and a CSP change: the app's CSP has no `script-src`, and WebKit refuses WASM
    without `'wasm-unsafe-eval'`. The spike's Tauri overlay adds it.
  - **IPC:** no new bundle or CSP change, but every slice edit needs optimistic apply
    plus revert, and its latency is the host's under load, not measured here.
- **D7:** at 50 blocks, live editors stay within budget (p95 4 ms per scroll
  frame against 3 ms static). Static-until-focus is cheaper, but viewport-bounded
  mounting is not a performance risk at this size.
- **D44:** typing in a 10,000-word note has p95 work of 6 ms against the 16.7 ms
  frame budget; one sample reached 18 ms. Debounced WASM reparse p95 is 3 ms and
  native parse is 0.283 ms, so incremental reparse is not needed.
- **Still open:**
  - A real IME pass on each OS.
  - Runs on Windows (WebView2) and Linux (WebKitGTK), with the same command.
  - A macOS rerun on mains power. Optional: Low Power Mode is the worse case and
    already passes.

## Gate decision on D7 (2026-12-15)

Mirrors inside a document keep viewport-bounded mounting, which is what the app
already does (`EmbedWidget` in `app/src/features/editor/livePreview.ts` mounts a
live editor within 300 px of the viewport and shows static output otherwise).
Static-until-focus, the proposed alternative in roadmap 7.3, is not built:

- The measured cost it would save is small. At 50 mirrors, live editors held p95
  scroll work at 4 ms against 3 ms static, far inside the 16.7 ms frame.
- Its precondition is not met. The roadmap requires the static render to match
  Live Preview exactly, using the same tokens and decorations, so the handoff has
  no visible jump. The spike's static blocks were plain text, and the app's static
  output is the core's HTML render, which lays out differently from Live Preview.
  A static renderer that matches CodeMirror's output does not exist, and the
  handoff with real IME input is still unmeasured.

The roadmap's own fallback applies: "If it fails, keep viewport-bounded mounting."
Canvas cards are unaffected; they always mount on focus (D7, W6).
