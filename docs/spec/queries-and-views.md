# Queries and views

How the `VUE` rules of [the rulebook](../implementation-roadmap.md#vue-queries-and-views) behave.

## Expressions

The grammar is `docs/contracts/expression.ebnf`. Expressions are evaluated in Rust; a pushdown to SQL must give the same result. Limits and breaches are `REQ-VUE-01`. Callers send typed specs (`REQ-VUE-02`).

The built-ins are listed in `REQ-VUE-03`. `today()` and `days_between(a, b)` work on calendar dates. `diagnostic_count` leaves some diagnostics out so that a formula cannot count itself (`REQ-VUE-04`).

## Saved views

A file in `.notes-app/views/` declares a `table`, `list`, `board`, `tree`, or `graph` view (`REQ-VUE-05`). Column and sort changes stay with the panel until "Save as view" (`REQ-VUE-10`). Rows with equal sort values are ordered by name, then path. An app write updates open views at once (`REQ-VUE-16`).

A view block's "Save as view" asks for a name when the block has none. A member an inline spec does not have, such as a misspelled one, is named in a note on the block.

Graph views also draw inferred note-to-note edges, one per predicate, source, and target, dashed, and only between rows the view matched (`REQ-VUE-19`). Tree views keep stored edges unless the person turns inferred ones on.

## Views without a file

`list` and `table` panels can run directly over a folder, tag, schema, expression, or focus (`REQ-VUE-06`). Their default columns come from the intrinsic fields `{ "file": "name" }`, `{ "file": "path" }`, and `{ "file": "modified" }`, and a table also takes the one schema that matches every row (`REQ-VUE-07`, `REQ-VUE-22`).

A `board` panel needs a saved view, because a layout panel declares no grouping field. The app offers only a saved view for it, and a hand-written board panel over anything else says that it needs one.

## Trees

`predicate` is required unless it comes from `source.view`. `dir` is `incoming` or `outgoing`, and defaults to `incoming`. `depth` defaults to the predicate's `max_depth`, or 12 (`REQ-VUE-08`). A node with several parents shows "also under N" (`REQ-VUE-09`).

A `tree` panel that follows focus may omit `source`; it then shows the tree under the open note.

A tree in a note's `view` block roots at that note. When the note takes no part in the relation, or is outside the view's source, it shows every branch instead, starting from the notes with nothing above them.

## Opening entries

A click opens the note of a list row, a tree row, a board card, or the name cell of a table row (`REQ-VUE-23`). Other table cells are only selected, which matches Enter. A tree row's arrow folds the branch.

## Rows and cards

A right click, Shift+F10 or the Menu key on a row or card offers to open its note in a new tab, rename it (by typing over its title) or move it to the trash. A read-only folder offers only the new tab.

A list row shows the note's name, its folder when it is in one, and the view's fields. A board card shows the same, with the fields below. A tree row shows the same, without `.md`. A list row's fields that do not fit one line wrap, and the row grows to hold them. Under 28rem of its own width a list or a tree puts the fields below the name; a tree row keeps to one line each, so a folder or field that does not fit is left out whole (`REQ-VUE-26`). The "also under N" and "inferred" marks always show, and a long name is cut short to make room for them (`REQ-VUE-09`). An embedded board and a board panel draw their columns with the same code.

## Linking notes

Under each note that links here the list shows the first linking line, started near the link when the line is long, with the link's name marked (`REQ-VUE-27`). A line is read only when its row is on screen. A note that cannot be read keeps its name and line numbers. With no linking notes only the words "No notes link here" show, and a click on the blank page around them puts the cursor at the end of the note's text.

## Notes linked to

In the links panel, under the linking notes, is each note the open note links to, in the order first written, with its folder. A link no file matches is marked as not created yet; choosing it opens the create dialog, and the new note takes the link's name. Attachments, `ref:` links, web addresses and links to the note itself are left out. The foot of a note lists only the linking notes, since its own links are already in its text (`REQ-VUE-30`).

## Search results

A note is found by its name, its text, its tags, the values in its front matter and the targets its links name.

Hits are gathered by note, in the order each note's first hit came: the note's name and folder, then its matching lines without their Markdown brackets, each with its line number (`REQ-VUE-28`). A word is marked where it starts one in the text, whatever its case.

## Empty, loading and failed lists

A list with no rows says so in one line. A read in progress shows its line only after a fifth of a second, so a quick read does not flash. A failed read shows the reason, a warning sign, and a "Try again" button that reads the same thing again (`REQ-VUE-25`).

## View controls

A saved view carries its controls in one row: columns, sort, filter, reset columns and save as view. Each is an icon, with its name in the tooltip and as its accessible label (`REQ-VUE-29`). Columns and sort open a small menu under the icon, which closes on Escape, on a click outside it, and when the other one opens. Save opens a form for the name and ID. These take the theme's menu, control and accent values, and a menu scrolls rather than run past the bottom of its panel (`REQ-VUE-31`).

The command "Insert a view" asks for the kind, an optional name and folder, and what the kind needs (a board's column property, a tree's or graph's relation), then writes the `view` block into the open note (`REQ-VUE-34`).

A list or a table also has a switch to the other one (`REQ-VUE-32`). It redraws the rows already read and writes nothing. The choice lasts while the panel shows that view; "Save as view" writes it as the new view's kind.

A list or a table can be narrowed by typing (`REQ-VUE-33`). The filter icon opens a box; the core keeps the rows whose folder and name, or a value in a shown column, holds the text, in either letter case. It searches every row, so the pages are cut from what is kept. The modified time is not searched, because it is drawn in the reader's own date format. The text is at most 256 characters, is not a formula, and is not saved. Escape or the icon closes the box and brings the rows back.

## View blocks

A fenced `view` block holds a saved view ID on one line, or an inline JSON spec:

````markdown
```view
{ "kind": "table", "source": "focus" }
```
````

Inside a block, `focus` and a tree's root mean the note that contains the block, not the focused pane. Blocks are interactive in Live Preview and live transclusions. They are static in hover previews, and in embeds and canvas cards that are not live, where they list the first rows and count the rest (`REQ-VUE-11`, `REQ-VUE-12`).

## Write-backs

Board columns are the declared choices in their order, then other values in order, then the notes without one. Equal numbers share a column, whether a note holds the value, a default gives it or a formula computes it. A column emptied while the board is open stays where it was, so the card can be moved back; it goes when the board is opened again, or when the view comes to group or drop by another field.

A board card moves by dragging it to a column, or with Alt and an arrow key (`REQ-VUE-24`). The value written is the column's, so `on_drop.set` must name the field in `group_by`, or in `column_field` when there is no `group_by`. A note with unsaved edits is saved first by the person; the move is refused until then.

A view can declare `on_drop` (move a card) and `on_connect` (draw a connection). Both use the inspector's patch path (`REQ-VUE-13`), and a connection is written at the scope the drag started from (`REQ-VUE-21`). A connection that fails domain or range asks first, and a predicate that declares neither is not checked (`REQ-VUE-14`).

Replacing a `cardinality: one` value is confirmed in two steps: the second request carries `replace_of`, the value expected there. The core keeps no state between the two, and the UI and the CLI's `--replace` share it (`REQ-VUE-15`).

## Lenses

A `lens` sits in a view's filter bar and can be set on views, view blocks, and `context.compile`. `include_inferred` is on by default for graph views and off for contexts. `max_inference_hops` is 1 to 32 and `qualifier_filter` holds up to 8 entries (`REQ-VUE-17`). `schemes` and `as_of` are deferred (`REQ-VUE-18`).

## Caches

Query caches carry the `cache_` prefix and can always be rebuilt. Differential tests compare them with reference views or Rust oracles after random edits (`REQ-VUE-20`).

A row that `where` cannot judge, because of a cycle or an unreadable linked note, is left out and its note is named with the view.
