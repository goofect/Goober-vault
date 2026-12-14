# Workspace layout spike

Status: measured in the local JSDOM harness and in the macOS Tauri WKWebView.
Pointer-drag, restart, and other platform measurements are not run.

## Question

Can Dockview preserve split proportions on resize and restore a serialized
layout at a different window size, and does its JSON use normalized weights?

## Setup

- Dockview `8.11.1`, MIT; its `dockview-core` package is also MIT.
- `app/spikes/workspace-layout/layout.test.ts`, run by
  `cd app && ./node_modules/.bin/vitest run --silent=false spikes/workspace-layout/layout.test.ts`.
- A 1000×600 container held two neutral panels, `item` and `entry`. The second
  group was set to 350 px, giving the first group the remaining 650 px.
- The saved JSON was restored at a different container size. `proportionalLayout`
  was enabled.

## Results

| Scenario | Container | Observed group sizes | Ratio |
| --- | ---: | ---: | ---: |
| Initial layout | 1000×600 | 650 px, 350 px | 65%, 35% |
| Resize | 1400×600 | 910 px, 490 px | 65%, 35% |
| Restore from saved JSON | 1200×800 | 780 px, 420 px | 65%, 35% |

The assertions pass in the test harness. Dockview keeps the proportions when
the container is resized and when its JSON state is restored at another size.
Its own serialized tree records dimensions and node sizes in pixels, not
normalized weights. The app's declared layout files therefore remain the
source of truth; the workspace adapter must translate their relative weights
to Dockview sizes when constructing or resizing a layout. Raw Dockview JSON is
not the declared layout format.

## Many-panel restore timing

The same harness builds a neutral D81 tree with 80 `note` panels in 40 tab
groups, arranged as 5 by 8 nested split groups with two panels per group. Each
sample measures layout projection, Dockview creation, `fromJSON`, and the first
`layout()` call. It verifies all 80 panels were restored. Five warmups are
discarded, followed by 90 measured samples.

| Environment | Median | p95 | Maximum |
| --- | ---: | ---: | ---: |
| Node 24.14.1, macOS 27.0.0 arm64, JSDOM 29.1.1 | 11.85 ms | 17.86 ms | 35.02 ms |

This is a local synthetic JSDOM measurement, not a paint or interaction
measurement.

## Tauri WKWebView

On 2026-12-14, macOS 27.0.1/arm64, `app/spikes/workspace-layout/harness.ts`
repeated both checks in real containers
(`npx tauri dev --no-watch --config spikes/workspace-layout/tauri.spike.json`
from `app/`). Group sizes matched JSDOM exactly: 650/350, then 910/490 after
resize, then 780/420 after restore. Restoring 80 panels in 40 groups, with
layout forced before the clock stopped, took a median of 11 ms, p95 13 ms,
maximum 29 ms over 90 samples after five warmups. Paint was not measured, and
other builds were running on the machine.

## Limits

- JSDOM supplies fixed container dimensions; it does not measure browser layout,
  dragging, focus, or accessibility behavior.
- Pointer dragging, restart restoration, resizing of nested mixed-axis splits,
  and minimum-size constraints are unmeasured in a WebView.

## References

- [Dockview sizing and proportional layout](https://dockview.dev/docs/core/sizing/)
- [Dockview save state](https://dockview.dev/docs/core/state/save/)
- [Dockview load state](https://dockview.dev/docs/core/state/load/)
- [Dockview package](https://www.npmjs.com/package/dockview)
