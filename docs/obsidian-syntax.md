# Obsidian syntax: one set of rules, two parsers

The core indexes notes with comrak (`crates/core/src/markdown.rs`). The editor draws live
preview with Lezer (`app/src/features/editor/markdownSyntax.ts`). Both must find the same
facts in a note, or the index and the editor disagree about what a note links to.

`spec/obsidian-syntax.json` holds the cases. Each gives Markdown and the facts expected
from it: links, the relations they state, tags, block IDs (with the kind of block they name), headings and callouts.
Two tests read it:

- `crates/core/tests/syntax_spec.rs` (`notes_core::syntax_facts`)
- `app/src/features/editor/syntaxFacts.test.ts` (`syntaxFacts`)

When the two parsers disagree, add a case, decide the rule here, and fix the parser that
is wrong. Never change one side only.

## Rules

- **Typed links.** `[[name:: target]]` and `![[name:: target]]` state the relation `name`
  to `target`. A name is what a `key::` line allows: letters, digits, spaces, `_` and `-`.
  The link's target, for backlinks, renames and following, is what follows `::`. So
  `[[scheme:id]]`, `[[Note#a::b]]`, `[[a.b:: c]]` and `[[name:: ]]` state no relation. This
  is this app's own syntax: Obsidian reads the whole inside as a note name.
- **Links.** `[[target]]`, `[[target|alias]]` and `![[embed]]`. A Markdown link counts only
  when its URL is in the vault: no scheme (`https:`, `mailto:`) and not just `#fragment`.
  A local image is an embed. Nothing in code, math, `%%comments%%`, HTML comments or front
  matter is a link.
- **Tags.** `#` and then letters, digits, `_`, `/` or `-`, but not only digits. The `#`
  comes at the start of the text, after whitespace, or after one of `( [ { , ; * _ = ~ > " ' !`.
  So `C#`, `issue#4`, `a/#anchor`, `\#escaped` and `[[Note#Heading]]` are not tags. Tags
  inside the text of a real link are not tags.
- **Block IDs.** `^id` (ASCII letters, digits and `-`) after a space, at the very end of a
  block. It names the nearest top-level block or list item around it. If `^id` stands alone
  in its own paragraph, it names the block just above it (a table, list or quote). An ID
  followed by more lines of its paragraph is plain text.
- **Footnote definitions.** `[^1]: text` is a footnote, never a link reference. Links and
  tags in its text count.
- **Headings.** The text without markup or a trailing block ID.
- **Callouts.** `> [!type]`, with the type in lower case.

Open question, to check against Obsidian with a real vault: `_#tag_` (the editor reads
`em_`, the core reads `em`).
