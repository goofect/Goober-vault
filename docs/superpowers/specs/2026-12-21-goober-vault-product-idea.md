# Goober-vault: the cleaned-up idea

- **Date:** 2026-12-21
- **Status:** approved 2026-12-21
- **Based on:** the roadmap and the code at `bd47bcc`
- **Use:** this replaces Section 1 of the roadmap and sets the build order

## The idea

> **Goober-vault is a plain-Markdown notes app where links and properties can mean something.**

Write `depends_on:: [[Bravo]]` in a note, and the app treats it as a relation: Bravo shows it, views can use it, and a rule can follow it further. You choose every name. Your notes stay ordinary files.

It rests on three promises:

1. **Your files stay yours.** Notes remain readable in any Markdown editor, and everything else can be rebuilt or is stored beside them.
2. **Nothing is built in.** The app never decides your note types, property names, relations, or layout.
3. **Nothing is lost quietly.** Conflicts and errors are shown, never overwritten or hidden.

## The main problem

The app has the depth, but a new user cannot reach it.

I indexed the same three notes twice with the `notes` command line. The notes contain `depends_on:: [[Bravo]]` and similar lines.

| | Relations | Implied relations | Qualifiers |
| --- | --- | --- | --- |
| Plain vault | **0** | 0 | 0 |
| Same vault, plus a one-line `predicates.json` | 2 | 3 | 1 |

So the headline feature does nothing until someone writes a JSON file by hand. The same pattern appears elsewhere:

- The roadmap lists **15 kinds of file** a user can write in `.notes-app/`. The app can create **two** of them: views and layouts.
- The inspector's "Add property" menu lists only fields that a schema file already declares. Without a schema, there is no menu.

This was not the original plan. The archived roadmap (Section 6.1) says an undeclared link property "is a plain relation" and that no predicate is required for anything to work. That rule is missing from the current roadmap. The code follows it only once some other relation is declared: with none declared, a speed shortcut skips every typed link.

## Five things a user needs to know

The features stay. The number of ideas a person has to learn goes down.

| User-facing idea | What it does | What sits behind it today |
| --- | --- | --- |
| **Notes** | Write, link, embed, and search | Editor, Live Preview, mirrors, block moves, drafts, undo |
| **Types** | Say what a kind of note contains | Schemas, constructors, task statuses, formulas, `[[derive]]` rules |
| **Relations** | Say what a link means | Predicates, qualifiers, inference, concepts and schemes |
| **Views** | See notes as a table, list, board, tree, or canvas | Saved views, view blocks, filters, lenses |
| **Workspace** | Arrange and style the app | Layouts, keymap, themes, visual rules, CSS |

"Ontology," "predicate," "facet," "assertion," and "epistemic lens" become internal words. They stay in the specs but leave the interface.

**Meaning is added in steps, and each step works without the next:**

1. Write a property or a typed link. It works immediately.
2. Choose "Define" on it. The app asks simple questions and writes the file.
3. Edit that file by hand, if you want full control.

This keeps the rule against starter content. The app writes only what the user chose.

## Feature review

### Keep as the core

Notes, properties, relations, views, layouts, search, backlinks, conflict handling, the rebuildable index, the inspector, import, export, and backup.

### Combine

| Today | Becomes | Why |
| --- | --- | --- |
| `property_chain` and `[[derive_edge]]` | `[[derive_edge]]` only | Both build a relation from a chain of links. `derive_edge` covers the same chains and also allows a condition. |
| Schema `formula` and `[[derive]]` | One idea, "computed property" | Both give a read-only value. One belongs to a type; the other applies by rule. |
| Theme tokens, visual rules, and free-form CSS | One idea, "Look," with three levels | Users should not need to know which file holds a color. |
| Layout maker and layout editor | Layout maker, with its existing "Edit as JSON" button | The separate editor command is a second way in. |
| Problems panel, Conflicts panel, and separate rule and theme warnings | One Problems panel with filters | A person should look in one place. Inline marks stay. |
| Graph view and canvas | "Canvas" | They are the same saved-view kind under two names. |
| `in_degree` | `in_degree_distinct` and `in_edge_count` | It is already deprecated, and the app has not shipped, so nothing depends on it. |

### Keep as optional extras

These are useful, but the app makes sense without them. Each stays off or out of the way until wanted.

- **Encyclopedia library:** nearly a product of its own, at about 6,400 lines.
- **Extensions**
- **Command line, migrations, and context slices**
- **Real-time collaboration**

### Pause

The built parts stay. No new work goes in until the core is easy to use.

- WebGPU canvas rendering
- RDF, Turtle, and JSON-LD export, and the SKOS check
- Vocabulary packs
- Window materials
- More lens filters, such as `as_of` and `qualifier_filter`
- More collaboration work

### Missing

These are ordinary notes features that I could not find in the interface code:

- Pasting or dropping an image into a note
- An outline of the current note
- Jumping to a note from the command palette, which lists only commands; the sidebar search does open notes

## New build order

The old stages and `W1`–`W8` described how to get everything built. Every workstream now has code in the repo, though some, such as free-form CSS (`W2c`), are unfinished. From here, the order should follow what a user meets first.

1. **Typed links work without a file.** Restore the lost rule. An undeclared `key:: [[Note]]` becomes a plain relation and appears on the other note under its name. It gets no inverse, chain, or checks until defined.
2. **Add any property from the inspector,** with or without a type.
3. **Define a relation or a type in the app.** The app writes `predicates.json` or the schema file, and hand edits keep working.
4. **Fill the everyday gaps:** images, outline, and jump to note.
5. **Combine the duplicates** in the table above.
6. **Return to the paused list,** if real use calls for it.

## What this app is not

- A hosted service or an account
- A database that happens to export Markdown
- A formal ontology editor
- A set of ready-made templates

## How this fits the formal roadmap

The rulebook and topic specs from the earlier design still work. Three things change:

- This page becomes the rulebook's opening section.
- Build order follows the six steps above instead of stages and workstreams.
- The restored relation rule is a real behavior change, so it gets its own requirement and test.
