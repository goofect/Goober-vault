# How the app works

Read this once, all the way through, before you build anything. It takes
about fifteen minutes. It explains the design in plain words so that the
roadmap (`docs/implementation-roadmap.md`) makes sense when you look things
up in it.

This guide explains. The roadmap decides. If the two disagree, the roadmap
wins; say so in your report and keep going. `docs/architecture.md` describes
the code as it is today. This guide describes the design the code is growing
toward.

---

## 1. The app in five sentences

1. It is a desktop app for writing notes in plain Markdown files, inside a
   folder called a **vault**. It must work with Obsidian vaults.
2. The Markdown files are the real notes. Everything else is either extra
   data the app keeps beside them or a copy that can be thrown away and
   rebuilt.
3. A Rust program (the **core**) reads the files, understands them, and is
   the only thing allowed to change them.
4. A window made with Tauri and SolidJS (the **UI**) shows things and asks
   the core to do things. It never touches files or the database itself.
5. The user decides what kinds of notes exist, what properties they have,
   how they link, how lists look, and how the window is arranged. The app
   ships none of those choices.

---

## 2. The five rules behind almost every decision

When you are unsure what to do, check these five. Nearly every answer comes
from one of them.

**Rule 1: Markdown is the truth.**
If the user deletes the app, their notes still work in any other editor.
Never put something in the Markdown that another editor would show as
garbage. Never rewrite text you were not asked to change.

