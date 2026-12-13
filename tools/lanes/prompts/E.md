Lane E: the spatial canvas (roadmap W6).

Read roadmap section 8 W6, the W6 decisions it cites, and docs/build-playbook.md. Follow the numbered build order; build nothing the roadmap does not name.

- The canvas must work without WebGPU: the Canvas2D and DOM fallback is required.
- Which predicates are drawn and how come from declarations and the view spec. No hardcoded predicate meanings.
- Writes go through the revision-checked patch path. Selection resolves to the same canonical note and block IDs as the editor.
- Each failure degrades to a message or reduced view, never a blank pane. Mark anything not measured as unmeasured.
