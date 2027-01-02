# Patching and moves

How the `PAT` rules of [the rulebook](../implementation-roadmap.md#pat-patching-and-moves) behave. This file adds formats and edge cases, not rules. The code is mainly `crates/core/src/source_offset.rs`, `metadata/patching.rs`, `block_ops.rs` with `block_ops/`, and `constructors.rs`.

## Saving and external changes

Code: `crates/core/src/note.rs`, run by `VaultSession` in `session.rs`; Host API `note_read`, `note_check`, `note_save`, `note_save_edits`.

- A revision is the byte length, modification time and BLAKE3 hash of the file. Only the hash compares. Invalid UTF-8 comes back with replacement characters and `lossy: true`.
- A save compares the disk with `base.hash` (downloading an evicted note), writes a temporary file beside the note with the same permissions, checks the revision again and renames over it. Either mismatch returns `conflict` and writes nothing. An outside writer can still slip in between the last check and the rename.
- A save is committed by the file write. If recording block identities then fails, it still reports `saved` and an `index_failed` event follows. Indexing is queued directly, not left to the watcher.
- Outside edits are input: the worker reconciles by hash, indexes the new revision and emits `file_changed`. The app never rewrites the file.
- A rename is journaled in the per-user vault folder (`journal/rename.json`). Each rewrite is a revision-checked save, a changed note is skipped and reported, an interrupted rename rolls forward at the next open, and `rename_undo` reverses the last one (`ops.rs`).
- A block move waits for the index before looking up `[[Source#^id]]` referrers, and sweeps for remaining links afterwards. A referrer written by another process at that moment can keep pointing at the old note.
- Creating never overwrites. A new note or settings file is written whole beside its place, then put there only if the name is still free, also on a disk without hard links (`write_token.rs`). The app's own small files, journals included, are replaced by the same code: written whole, flushed to disk, then swapped in. `path_trash` moves to the vault's `.trash/`, and `trash_restore` moves back ([The trash](storage-and-sync.md#the-trash)).

## Offsets

Rules: REQ-PAT-01 and REQ-PAT-02.

All conversions between UTF-16 (the editor) and UTF-8 (the files) go through `SourceOffsetMap` (INV-OFFSET-01). An offset inside a UTF-8 character, a surrogate pair or a CRLF is refused. A file with mixed line endings keeps each one, and a new line uses the ending of the line beside it. Where an edit would put a lone CR right before an LF, a new break after the CR is written as CR, and otherwise an LF is added between them, so the two never read as one CRLF.

## The patcher

Rules: REQ-PAT-03, REQ-PAT-06, REQ-PAT-11, REQ-PAT-12, REQ-PAT-15, REQ-PAT-17 and REQ-PAT-18.

The patcher edits spans of the source instead of rewriting the file, so comments, quoting and order survive. It refuses cases it cannot edit safely, such as removing a list item that shares an anchor. Making a block linkable is refused when the marker would not be read as that block's anchor, as on a list item that ends in a code fence.

The corpus for YAML edits covers colons, leading zeros and tabs; YAML 1.1 booleans (`yes`, `no`, `on`, `off`); multiple documents (`---`, `...`); custom tags (`!expr`); anchors and aliases, with a budget on alias expansion; non-string keys (`true: true`); flow and block lists; and wikilink lists in frontmatter. For the [library comparison](#yaml-writer-spike), the benchmark pair is `yamlpath` with `yamlpatch` (`1.32.0`) against `oneyaml` (`1.2.0`), with `yaml-edit`, `noyalib` and `yaml-rt-core` (`0.3.2`) as baselines. Archived `serde_yaml`, unmaintained `yaml-rust` (`RUSTSEC-2024-0320`) and the deprecated `serde_yml` shim are excluded.

The Comrak cases that need fixtures are autocompleted table cell `sourcepos`, a same-line `$$...$$` breaking the wikilinks after it, and several frontmatter wikilinks, which need a YAML list.

After a front matter edit the YAML is parsed again. Removing the last item of a list writes `[]` indented past its key.

Inline values are plain Markdown, so some text cannot be written as one: an empty string, text that reads as `true`, `null` or a number, ` #`, line breaks, a bracket that closes the field, `^id` at the end of a line, or an unescaped `|` in a table. The edit is refused and the person can edit the note's source.

A value written into an empty item is kept a space apart from a comment on the same line.

## Block moves

Rules: REQ-PAT-08, REQ-PAT-09, REQ-PAT-13 and REQ-PAT-14.

A move is journaled in six steps with a commit point. Before the commit point, Dismiss drops only the journal. After it, Dismiss keeps both copies and moves the identity. Finish writes nothing to a note that changed until the change is confirmed, and recovery never removes a block that was edited after the commit.

A move cuts from the start of the block's first line, so its indentation leaves with it, and the moved text is dedented and unquoted. An extracted list item leaves `- ![[Name]]`. A block that starts on its parent's marker line is refused. A plan journaled by an earlier version that has not written the destination is dropped, to be planned again.

The destination is parsed as planned, including what the reading view draws inside list items. A note that leaves a code fence or `%%` comment open cannot take a block at its end. A list item whose content ends in a code fence cannot take a new anchor, so it is refused. So is an extraction into a template that already has the block's anchor, unless the title heading carries it for an extracted heading.

## Renames

Rules: REQ-PAT-19, REQ-PAT-20 and REQ-PAT-21.

Only the name is replaced. In a table cell `[[Alpha\|label]]` becomes `[[Bravo\|label]]`, and `[label](Alpha.md "title")` keeps its label and title.

A property written `related: "[[Alpha]]"`, or as an item of a list, is rewritten and counts as a link from the note. A value that only contains a link among other text, an unquoted `[[Alpha]]` (which YAML reads as a nested list) and a bare name such as `related: Alpha` are left alone.

A `[[link]]` cannot spell a folder whose name holds `#`, `[` or `]`. A rename into such a folder writes the bare name where it is unique, and is refused where it is not.

A name may be given although another entry has it. Links that would then mean the arriving entry, because it sits nearer the top, are rewritten to the full path of the one they meant (`REQ-PAT-22`).

The rename waits for the index, then takes the save lock, and waits again if a save landed between the two.

## Constructors

Rule: REQ-PAT-10.

A template is expanded by replacing `{{slug}}`, `{{title}}` and `{{property}}` with their values, once, as plain text. A value that itself looks like a placeholder is not expanded again. The slug is the title made as a concept's suggested ID is, without its length limit: lower case, each run of other characters as one hyphen, and the same slug whether an accent was typed composed or apart.

## Parser notes

Comrak builds a whole tree at once (`typed_arena` and `RefCell`), so it is not incremental. `try_parse_document` checks for cancellation every 256 steps. Versions are in the rulebook's dependency baseline.

Comrak does not close front matter on the line right after the opening one, so the two fences of an empty block reach it as blank lines of the same length. Offsets are unchanged.

Front matter ends where comrak ends it, for properties, patches, links and pages alike: each fence is a line of exactly `---`. An indented `---` inside a text value is part of that value, and a fence with a space after it is not a fence, so such a block is body text (`REQ-PAT-15`, `REQ-PAT-16`).

## YAML writer spike

Status: not run. No results exist yet. The question: which YAML writer preserves the bytes
outside the edited key across a messy frontmatter corpus. Candidates: `yaml-edit`, `noyalib`,
`oneyaml`, and `yamlpath` with `yamlpatch`. For each, apply one key edit to every file of a
corpus of neutral-name frontmatter (comments, anchors, flow style, odd quoting, CRLF, BOM),
compare every untouched byte, and record pass or fail per file here.