**Rule 2: Rust decides; the UI asks.**
Parsing, validation, formulas, finding byte positions, and writing files
all happen in Rust. The UI sends a typed request ("set property `status`
on this note, based on revision R") and gets a typed answer. The UI never
sends SQL. It never sends a formula to be run. It never computes a byte
position itself.

**Rule 3: Declare, don't hardcode.**
The app has no built-in note types, property names, relation names, views,
layouts, or key bindings. Users write those in files under `.notes-app/`.
If you write the name of a property, a type, or a panel inside the code
(`if (type === "book")`), you have broken the main rule of the product.
Section 9 shows what to do instead.

**Rule 4: Never silently overwrite.**
Every edit says which version of the file it was based on. If the file has
changed since, the edit is rejected as a **conflict** and the user decides.
Nothing is merged or overwritten behind their back.

**Rule 5: The index is disposable.**
The SQLite index and its caches can be deleted and rebuilt from the vault
and `.notes-app/`. If your change makes a rebuilt index give a different
answer than the live one, that is a bug. (The draft store and the
link-rewrite journal are different: they cannot be rebuilt, so never delete
or reset them.)

---

## 3. Where data lives (three places)

| Place | What is in it | Synced between devices? | Can it be rebuilt? |
|---|---|---|---|
| **The vault**: `*.md` files | Note text, properties written in Markdown, authored `^block-id` anchors | Yes (the user's own sync tool) | No: this is the truth |
| **`.notes-app/`** inside the vault | Schemas, predicates, views, layouts, keymap, themes, rules, the **catalog** (append-only events), task statuses, `vault.json` | Yes, with the vault | No: user data |
| **Per-user app data**, outside the vault | The SQLite **index**, the unsaved-**draft** store, the device ID and its last event number, the move and rename journal, `sync.json`, `workspace-state.json` | **Never** | Index: yes. Drafts, journal: no, but they are only for this device |

Two consequences you will use constantly:

- **Anything the user could want on another device goes in the vault or
  `.notes-app/`.** Anything that is only about this computer (window size,
  which layout is active here, open tabs) goes in per-user app data.
- **The index never goes inside the vault or any sync folder.** The app
  refuses an index path that is inside the vault.

The folder layout is described in [storage and sync](spec/storage-and-sync.md). Look at it once now.

---

## 4. The three programs and the one road between them

```
 ┌────────────────────────────┐
 │  UI  (app/src, SolidJS)    │   shows things, collects clicks and keys
 └─────────────┬──────────────┘
               │  typed requests and events only  (app/src/host/)
 ┌─────────────▼──────────────┐
 │  Host  (app/src-tauri)     │   thin: passes requests to the core,
 │  Tauri 2                   │   pushes events back
 └─────────────┬──────────────┘
               │  Rust function calls
 ┌─────────────▼──────────────┐
 │  Core  (crates/core)       │   parsing, index, validation, formulas,
 │  notes-core, no Tauri      │   patching, catalog, file writes
 └─────────────┬──────────────┘
               │
   vault files   .notes-app/   SQLite index (outside the vault)
```

Facts to keep in mind:

- **The core has no Tauri in it.** That is on purpose: the same core is used
  by the command-line tool (`crates/cli`) and tests.
- **The road is the Host API.** Its types are written in Rust and
  *generated* into TypeScript. You never write those TypeScript types by
  hand. If the generated output is out of date, the tests fail. The command
  to regenerate is in [development.md](development.md).
- **There is one writer.** One thread owns writes to the index. Readers use
  a separate read-only connection. Do not add a second writer.
- **Events flow back.** When something changes (a file changed on disk, an
  edit was saved), the core sends a typed `VaultEvent` and the UI updates.

---

## 5. A note's life: how the app reads

```
 file on disk
     │  (watcher sees it, or a scan finds it)
     ▼
 Comrak parses the Markdown           ← the only parser the core uses
     │
     ▼
 extract: blocks, headings, links, tags, properties (with byte spans)
     │
     ▼
 write rows into the SQLite index     ← by the single writer thread
     │
     ▼
 UI asks the core ("what is the effective status of this note?")
     │
     ▼
 core answers from the index, with value, type, source, and diagnostics
```

Plain points:

- **Comrak** is the Markdown parser for the core and the index. The editor
  also uses a second parser (`@lezer/markdown`) but only to *draw* the text.
  Its positions are never used to find what to change in a file.
- **Byte spans** say exactly which bytes of the file hold a value. They are
  what make safe, small edits possible.
- A file the sync tool has "evicted" (shown on disk but not downloaded) is
  **unavailable, not empty and not deleted**. Never treat it as gone.

---

## 6. An edit's life: how the app writes

Take one example: the user changes a note's `status` in the inspector.

```
 UI:   "set property status = done on note N, based on revision R"
          │
          ▼
 core: 1. look up the property's exact byte span in the index
       2. check that the file is still at revision R
          ├─ if not:  reject with a conflict. Nothing is written.
          └─ if so:   3. replace ONLY the value's bytes
                      4. write to a temp file, then atomically rename it
                      5. remember a write token (path, content hash)
          │
          ▼
 watcher sees the file change, finds the write token, and knows this was
 the app's own write (not an outside edit). Index updates. UI gets an event.
```

What to notice:

- **Only the value changes.** Comments, key order, spacing, blank lines, and
  prose around it stay exactly as they were. If the formatting is too odd to
  patch safely, the core says no instead of rewriting.
- **Two kinds of revision exist.** A *Markdown revision* identifies the
  exact bytes of a file. An *app revision* identifies the latest events for
  one `(entity, key)` pair in the catalog. They are different types. See
  `docs/save-contract.md` for the exact shape of the first.
- The UI **cannot** ask for "write these bytes at this offset". It names the
  thing (a property on a note or block) and the revision; Rust finds the
  bytes.
- If the note is open in an editor, the inspector's change is applied to that
  editor's text, on top of anything typed and not yet saved, and saved with
  it.

---

## 7. The vocabulary in plain words

Learn these. The rulebook's [glossary](implementation-roadmap.md#glossary) has more.

- **Vault**: the folder of notes.
- **Note**: one `.md` file.
- **Block**: a piece of a note: a heading, paragraph, list item, task, quote,
  code fence, table. Headings nest by level, so blocks form a tree.
- **Scope**: the place a property belongs to: either the **file root** or one
  **block**. Frontmatter belongs to the file root.
- **Property**: a named, typed value on a scope. It can be written as YAML
  frontmatter, as a `key:: value` line, or inline as `[key:: value]`. Types:
  text, number, boolean, date, datetime, link, enum, list.
- **Effective value**: the value you get when you *ask* for a property at a
  scope. If the scope has none, the answer comes from the nearest parent
  scope (block → parent block → heading → file). This is **inheritance**.
  The answer always says where it came from.
  A field can instead be declared to **combine** values from every scope
  that has one: `union` or `intersect` for lists, `min` or `max` for numbers
  and dates (the default, `override`, is nearest wins). A scope with a
  duplicate-key conflict contributes nothing to a combining field. The `PRP`
  rules define each mode; see [properties and
  schemas](spec/properties-and-schemas.md).
- **`!unset`**: written as a value, it cancels an inherited value at that
  scope.
- **Schema**: a JSON file the user writes that says what fields a kind of
  note has, which notes it applies to (**match selectors**), and extra rules.
  Notes with no matching schema are simply untyped.
- **Storage / placement**: where a field's value is written. `markdown`
  (front matter or an inline line) or `app` (in the catalog, not in the file).
  Scope and placement are separate ideas: scope says *who owns it*,
  placement says *where it is saved*.
- **Authored anchor**: a `^block-id` the user (or "Make portable") wrote in
  the Markdown. It is portable, so other tools understand it.
- **Generated block ID**: an internal ID the app makes for a block, a random
  UUID. It lives only in the catalog, never in Markdown.
- **Fingerprint**: evidence used to recognise "the same block" after other
  parts of the file shift (note path, heading path, block kind, content
  hash, occurrence rank).
- **Alias**: a statement that two IDs are the same block. A link the app made
  because two devices each named one block can be undone.
- **Catalog**: the append-only list of events the app keeps in
  `.notes-app/catalog/`. Events are never edited. Undo appends a new event.
  Old event files can be pruned once a checkpoint covers them and every
  active device has acknowledged it. Only the device that owns a file writes
  it.
- **Device ID**: names this install, so each device writes its own catalog
  folder. Stored outside the vault.
- **Predicate**: a user-declared kind of link between notes (for example one
  the user calls `parent`), with optional inverse, direction rules, and
  limits.
- **View**: a saved description of a table, list, board, tree, or graph over
  some notes.
- **Layout**: a JSON tree of splits and tabs that arranges **panels** (and
  optional **docks**) in the window.
- **Panel**: one region of the window. It has a `kind` (`editor`,
  `file_tree`, `record`, `list`, `table`, `board`, `tree`, `canvas`,
  `diagnostics`, or `placeholder`), and, depending on the kind, a `source`
  (what notes it shows) or the note it follows. A following panel shows the
  note of the last focused editor, without taking the keyboard.
- **Session**: the one editing state per note: its text revision,
  its stream of changes, its undo history. Several views of a note share it.
- **Mirror**: an editor view of a note or of a single block of it, bound to
  the session.
- **Diagnostic**: a message about a problem (with a position). Diagnostics
  are shown; they never block saving.

---

## 8. Three worked examples

All names are neutral (item, group, Alpha, Bravo). Use the same style in your
tests, fixtures and examples.

### 8.1 Inheritance

```markdown
---
group: "[[Alpha]]"
---

# Bravo

## Phase one

- [ ] Task one
- [ ] Task two
```

A schema field `group` can be inherited. Ask for the effective `group` of
"Task one": the task has none, its parent (the heading "Phase one") has
none, the file root has `[[Alpha]]`. So the answer is `[[Alpha]]`, with
`source: file root` and `depth: 2`. No property was written next to the
task.

If "Phase one" had `group:: [[Bravo]]`, the nearest scope wins and the
answer would be `[[Bravo]]` from the heading. If the same key appears twice
*in one scope*, that is a conflict: report a diagnostic and give **no**
value (do not fall through to the parent).

### 8.2 A value stored in the app

A schema can say a field `status` has `storage: app`. Then the value is
not in the Markdown at all:

```
 catalog event:  property.set
                 entity = note N (its catalog entity ID)
                 key    = "status"
                 value  = "done"
                 based on the heads [E1]   ← this is the app revision
```

- Two devices that set it at the same time both write an event. Both stay.
  The one with the larger `(lamport, device_id)` is *current*, and the
  conflict stays visible until someone resolves it with an event that names
  every competing head.
- A rename inside the app keeps the value, because it is attached to the
  note's entity ID, not its path. A rename outside the app does not: the app
  lists the values as orphaned and asks the user to confirm the new path.
- The same field in *both* stores (Markdown and catalog) is a **storage
  conflict**. Do not pick one.

### 8.3 Moving a block to another note

Dragging a block that has an authored `^id` into another note is a
six-step, crash-safe operation. Steps (REQ-PAT-08):

1. Plan: list every note that links to `[[Source#^id]]` or
   `![[Source#^id]]`.
2. Write the plan into the local **journal**, with the revision of each file.
3. **Write the destination note with the block and its anchor. This is the
   commit point.** A failure before this changes nothing.
4. Rewrite each referring note, each with a revision check.
5. Remove the block from the source.
6. Append the identity-transition event and clear the journal.

After an interruption the app offers Finish and Dismiss, and neither deletes
text. The worst case is the block existing in both notes, never in
neither.

---

## 9. "Declare, don't hardcode": what it means in code

| If you are about to... | Do this instead |
|---|---|
| Check a note's type by name | Ask the core for the notes a schema matches. The schema names its own selector. |
| Show a special panel for some property | Render the declared field with the control its schema declares (`widget`, `type`). |
| Add a default view, layout, or key binding as a file the app creates | Don't. The app has a small **in-code fallback** layout and keymap only. Deleting every file in `.notes-app/` must still give a working app. |
| Pick a color, size, or font in a component | Use a semantic token from `app/src/styles/tokens*.css` (for example `--surface-base`, `--text-primary`, `--accent`). Add a token if none fits. |
| Write a property name in a test | Use neutral names: `item`, `entry`, `owner`, `status`, `group`, notes `Alpha`, `Bravo`. |
| Add support for a "new kind of note" | You do not. The user declares kinds in a schema file. |

The only names the code may know: the interop keys `tags` and `aliases`,
and the three file fields `name`, `path`, `modified` (which come from the
file itself and are written `{ "file": "name" }`). Anything else needs a
recorded decision in the roadmap first.

---

## 10. Positions, bytes and the offset helper

The core thinks in **UTF-8 byte offsets**. The editor (CodeMirror) thinks in
**UTF-16 code units**, over text where every line ends in `\n`. The two
disagree whenever a line has an emoji, an accented letter, a Windows line
ending, or a byte-order mark.

The rule: **all conversion between the two goes through one helper,
`SourceOffsetMap`.** It is built from the exact bytes of one file revision
and never edited. If you find yourself adding or subtracting from an offset
in a component or feature, stop: that belongs in the helper.

Other facts: a UTF-8 BOM is remembered and written back. Files keep their
own line endings unless the user explicitly asks to normalize them (the Host
command is `note_normalize_line_endings`; the app has no button for it yet).
A file that is not valid UTF-8 opens read-only.

---

## 11. What exists today and what is new

[status.md](status.md) lists every rule with what is built and which check
proves it. Most are built.

**Do not trust a status line. Trust the code.** Before you start a task,
look at what is really there (search the code, run the tests) and write
down what is done, half done, and missing.

**RDF coverage** is a read-only palette command that lists what RDF export has no term for (`REQ-ONT-44`).

---

## 12. What to update with a change

From `AGENTS.md`:

- When behavior changes, update the rule, its topic spec if there is one, and
  its row in [status.md](status.md) in the same pull request.
- Do not otherwise edit `docs/implementation-roadmap.md`. If it looks wrong
  or unclear, say so in your report.
- After a Host API change, regenerate the TypeScript types (see
  [development.md](development.md)) and run `node tools/check-spec.mjs`.

---

## 13. Mistakes that small models make here (do not make them)

1. **Reading the whole roadmap.** It is huge. Look things up by heading or
   rule ID (`REQ-*`, `INV-*`).
2. **Inventing an API** that you did not find in the code. Search first. If
   it does not exist, either build it as part of the slice (Rust owns it) or
   report it.
3. **Hardcoding a name** (a property, type, panel, color).
4. **Doing offset arithmetic** outside `SourceOffsetMap`.
5. **Sending SQL or a formula string** from the UI.
6. **Writing the Markdown file directly** from anywhere except the core's
   revision-checked save.
7. **Rewriting the whole front matter** to change one value.
8. **Treating a missing or evicted file as deleted.**
9. **"Fixing" a diagnostic by blocking the save.** Diagnostics inform.
10. **Building parts that are not approved** (anything marked deferred or
    gated) because they sound useful.
11. **Adding compatibility code for old data formats.** The app has never
    shipped, so there is no old data to carry.
12. **Hand-editing generated bindings.**
13. **Making the UI the place the logic lives.** If it is about notes,
    properties, links or files, it belongs in the core.
14. **Declaring victory without running the thing.** Tests pass is not the
    same as it works. Run it and look.
15. **Doing five things in one commit.** One concern per commit.

---

## 14. Where to look things up

| I need to know... | Look here |
|---|---|
| What a word means | The list of words above, or the [rulebook glossary](implementation-roadmap.md#glossary) |
| The folder layout of a vault | [Storage and sync](spec/storage-and-sync.md) |
| How properties, scopes and inheritance work | [Properties and schemas](spec/properties-and-schemas.md) |
| How an edit is written safely | [Patching and moves](spec/patching-and-moves.md) and `docs/save-contract.md` |
| How block IDs and moves work | [Identity and catalog](spec/identity-and-catalog.md) |
| What a formula can do | [Queries and views](spec/queries-and-views.md) |
| How the window is laid out and styled | [Workbench and styling](spec/workbench-and-styling.md) |
| How extensions are declared and run | [Extensions and CLI](spec/extensions-and-cli.md) |
| The tables the index has | [schema.sql](contracts/schema.sql) |
| A legacy decision (`D#`) | [The legacy ID map](archive/legacy-id-map.md) |
| Commands to build and test | [development.md](development.md) |