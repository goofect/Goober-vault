# W7.1 recorded edit traces

## Result

**Unmeasured.** The isolated replay harness and two synthetic fixtures are present
under `app/spikes/w7-traces/`, but Cargo could not fetch the spike dependency in
this environment. No replay or timing result is claimed, and this report makes
no collaboration design recommendation.

## Method prepared

The harness pins Yrs 0.28.2 and creates two replicas from the same initial text.
It records one Yrs v1 update per fixture edit, then attempts forward delivery or
reverse delivery with duplicate updates, followed by state-vector synchronization.
The fixtures use UTF-16 edit offsets and include concurrent paragraph edits and
overlapping edits around a supplementary Unicode character. Correctness tests
check convergence under both delivery patterns and that Unicode text remains
intact. The benchmark is set up for 40 warmups and 300 measured full replays per
fixture, reporting p50/p95 replay time and update/full-state payload bytes.

These are synthetic fixtures, not captured user editing histories. The harness
does not exercise CodeMirror session binding, persistent `.notes-app/yrs/` logs,
filesystem transport, lease materialization, external edits, or other platforms.

## Results

Machine available: macOS Darwin 27.0.0, arm64; exact hardware model unmeasured.
Toolchain: rustc 1.100.1, Cargo 1.100.1, Node 24.14.1. Run date: 2026-12-13.

| Fixture | Provenance | Edits | Convergence | Update bytes | Full-state bytes | Replay p50 / p95 |
| --- | --- | ---: | --- | ---: | ---: | --- |
| interleaved-paragraph-edits | synthetic | 4 | unmeasured | unmeasured | unmeasured | unmeasured |
| unicode-and-overlapping-edits | synthetic | 4 | unmeasured | unmeasured | unmeasured | unmeasured |

`cargo test --manifest-path app/spikes/w7-traces/Cargo.toml` stopped before
compilation because the sandbox could not resolve `index.crates.io`. The
networked retry's approval request was rejected, so neither correctness tests nor
the benchmark ran. `node tools/work.mjs check --quick` passed for the main
workspace: 468 Rust tests, Clippy, and TypeScript typecheck. That check does not
include the isolated spike crate.

## Open point

Roadmap §8 W7 and the build playbook name a recorded-edit-trace spike, but do not
specify a trace corpus, measured criteria, or thresholds. This run used synthetic
fixtures and leaves real trace replay and all performance criteria unmeasured.
