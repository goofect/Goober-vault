# W7.1 recorded edit traces

## Result

Both fixtures converged under reverse delivery with duplicate updates during the
release run. This report makes no collaboration design recommendation.

## Method

The harness pins Yrs 0.28.2 and creates two replicas from the same initial text.
It records one Yrs v1 update per fixture edit, then replays edits with forward
delivery or reverse delivery with duplicates, followed by state-vector synchronization.
The fixtures use UTF-16 edit offsets and include concurrent paragraph edits and
overlapping edits around a supplementary Unicode character. Correctness tests
check convergence under both delivery patterns and that Unicode text remains
intact. The release report ran 40 warmups and 300 measured full replays per
fixture using reverse delivery with duplicate updates. It reports p50/p95 replay
time, update payload bytes, and full-state payload bytes summed across both replicas.

These are synthetic fixtures, not captured user editing histories. The harness
does not exercise CodeMirror session binding, persistent `.notes-app/yrs/` logs,
filesystem transport, lease materialization, external edits, or other platforms.

## Results

Machine: MacBook Air with Apple M4, arm64; macOS 27.0.1.
Toolchain: rustc 1.100.1, Cargo 1.100.1, Node 24.14.1. Run date: 2026-12-13.

| Fixture | Provenance | Edits | Convergence | Update bytes | Full-state bytes | Replay p50 / p95 |
| --- | --- | ---: | --- | ---: | ---: | --- |
| interleaved-paragraph-edits | synthetic | 4 | yes | 56 | 166 | 21.96 / 22.46 |
| unicode-and-overlapping-edits | synthetic | 4 | yes | 63 | 158 | 22.92 / 23.54 |

## Open point

The W7 workstream and the build playbook name a recorded-edit-trace spike, but do not
specify a trace corpus, measured criteria, or thresholds. This run used synthetic
fixtures; replay of real traces remains unmeasured.
