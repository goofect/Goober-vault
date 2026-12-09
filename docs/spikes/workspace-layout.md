# Workspace layout spike

Status: measured in the local JSDOM harness; real Tauri WebView, pointer-drag,
and other platform measurements are not run.

## Question

Can Dockview preserve split proportions on resize and restore a serialized
layout at a different window size, and does its JSON use normalized weights?

## Setup

- Dockview `8.11.1`, MIT; its `dockview-core` package is also MIT.
- `app/spikes/workspace-layout/layout.test.ts`, run by
  `cd app && npm test -- spikes/workspace-layout/layout.test.ts`.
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

## Limits

- JSDOM supplies fixed container dimensions; it does not measure browser layout,
  dragging, focus, or accessibility behavior.
- Real Tauri WebView resizing, restart restoration, nested mixed-axis splits,
  and minimum-size constraints are unmeasured.

## References

- [Dockview sizing and proportional layout](https://dockview.dev/docs/core/sizing/)
- [Dockview save state](https://dockview.dev/docs/core/state/save/)
- [Dockview load state](https://dockview.dev/docs/core/state/load/)
- [Dockview package](https://www.npmjs.com/package/dockview)
