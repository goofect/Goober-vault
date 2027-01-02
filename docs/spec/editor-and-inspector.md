# Editor and inspector

How the `EDT` rules of [the rulebook](../implementation-roadmap.md#edt-editor-and-inspector) behave. The editor is CodeMirror 6. Lezer draws it, and Comrak owns structure.

## The inspector

The `record` panel follows the active note or block.

- Its own properties come first. Those a type declares follow the type's order, and the rest follow the order in the note. Every value starts at the same place, whatever the length of the names. A link shows the name of its note, not its brackets.
- Where a value comes from shows only when that is not the note itself: "Kept in the app", "Default", "Computed", or the scope it was set in.
- "Edit YAML" puts the cursor in the properties at the top of the note, which opens them as text.
- More than five inherited or computed properties collapse into a muted group. Optional fields that nothing asserts stay behind "Add property" (`REQ-EDT-04`).
- A `required` or `x-notes.prompt: true` field with no value is an empty slot. It is reachable by Tab, writes nothing, and does not take focus when the note opens (`REQ-EDT-05`).
- Array controls follow the schema's `items`: `type`, `enum`, `format`, `minimum`, `maximum`, `x-notes.widget`, and `x-notes.kind`. A list that no type describes gets text, link, number, or yes-or-no controls when all its items are of that one kind, and is read-only when they are mixed (`REQ-EDT-06`).
- A link slot's picker ranks and labels like `[[` completion and stays inside the predicate's `range`. It finds a note by the same words: each in its name, its folders, or one of its labels (`REQ-EDT-07`).
- A muted default has "Set value". A field with no default has no such action (`REQ-EDT-08`).
- A failed load says why. The message goes when a later load succeeds.
- A box saves when it is left. Clicking another note leaves it, and the edit still goes to the note it was typed for.
- Enter saves a box and leaves the focus in it. After a new list item the focus is on the button that adds the next one. An edit made while the one before it is written, saved or read back waits for it. If the note is left before its turn, the status bar says that it was not saved. A list item that another edit has moved is not changed or removed, and the panel says so.
- A control that cannot hold the stored value shows the value as written instead, and says what is wrong with it: not one of the choices, not a date, not yes or no, not a number. A datetime with a time zone is sound, and is shown and edited as text so that the zone stays. Nothing is rewritten by being shown.
- In a link box, picking a suggestion saves it, and Enter with no matching note links to the name as typed. Text left there without either is not saved: the saved link shows again and the panel says so.
- A value on several lines is shown with its lines and is edited only through "Edit YAML", since a one-line box would drop the breaks. A list with such an item is read-only.
- Text a box cannot read as its type, such as letters for a number or a date with a part missing, writes nothing, and the panel says so. A number box for a saved value then shows that value again. Numbers are typed into a text box with a number keypad, so that what was typed can be read. Emptying a number box still clears the value.

## Sessions and mirrors

One canonical session exists per vault and note. Transclusions and canvas cards are live mirrors of a slice of it (`REQ-EDT-09`, `REQ-EDT-13`). Edits are sent after about 150 ms idle, and an incremental block-level parse is allowed only if differential tests match it to a full parse (`REQ-EDT-10`).

A mirror checks each edit with Comrak compiled to WebAssembly (the content security policy allows `'wasm-unsafe-eval'` for this) and refuses one that would split its block (`REQ-EDT-11`). Embeds carry their path, so a block that recurs stops there (`REQ-EDT-12`).

A note that nests more deeply than the limit in `docs/contracts/defaults.toml` is rendered as plain text with a notice.

## Live Preview

Live Preview combines `Decoration.replace`, a `StateField`, and `EditorView.atomicRanges` (not the deprecated `PluginField.atomicRanges`), rebuilt for changed ranges and a margin around the viewport (`REQ-EDT-14`, `REQ-EDT-15`).

Before block widgets grow, a spike (`app/spikes/stage-4/`) checks, on each engine: boundaries between block replacements and point widgets, drag-selection flicker, viewport clipping in find and print, view-tree corruption signs (`ChildCursor.findPos`, `measureVisibleLineHeights`, `drawForLine`, `posAtCoords`), and Chinese and Korean input, including WebView2 issues `#5475` and `#5637` (`REQ-EDT-18`).

A note's text starts without its properties. While they are hidden, no key reaches them: a note opens with the cursor in its text, and select all takes the text alone (`REQ-EDT-15`). Opening the properties as text, or a search hit in them, shows them and makes them ordinary text. The button beside the palette, or "Go to this note's properties" in the command palette (`note.properties`), opens them in a card over the note's corner, on the note's own paper (`REQ-EDT-04`). Each property is a ruled box with the name over the value, and a value is changed in its box. The buttons at the card's top add a property, open the properties as text, and close the card, as Escape does. The card stays open from note to note until it is closed. What comes from elsewhere starts folded. A layout can put them above the text, under it, or along the bottom instead, or leave them out ([Layouts](workbench-and-styling.md#layouts), `REQ-WRK-41`). There they are always open, so the command moves the focus to them.

The card holds the note's own properties. A block's are in a `record` panel, which the Layout editor can put in any space and which follows the cursor. While such a panel on screen shows the same note, the note has no button and no card, so no value is on screen twice. A note that opens with its own name as a level-one heading is drawn without its title above it. That is decided when the note is opened or renamed, never while a person types.

## Indented text

Markdown gives the spaces at the start of a paragraph's lines no meaning, and people use them to set text under an outline item. Live Preview draws them, and never changes them (`REQ-EDT-22`).

- **Width.** Each space is drawn half an em wide, as before a list marker, and a tab goes to the next multiple of four. So text three spaces in lines up with the text of `1. ` above it. A bullet is drawn as wide as a number, so text under it lines up with the bullet's text too. No-break spaces, which pasted text often brings, count as spaces.
- **Wrapped lines** start under the first word of their line. This holds for paragraphs, for text under a list item or a task, and for footnotes. Headings, quotes, code, tables, math and HTML are drawn as before.
- **Roman numerals.** `i.`, `ii.` and `iii.` are plain text in Markdown, so nothing keeps their spaces even. One that is one to three spaces short of the numeral before it is drawn in line with that one. One further in, or four or more short, is drawn where it is, so nesting shows. A heading or a numbered line (`2.`, `3.1)`) starts a new outline. Upper and lower case are separate outlines. The lines do not become a list: Enter does not continue them, and the index sees plain text.

## Tables

A table is drawn with its cells formatted, and is edited where it is drawn (`REQ-EDT-23`). A click on a cell opens it as a text box that holds the cell's Markdown. A click on a link or a tag in a cell still follows the link or opens the tag. While a cell is open, the table is not turned into text.

| Key in a cell | What it does |
| --- | --- |
| Tab, Shift+Tab | The next or previous cell. Tab in the last cell adds a row |
| Enter, Down | The cell below. From the last row, the line after the table |
| Up | The cell above. From the header, the line before the table |
| Left, Right | At the start or end of the text, the previous or next cell |
| Escape | The line after the table, or the one before it when there is none |
| Shift+F10, the Menu key | The cell's menu, as a right click opens |

In a cell of several lines, Up and Down leave it only from the start or end of its text. An arrow key that would go from the text into a table goes into its first cell, or into its last row from below. There is no other line in a note that is only a table, so Escape shows its Markdown there.

The menu inserts a row above or below and a column left or right, deletes the row or the column, and has "Edit as Markdown", which puts the cursor in the table's text. The header row and the last column cannot be deleted, since a table needs both. While text is selected in the box, a right click opens the system's menu, which can copy it. A "+" for a row and one for a column show while the pointer or the focus is in the table. The "+" for a row goes before a `^block-id` written right under the table, because that line reads as a row.

What is written:

- Only the cell's own text changes. Padding, alignment, the other cells, and the quote marks or indentation before a row stay as they are. Tables are never lined up again.
- A bar is written `\|`, in code and links too, and `\|` is shown as a bar. A bar typed after a backslash is escaped by it already, so the box then shows the bar alone. A cell that ends in a backslash gets a space before its closing bar.
- A pasted line break becomes a space, because a row is one line.
- A row with too few cells gets the missing ones when one of them gets text. Cells past the header's last column are shown and kept, though other Markdown tools leave them out.
- A row with no bar at its start gets one when its first cell becomes empty or starts with anything but a letter or a number, which could read as a list or a quote. An empty cell gets a closing bar where the row would lose it.
- A new row or column is empty. A column is added to each row that reaches it.

Every input goes to the note's text at once, so saving, drafts, sync and undo treat it as typing. An input method's text is written when the composition ends. The box follows its cell through changes made elsewhere: it shows the new text, and closes without writing when the cell is gone. Mod+Z in the box undoes in the note.

Rows split into cells as Comrak splits them, held by `spec/table-cells.json`, which both parsers are tested against. The box is an ordinary text field inside the widget that already replaced the table, as the inputs of a `view` block are. No other text is replaced, so `REQ-EDT-18` still stands. Suggestions for `[[` and `#`, and the keys for bold and italic, do not work in a cell; "Edit as Markdown" has them.

## Keys for formatting and tasks

In the text, Cmd or Ctrl with B makes the selection bold or plain again, and with I italic; with nothing selected the marks appear around the cursor, and the same key after typing steps over the closing one (`REQ-EDT-24`). Cmd or Ctrl with L completes or reopens the task on each selected line, by the same rule as clicking its box. A read-only note is not changed.

In a list, Tab puts an item under the one above it, in line with the items already there or with that item's text, so `2. b` goes in by three spaces and becomes `1. b`. What is under the item goes with it, and the numbers after it count on. Shift+Tab takes the item out again, and the items below it in its list go under it. An item with nothing above it to go under stays. Outside a list, Tab indents by two spaces. Enter on an empty item leaves one level (`REQ-EDT-24`).

## A kept draft

A note with a stored draft cannot be typed in until the draft has been read, so typing never gets ahead of it. A draft that differs from the file comes back as a conflict.

## Pasted and dropped images

The file goes in the note's folder. A pasted one is named `Pasted image YYYYMMDDHHMMSS`, and a dropped one keeps its name. If any file in the vault has that name, the new one gets " 2", " 3" and so on, so `![[name]]` can only mean the new file. A failed save inserts nothing and shows the error. A file over 25 MiB is refused. A dropped file of another kind is refused, and a file dropped outside the editor does nothing (`REQ-EDT-01`).

## Outline

A third sidebar tab beside Notes and Tags lists the open note's headings. It reloads when the note or the index changes, and a note without headings says so. The headings are nested lists. The one the cursor is under is marked as current, and choosing one moves focus to the text. Left, Right, Home and End move between the tabs, and `show-outline` opens it (`REQ-EDT-02`).

## Saving and conflicts

The editor reaches the host only through `EditorBackend` (`app/src/features/editor/contract.ts`). The Host API itself is the generated TypeScript bindings.

- Every save sends the revision the buffer was loaded or saved as. The host refuses it when the disk differs, and the editor never retries by itself. One save runs at a time; requests made meanwhile become one follow-up.
- Autosave runs 1.5 s after the last edit and no later than 5 s after the first unsaved one, and also on blur, on Mod-S and on leaving the note. It never runs on a conflicted, read-only or loading note. Nothing asks "save changes?".
- The buffer is LF-only, but revision-checked edits keep untouched bytes, each line ending and a BOM. A `lossy` note opens read-only.
- Text that cannot be saved (conflict, note removed, failed save) is kept with `draft_put`, on the same timing, in per-vault app data. It is deleted only once saved, discarded or restored.
- An outside change reloads a clean buffer silently. A dirty one conflicts: use the disk version, keep mine and overwrite, or compare. An embed shows the same conflict, with a button that opens the note.
- Events for the note that arrive during a save wait for it, and one whose hash is the new base is ignored. `note_check` runs when the window regains focus.
- Closing the window or quitting waits up to 15 s for every editor to flush. A failure cancels the close.
- Edits to the text come only from deliberate actions. HTML is drawn only after the Rust sanitiser (`notes_core::sanitize_html`) has cleaned it. `![[note]]` embeds use `embed_load`.

## Reload and undo

A clean note reloads an outside change. A dirty one gets a three-way compare (`REQ-EDT-16`). `Cmd+Z` covers Markdown transactions and catalog events together (`REQ-EDT-17`).

The last 20 notes left keep their undo steps, selection and scroll position until the app quits. The steps return only to the same catalog note at the same path, open for writing, with exactly the text they were made on, so undo never puts old text over newer text. A shared note keeps its place but not its steps. A place in a file that changed is cut to its length, and a link to a heading or line goes there instead.
