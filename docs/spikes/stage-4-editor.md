# Stage 4 editor spike (7.1)

The gate for Stage 4 (`docs/implementation-roadmap.md` §7.1). Each cell is `not run`,
`pass`, or `fail` with the number measured and the fallback chosen. Nothing in Stage 4
beyond the spike is built until every row has a result on at least one OS and the gate
review is done. Fixtures use neutral names (`Alpha`, `entry`, `item`).

| Check | Target | macOS | Windows | Linux |
| --- | --- | --- | --- | --- |
| Two views of one note: changes and saves converge | converge, no lost edits | not run | not run | not run |
| Selections stay usable per view | no jumps or loss | not run | not run | not run |
| Shared undo across views | one history | not run | not run | not run |
| External changes follow 7.6 (clean reload, dirty conflict, own writes) | as specified | not run | not run | not run |
| Block slice and nested cross-note embed: mapping through edits before, inside, after | exact | not run | not run | not run |
| Slice-split check: Comrak WASM (D16) | latency, size, cold start | not run | not run | not run |
| Slice-split check: IPC with optimistic apply and revert (D16) | round-trip latency | not run | not run | not run |
| Typing in a ~10,000-word note with debounced `LiveDoc` (D44) | frame budget held | not run | not run | not run |
| Incremental reparse, only if the row above fails | differential test passes | not run | not run | not run |
| 50 mirrored blocks, static until focus (D7) | no layout thrash | not run | not run | not run |
| Static → live handoff keeps caret, selection and IME | no jump, no loss | not run | not run | not run |
| WASM Comrak vs `@lezer/markdown` size and parse time | numbers recorded | not run | not run | not run |
| Block decorations from a `StateField`; `eq()` DOM reuse; atomic ranges; IME (D23) | each confirmed | not run | not run | not run |

No harness has been built and nothing has been measured yet.
