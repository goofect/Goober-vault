Lane A: workspace, interactions, constructors and semantic rules.

Read roadmap section 8 W1 (and 5.9 for constructors, 6 for the Stage 3 screens, W3 for rules). docs/audit/w1.md lists which W1 rows are done, partial or missing: finish the row your slice names and update that row in docs/audit/w1.md with what now passes and how it was tested.

- Panels, popovers, tables and boards read every color, size and spacing from the semantic tokens. No literal colors, no hardcoded density.
- Keyboard and pointer must both work, with ARIA roles on rows, cells and trees. Respect reduced motion.
- Constructors and rules are declared by the person in vault files. Ship no template names, rule names, attribute names or property keys. Test with neutral fixture names.
- Rules: conditions use the Stage 3 expression grammar, never SQL. Attribute names must be declared and start with `data-`; values are literals from the rule, escaped, never taken from note text.
- A W3 slice that needs W1 panels not yet merged: build against what main has and say what is missing.
