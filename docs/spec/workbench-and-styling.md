# Workbench and styling

How the `WRK` rules of [the rulebook](../implementation-roadmap.md#wrk-workbench-and-styling) behave. There are no workspace modes.

## Layouts

`.notes-app/layouts/<id>.json` declares panes, splits, tabs, and docks over the panel kinds `editor`, `file_tree`, `record`, `list`, `table`, `board`, `tree`, `diagnostics`, and `canvas` (`REQ-WRK-03`).

| Panel | Carries |
| --- | --- |
| `file_tree`, `diagnostics` | Neither `source` nor `scope` |
| `editor`, `record` | Neither; they follow a session |
| `list`, `table`, `board`, `tree` | `source`; a following `tree` defaults to `{ "focus": true }` |
| `canvas` | `view`, a saved view ID |

A `canvas` panel shows a saved view whose file says `"kind": "graph"`. There is no `graph` panel kind.

Layouts are edited in the layout maker. Its "Edit as JSON" button, also the `layout.maker.show_json` command, opens the JSON editor. Interface text says "relation", "type" and "property" (`REQ-WRK-25`).

The `diagnostics` panel is the Problems panel. **All** lists vault diagnostics, identity reviews, conflicts and theme warnings together; **Conflicts**, **Reviews** and **Theme** show one of those three. Each list loads on its own, so one failed request does not hide the others. The status bar shows counts only (`REQ-WRK-07`).

"Show problems" brings the layout's `diagnostics` panel forward. A layout without one gets the panel as a tab in its right dock, or in a right dock made for it, until the layout or folder changes. The added panel is in no file. Choosing a row, or the note's name in it, opens that note.

For screen readers, the workspace's centre is the page's one main landmark and holds its level-one heading, the folder's name. A note pane is a named group, not a landmark, because there can be several.

`id` and `name` are optional and default to `<layout-id>:<tree-path>:<kind>` (`REQ-WRK-05`). `follow_focus: true` tracks the last focused editor (`REQ-WRK-06`). Without a usable layout the app opens its fallback of file tree, editor, and record (`REQ-WRK-04`). The layout maker is described in [free-form-css.md](../free-form-css.md#4-layout-maker) (`REQ-WRK-08`, `REQ-WRK-09`).

A list that cannot be read, such as the tags or the notes in "Go to note", says why instead of looking empty. The Problems panel announces loading only before a list's first reply.

## Commands and keys

Every action is a command in one registry, run from the palette or a key. `keymap.json` lies over the built-in bindings (`REQ-WRK-10`). A `when` clause joins atoms with `&&`: `panel:<kind>`, `selection`, `dirty`, `clean`, `schema:<id>`, each negatable with `!` (`REQ-WRK-11`). Schema matching order picks values, not `when` atoms, so a note that matches two schemas satisfies both. A key pressed while an input method is composing, such as the Enter that accepts a candidate, belongs to the input method: it runs no command and confirms no field.

While a modal dialog is open, a key runs no command behind it. Zoom still works, and in the open palette `Mod+P` and `Mod+K` switch between commands and notes.

While a modal dialog is open, a key runs no command behind it. Zoom still works, and in the open palette `Mod+P` and `Mod+K` switch between commands and notes.

"Go to note" (`note.open`, `Mod+K`) opens the same palette on the folder's notes, matched by name or alias. Declared concepts are left out (`REQ-WRK-01`).

"Show tags" and "Show outline" open the sidebar if it is hidden or its dock is folded, and move focus to the chosen tab.

## Constructors

A schema can declare how to make a new note of its kind. The picker offers those recipes, with range schemas preselected for an unresolved typed link (`REQ-WRK-12`).

## Look

Three things change how the app looks, from broad to narrow:

1. **Theme tokens.** `themes/bindings.json` picks a `.tokens.json` file. A theme applies whole or not at all, and contrast and line height are checked (`REQ-WRK-13`, `REQ-WRK-14`). `--window-material` is `none`, `auto`, `vibrancy`, `mica`, or `acrylic`; reduced transparency means `none` (`REQ-WRK-18`).
2. **Visual rules.** `[[style]]` entries in `rules/*.toml` choose which items look different by setting `--rule-*` tokens and a `style_tag` (`REQ-WRK-15`, `REQ-WRK-16`).
3. **CSS.** `themes/free-form.css` decides how things are drawn. It never decides which notes a rule matches.

The full contract for CSS, its makers, limits, diagnostics, and tests is [free-form-css.md](../free-form-css.md). The core can parse and filter the file and write style maker blocks (`REQ-WRK-19`, `REQ-WRK-23`), but the app does not load the file or offer a style maker yet. Turning it on, protected rules, hooks, and recovery are not built (`REQ-WRK-20`, `REQ-WRK-21`, `REQ-WRK-22`). Layout maker actions are commands (`REQ-WRK-24`).

Styles for view blocks and canvas cards are scoped by `data-scope-id`, with `@scope` where the webview has it (`REQ-WRK-17`).

The chosen sidebar tab is underlined, so color is not its only mark, and the tabs control one tab panel named by it.
