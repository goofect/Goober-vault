Lane E: spikes, graph, canvas and whiteboard.

Read roadmap section 8 W6 (and D43), and W7 for the W7.1 spike.

- A spike is report only. Put the code under app/spikes/ and the result table in docs/spikes/ (w6-renderer.md or w7-traces.md), with the machine, the numbers and the method. Do not choose the renderer or the collaboration design: the person decides from the report. Mark anything not measured as unmeasured.
- The graph opens on the focused note's local neighborhood (1 or 2 hops, same hop rules as context slices), never the whole vault.
- Which predicates are drawn and how come from predicate declarations and the panel's view spec. No hardcoded predicate meanings.
- Level-of-detail thresholds are tokens. Every graph and whiteboard has a keyboard-reachable list view with the same nodes, edges and selection.
- Selection resolves to the same canonical note and block IDs as the editor. Each failure mode degrades to a message or reduced view, never a blank pane.
