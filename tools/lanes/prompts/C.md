Lane C: themes, tokens, native shell and view morphing.

Read roadmap section 8 W2 (W2b part) and, for morph slices, W3 and D114. W2a (layers and semantic tokens) is already on main: build on it.

- Themes are DTCG 2025.10 token files with oklch colors. Ship no theme as a product default beyond the minimal fallback tokens already in code.
- Theme and density switches change one attribute on `:root`. No per-element JavaScript style writes, no `!important`.
- Every `.pane-root`, including nested transclusion roots, redeclares the full token set; a nested embed uses its own note's theme (D17). The no-`@scope` fallback must produce the same result as `@scope` for a fixed fixture.
- Each failure mode (bad file, missing reference, cycle, unknown color space, unrepairable contrast, binding that matches nothing or is shadowed) gives a diagnostic and falls back to default tokens for that scope.
- The platform spike is report only: write docs/spikes/w2b-platform.md with what each OS API offers and mark untested platforms as not run (D107). Do not build native adapters until the person decides.
- Morphing never changes the Markdown: the file must be byte-identical before and after toggling a morph.
