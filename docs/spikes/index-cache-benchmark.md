# D42 index cache benchmark

Command:

```sh
cargo test --release -p notes-core --test index_cache_bench -- --ignored --nocapture
```

The harness uses the workspace's bundled SQLite 3.54.1 and deterministic
synthetic blocks. Each fixture has one property per block and resets the parent
chain every fifth block. The 1.5M-block fixture therefore has 3M base block and
property rows and about 3M ancestry rows. It measures the Appendix A recursive
views with a filtered lookup, a full candidate cache build, and a one-block
incremental cache update. It also prints `EXPLAIN QUERY PLAN` for the filtered
view lookups and checks reference/cache results for the incremental row.

This is one release run on an ARM64 Darwin runner; the hardware model was not
available to the process. Query time is the average of three recursive-view
lookups or 100 cache lookups. Cache build and incremental times are single
measurements, so use these as a local comparison rather than a general device
budget.

| Blocks (+ same number of property rows) | Ancestry view lookup | Ancestry cache lookup | Ancestry full build | Ancestry incremental | Effective-property view lookup | Effective-property cache lookup | Effective full build | Effective incremental |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 50,000 | 77.201 ms | 0.012 ms | 122.9 ms | 0.102 ms | 76.670 ms | 0.006 ms | 333.0 ms | 0.097 ms |
| 500,000 | 864.721 ms | 0.013 ms | 1,331.9 ms | 0.138 ms | 847.844 ms | 0.007 ms | 3,499.7 ms | 0.107 ms |
| 1,500,000 | 2,666.193 ms | 0.013 ms | 4,321.8 ms | 0.164 ms | 2,630.898 ms | 0.007 ms | 11,130.5 ms | 0.120 ms |

Both filtered reference plans contain `SCAN walk`, so SQLite materializes the
recursive ancestry result before applying the requested block ID. The effective
property plan also builds the ranked CTE, uses a temporary B-tree for its window
ordering, then scans that result before returning the requested target. The
measured view lookup grows from about 77 ms to 2.6 seconds. Candidate-table
lookups remain under 0.02 ms; candidate incremental maintenance stays near
0.1 ms. At 1.5M blocks, full candidate builds took 4.3 seconds for ancestry and
11.1 seconds for effective properties.

## Cache order for Stage 3

Build `block_ancestry` and `effective_properties` first. Both remove a measured
linear filtered-view cost, and the sample incremental updates are small compared
with their full-build time. Keep Appendix A views as reference definitions and
test oracles. Benchmark relation closure and promoted-edge maintenance once
Stage 3 relation and promotion inputs exist; this harness does not model their
predicate-specific limits or selectors, so it does not justify a cache choice
for those tables yet.
