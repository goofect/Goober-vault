# A011: `in_degree` is a deprecated alias

Status: superseded (2026-12-21, clean core plan). `in_degree` is removed: the app has not shipped, so no view file needs migrating. A formula that names it reports an unknown metric.

## Context

The schema contract splits link-graph counts into `in_degree_distinct` (distinct predicate and source pairs from other notes) and `in_edge_count` (stored incoming edge rows from other notes). The older formula metric `in_degree` counts distinct predicate and source pairs and includes self-edges, so it matches neither new metric exactly.

## Decision

`in_degree` stays available to formulas so existing view files keep working. It is deprecated: new views use `in_degree_distinct` or `in_edge_count`. It is not removed and its value does not change.

## Consequences

- Removing it needs a migration for user view files and is a separate decision.
- Tests for `in_degree` stay until it is removed.
