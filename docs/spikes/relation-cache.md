# D58 relation-cache benchmark

Command:

```sh
cargo test --release -p notes-core --test relation_cache_bench -- --ignored --nocapture
```

One release run on Darwin arm64, bundled SQLite 3.54.1, Rust 1.100.1. The
machine model was not available. Each depth fixture contains 256 neutral notes
in a relation chain and compares the initial sync, a full index rebuild, and a
single edge edit. The bulk fixture imports and then reverses 10,000 chain edges.
Files and vault snapshots are prepared before each timed sync. The wall time and
`SyncReport.ms` were nearly identical; the latter measures the index prepare and
commit pass used by the single writer.

| `max_depth` | Initial sync | Full rebuild | Single edge edit |
| ---: | ---: | ---: | ---: |
| 3 | 27.5 ms | 49.8 ms | 11.6 ms |
| 12 | 32.5 ms | 57.8 ms | 17.1 ms |
| 32 | 49.1 ms | 75.6 ms | 40.6 ms |

| Bulk operation | Edges | Index writer pass |
| --- | ---: | ---: |
| Import | 10,000 | 1,489.3 ms |
| Edge migration | 10,000 | 3,035.5 ms |

The incremental Appendix A cache oracle passed after full and incremental sync.
An edit keeps unrelated edge-source, relation-edge cache, and closure rows
unchanged. When every note is dirty, the refresh uses the reference closure view
as a set-based rebuild instead of issuing one recursive query per source. That
reduced the measured 10,000-edge migration pass from 22,363.8 ms to 3,035.5 ms
in the same fixture.

The single-edge numbers support keeping closure eager for now: they stay below
41 ms through depth 32 in this fixture, while the roadmap sets no device target.
The bulk case also completes in one pass. This is not a device-wide performance
claim, and the 10,000-note case is still a multi-second operation. No lazy-closure
implementation or cross-hardware comparison was measured, so those results
remain unmeasured. The renderer receives a temporary refreshing delta with null
formula values and an info diagnostic; a completed pass clears it through the
normal live-query delta.

## Final-code recheck (2026-12-08)

Command: the same release command above, on the same Darwin arm64 host with
bundled SQLite 3.54.1 and Rust 1.100.1. Each fixture again used 256 notes for
the depth cases and 10,000 edges for the bulk case. The Appendix A oracle passed.

| `max_depth` | Initial sync | Full rebuild | Single edge edit |
| ---: | ---: | ---: | ---: |
| 3 | 11.4 ms | 25.1 ms | 6.7 ms |
| 12 | 14.0 ms | 49.0 ms | 10.8 ms |
| 32 | 23.3 ms | 38.4 ms | 21.6 ms |

| Bulk operation | Edges | Index writer pass |
| --- | ---: | ---: |
| Import | 10,000 | 672.7 ms |
| Edge migration | 10,000 | 1,629.6 ms |

Both runs support eager closure for the tested depth range. Timings vary across
runs; no hardware-wide budget or lazy-closure comparison was specified or
measured. The separate 10,000-note case remains unmeasured.
