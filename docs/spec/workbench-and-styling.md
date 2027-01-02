# Workbench and styling

How the `WRK` rules of [the rulebook](../implementation-roadmap.md#wrk-workbench-and-styling) behave. There are no workspace modes.

## Layouts

`.notes-app/layouts/<id>.json` declares panes, splits, tabs, and docks over the panel kinds `editor`, `file_tree`, `record`, `list`, `table`, `board`, `tree`, `diagnostics`, `canvas`, `search`, `tags`, `outline`, `links`, `relations`, `trash`, `buttons`, `heading`, `text`, `picture`, `line`, and `ornament` (`REQ-WRK-03`).

| Panel | Carries |
| --- | --- |
| `file_tree`, `diagnostics`, `search`, `tags`, `outline`, `links`, `relations`, `trash` | Neither `source` nor `scope` |
| `buttons`, `heading` | `items` or `text`, and no source |
| `editor`, `record` | Neither; they follow a session |
| `list`, `table`, `board`, `tree` | `source`; a following `tree` defaults to `{ "focus": true }` |
| `canvas` | `view`, a saved view ID |

A `canvas` panel shows a saved view whose file says `"kind": "graph"`. There is no `graph` panel kind.

Layouts are made and changed with [the Layout editor](#layout-editor). "Edit as JSON" under its "More looks", also the `layout.edit_json` command, opens the JSON editor. Interface text says "relation", "type" and "property" (`REQ-WRK-25`).

The `diagnostics` panel is the Problems panel. **All** lists vault diagnostics, identity reviews, conflicts and theme warnings together; **Conflicts**, **Reviews** and **Theme** show one of those three. Each list loads on its own, so one failed request does not hide the others. The status bar shows counts only (`REQ-WRK-07`).

"Show problems" brings the layout's `diagnostics` panel forward. A layout without one gets the panel as a tab in its right dock, or in a right dock made for it, until the layout or folder changes. The added panel is in no file. Choosing a row, or the note's name in it, opens that note.

For screen readers, the workspace's centre is the page's one main landmark and holds its level-one heading, the folder's name. A note pane is a named group, not a landmark, because there can be several.

`id` and `name` are optional. `id` defaults to `<layout-id>:<tree-path>:<kind>` and `name` to a word for the kind, such as "Note", "Files", "Properties" or "Problems" (`REQ-WRK-05`). `follow_focus: true` tracks the last focused editor (`REQ-WRK-06`): an editor pinned to another note counts, until another note is opened or that editor closes. Without a usable layout the app opens its [built-in layout](#the-built-in-layout) (`REQ-WRK-04`). A button over the note opens its properties there (`REQ-EDT-04`). Each change from the app is one layout edit, and resizing outside the Layout editor stays on the device (`REQ-WRK-08`, `REQ-WRK-09`).

A list that cannot be read, such as the tags or the notes in "Go to note", says why instead of looking empty. The Problems panel announces loading only before a list's first reply.

**Lists that stand alone.** `file_tree` is the whole sidebar: the folder's name, which opens a menu for the folder, with buttons for a new note (left out of a read-only folder) and the command palette, then search, files, tags and outline. `items`, written as in a `buttons` panel, names other buttons for that place, and `[]` leaves none (`REQ-WRK-32`). `menu`, written as in a button, names what the folder's menu holds, and with `[]` the name opens another folder instead. An `items` or a `menu` that is not a list is reported as `layout_button_invalid`, and the app's own is shown. A layout may also give `search`, `tags`, `outline` or `links` a panel of its own (`REQ-WRK-27`). The sidebar then leaves that list out, and the open note leaves "Linked from" out while a `links` panel is on screen. Closing the panel puts it back. Search results show in the `search` panel, or else in the sidebar, or else in the `tags` panel. `outline` and `links` follow the same note as a following panel. "Search the folder", "Show tags" and "Show outline" bring the list's own panel forward when there is one.

**Buttons and headings.** Two small pieces hold no notes (`REQ-WRK-32`):

```json
{ "kind": "buttons", "items": [{ "label": "Add", "command": "new-note" }, { "layout": "alpha" }] }
{ "kind": "heading", "text": "Alpha" }
```

A button has one of a `command`, by its ID in the command registry, a `layout`, by its ID, a `note`, named as a link in a note would name it, and a `menu`. Without a `label` it shows the name of what it does. One whose command or layout is not there is shown but cannot be pressed, and says why. While the Layout editor is open none can be pressed, on the status bar as elsewhere. An item with none of them, or with more than one, is left out and reported as `layout_button_invalid`. Alone in a space, neither piece shows a tab. In the Layout editor these are the pieces [ButtonGroup and Heading](#pieces), filled in behind "More".

An `icon` shows a picture in place of the words, which are then its name on hover and for a screen reader: `go-to-note`, `search`, `commands`, `views`, `library`, `problems`, `trash`, `layout`, `settings`, `back`, `forward`, `more`, `plus`, `new-note`, `new-folder`, `note`, `files`, `folder`, `tags`, `outline`, `links`, `relations`, `properties`, `style`, `sidebar`, `light`, `backup`, `import`, `export` or `sparkle`. A name this version does not know leaves the words. A space that holds only pictures starts at its top, so a narrow one is a strip of icons.

```json
{ "kind": "buttons", "items": [{ "icon": "layout", "label": "Layout", "menu": [
  { "list": "layouts" }, { "command": "layout.arrange", "line": true }
] }] }
```

An entry of a `menu` has a `command`, a `layout`, a `note` or a `list`, and may have a `label`. `line: true` draws a line above it. A `list` stands for what there is now: `views` for the saved views, `layouts` for the built-in layout and the folder's own, `extensions` for the commands extensions add. A menu opens no other menu. An entry that cannot be used now is shown dimmed. A bad entry makes the button that holds it invalid.

An `editor` panel may carry a `menu` too: what the last button of the bar over its notes opens. Whatever is chosen there is done to that note. `[]` leaves the button out.

**Words, pictures, lines and ornaments.** Four more pieces hold nothing to work in (`REQ-WRK-44`):

```json
{ "kind": "text", "text": "Alpha\nBravo" }
{ "kind": "picture", "image": "alpha.png", "fit": "cover" }
{ "kind": "line", "line": { "width": 2, "style": "double", "color": "#336699" } }
{ "kind": "ornament", "ornament": "curl", "color": "#336699" }
```

`text` is shown as written, never as Markdown or HTML. `image` is the name or path of an image in the folder, found as a link in a note would find it; `fit` is `contain`, the default, or `cover`, which fills the space and cuts off the rest. A line runs along the longer side of its space, and takes the same `width`, `style` and `color` as a line between spaces. `ornament` is one of `burst`, `sparkle`, `curl`, `dots` or `arch`, in the ornament color unless it has its own. Alone in a space, none of them shows a tab. A value of the wrong type shows the panel as unavailable.

**A note's properties.** An `editor` panel may carry `properties`, which says where its notes show them (`REQ-WRK-41`):

| Value | Where |
| --- | --- |
| `card` | In a card that a button over the note opens. The same as leaving the member out |
| `above` | In boxes above the text |
| `below` | In boxes under the text, before "Linked from" |
| `strip` | In one line along the bottom of the note's space, which stays while the text scrolls. It scrolls sideways when there are many. Relations, warnings and what you open take lines above it. Together they get at most 40% of the note, and past that each scrolls by itself |
| `hidden` | Nowhere. The command `note.properties` still opens the card |

Any other value is reported as `layout_properties_invalid`, and the card is used. In the Layout editor, a space that holds a note has a small picture of each place behind "More". A `record` panel on screen for the same note takes the place of all of them (`REQ-EDT-04`).

A dock may carry `size`, its share of the window from 0.02 to 0.9. Without one it is 0.2. A value outside that range is reported as `layout_dock_size_invalid` and 0.2 is used. A size this device has set by dragging still wins (`REQ-WRK-09`).

**Sides.** `side.left`, `side.right` and `side.bottom` fold the dock on that side to its strip and open it again (`REQ-WRK-53`; Ctrl or Cmd, Alt and backslash for the right, Ctrl or Cmd and J for the bottom). They change this device only, and say so when the layout has nothing there. The palette lists one command for the left side, "Show or hide the left side" (Ctrl or Cmd and backslash), which hides the sidebar in the plain window.

**The command list** leaves out a command that could do nothing now, such as one for a note when none is open.

**A space's menu.** A right click on a space's tabs, buttons or background offers what the buttons do: fill the window, fold to a strip and, in a vault that can be written, style the space (`REQ-WRK-54`). A right click on a text field, the editor, selected text, a link, a picture or anything with a menu of its own is left to it. While a panel is closed, the menu and the command "Reopen closed panels" (`panel.reopen`) draw the layout again with every panel in its place, and so does a closed panel's name on a dock's strip. In a note, a right click on the text opens the system's menu. Beside a line, or with the keyboard's menu key, the menu offers Paste, Select all and Extract block to note. With no text on the clipboard, as with an image alone, Paste changes nothing and says so in the status bar.

**Names for your CSS.** A space, a dock or a floating piece may carry `hooks`, such as `"hooks": ["alpha"]`, with up to eight names, each a lowercase letter and then up to 31 lowercase letters, digits and hyphens (`REQ-WRK-64`). Each shows as `data-hook` on what carries it, for the [free-form CSS](../free-form-css.md#18-hooks-contract). A name that cannot be used is reported as `layout_hooks_invalid` and left out. The app gives no name a meaning. In the Layout editor, "CSS names" behind "More" has a box for them, separated by spaces or commas; a list with a name that cannot be used changes nothing. A dock's names are those of the space that shows it.

**Keeping a size.** A space or a dock may carry `keep`, such as `"keep": { "width": 240 }`, with a width, a height, or both, from 20 to 10,000 pixels (`REQ-WRK-29`). When the window changes size, it keeps that and the others share the rest in their own proportion. A width kept by one space holds for the whole column it is in, and a height for the whole row. It gives way only when a space that stretches would get under 100 pixels, or when every space in the row keeps its size. A dock uses the direction it is sized in, takes at most half the window, and `keep` goes before `size`. A value that cannot be used is reported as `layout_keep_invalid`, and the space stretches. Dragging a space that keeps its size stores the new pixels in this device's `kept_sizes`.

### Small pieces

Some pieces show one thing (`REQ-WRK-73`). A `form` says how a piece is drawn where its kind has more than one way:

```json
{ "kind": "buttons", "form": "switch", "items": [{ "command": "toggle-density" }] }
{ "kind": "label", "value": "notes", "text": "{} in this folder", "form": "badge" }
{ "kind": "property", "property": "alpha", "form": "select", "options": ["one", "two"] }
```

| `kind` | `form` | What it is |
| --- | --- | --- |
| `buttons` | `filled` | Buttons in the accent color |
| `buttons` | `toggle`, `switch` | Commands that turn something on and off, drawn pressed or as a switch while it is on: `toggle-theme`, `toggle-density`, `side.left`, `side.right`, `side.bottom`, `layout.note_bar` and `view.background.toggle`. Without a `label` each has the word for what it turns. Any other command stays a plain button |
| `buttons` | `link`, `bar` | Buttons drawn as links, or as one bar |
| `search` | `field` | The search box alone. What it finds shows over the window while the box or a result has the focus |
| `label` | `badge`, or none | A few words. `value` is `notes` or `problems`, which are counts, `note` or `folder`, which are about the open note, or `property`, with the name of one in `property`. `{}` in `text` stands for the value. Without a `text` the value shows with its own words, and without a `value` only the text does |
| `property` | `text`, `number`, `date`, `select`, `checkbox` | One property of the open note, saved and undone as in the `record` panel. A property the note does not have yet shows an empty box. What a type declares for it comes first. Where no type does, `form` is the box, and `options` are the choices of a `select` |
| `path` | | The folders of the open note and its name. A folder is a button while the Files panel is on screen, and shows itself there |
| `surface` | | An empty card, for other pieces to stand on |

A form of another kind shows the panel as unavailable. Alone in a space, none of them shows a tab. A `label` can move as a text does.

### Floating pieces

A layout may list pieces that lie over the window and take no room from its spaces (`REQ-WRK-43`):

```json
"floating": [
  { "tabs": [{ "kind": "outline" }], "x": 12, "y": 24, "width": 260, "height": 320, "anchor": "top-right" }
]
```

`x` and `y` are the piece's distances in pixels from the corner `anchor` names: `top-left`, the default, `top-right`, `bottom-left` or `bottom-right`. They run from 0 to 10,000, `width` from 40 and `height` from 16, both to 10,000. A piece is never pushed past a side of the window, and one larger than the window is as large as the window. Later entries lie over earlier ones. `"bare": true` leaves off the frame and background. A piece holds panels as a space does, with names to choose between them when there are several, and may carry a `look`. Pieces with the same `group` number, from 1 to 10,000, are picked, moved and removed together (`REQ-WRK-48`). `"locked": true` keeps the Layout editor from moving, sizing or removing a piece, and `"hidden": true` keeps it from being shown (`REQ-WRK-49`). An entry that cannot be used is reported as `layout_floating_invalid`, is not shown, and stays in the file. A filled space hides the pieces until the others come back.

**Making room.** The arrows button in a panel's corner, or the command `layout.fill`, lets that panel's space fill the window. The same button, now "Show all spaces", or the command again brings the others back. So do changing the layout, opening the Layout editor, and showing a panel in another space (`REQ-WRK-28`). A dock's own button for folding and opening it has a place of its own, a thin row under a side dock and a narrow column at the end of a top or bottom one, so it covers nothing. On a device that can hover, a panel's corner shows only the grip for dragging it until the pointer is on the grip or the keyboard focus is inside; the other buttons show then, and while a space fills the window.

The line button beside it, or the command `layout.fold`, folds a space. In a row it becomes an upright strip 36 pixels wide, and in a column a strip as high as its names. Choosing a name on the strip opens the space at the share it had. The last open space of a row or column does not fold, and a note in the status bar says so. A dock folds as a whole. Which spaces are folded is kept in this device's `folded_spaces`, by layout and space ID, and is dropped when the Layout editor redraws the layout.

When a narrower window would leave the middle under 360 pixels, or under 230 pixels for each space side by side, the right dock folds to its strip, then the left one if that is not enough. Spaces side by side are counted from the layout file. A space that keeps a width counts as that width instead of 230, and one that holds only lines, ornaments or buttons, and keeps none, counts as nothing. A row adds up what its children hold, and a column takes the most any one of them holds. They open again when the window is wide enough. Opening one by hand keeps it open until then. Only a change of the window's width or of the layout folds a dock: dragging a dock wide does not. A dock you folded yourself stays folded.

## Layout editor

The Layout editor changes the window where it stands (`REQ-WRK-26`). It opens from "Layout editor" in [Settings](#settings) or in a status bar that lists it, or the command `layout.arrange`. The spaces stand a little apart, each showing a still picture of what it shows in the window, until "Done".

It starts with little: the bar at the bottom has "Add", "Looks", "Draw", undo, "Put it back" and "Done", and one line over it says what to do next. Clicking a space or piece shows the few things to do with it. The rest is behind "More", as rows that open one at a time.

| Do this | And this happens |
| --- | --- |
| Click a space | It is picked, with "Move", "Swap", "Look", "Remove" and "More" beside it, and a button at its side and its foot that adds a space there |
| Drag a space | It lifts, and the window shows how it would be. Near a side of the window it goes along that whole side, near a side of another space it goes beside that one, and on the middle of one the two swap. Escape puts it back |
| Press "Move" | Left, right, top or bottom of the window, without dragging |
| Press "Swap", then click another space | The two swap |
| Press "Motion" on words, a picture, a line or a shape | A few ways for it to appear, and under "Adjust" what the chosen one does ([Motion](#motion)) |
| Press "Look" | The Layout editor closes and the space's look opens beside it (`REQ-WRK-31`). The built-in layout gets its file first |
| Press "Add" and click a piece | It fills an empty space if there is one. Words and drawings lie over the window, and anything else gets a space on the right (`REQ-WRK-69`) |
| Drag a piece from "Add" | It goes where it is dropped: at a side, in an empty space, over the window, or as a tab of what is there |
| Click an empty space | The pieces to fill it with |
| Press "Looks" | Other ways the window could look, and the layouts of the folder (`REQ-WRK-70`) |
| Press "Draw" and draw a line across a space | It divides there. A line that runs through several spaces divides each one it covers by at least 60% |
| With "Draw", draw a box, or a corner that ends at a wall | It becomes a space of that size, or a piece over the window ([Drawing](#drawing)) |
| With "Draw", scribble over a line | The line goes, and what was on both sides shares one space as tabs |
| Drag a line | Only the spaces that touch it change size. Pushed all the way over, it removes a space |
| Click a line | Even out both sides, set its thickness, style and color, or rub it out |
| Press "Put it back" | The layout is as it was when the Layout editor opened. Undo takes that back. A layout made by the first change to the built-in one is deleted, and "Bring it back" keeps it |

Behind "More" on a space:

| Row | What it holds |
| --- | --- |
| Each piece in it | What the piece can show, its tab's name and whether it follows the open note. Two or more pieces are tabs |
| A button, or an entry of a menu (`REQ-WRK-32`) | One row for each, with its icon and name. It opens to choose what it does, its name and its icon. The handle drags it to another place, and so does `Alt` with an arrow key |
| "Menu on the folder's name", "Menu over the note" | What that menu holds |
| A small page, in a note's space | Where the note's properties go (`REQ-WRK-41`) |
| "Add a piece here" | The pieces, to add one as a tab |
| "Float over the window" | What the space holds lies over the window where the space was, and a neighbor takes the room (`REQ-WRK-43`) |
| "Size and split" | Keep this width or height when the window changes, or divide into 2, 3 or 4, or into a grid |
| "CSS names" | Names for your own CSS (`REQ-WRK-64`) |

A piece over the window:

| Do this | And this happens |
| --- | --- |
| Drag it, or pull one of its sides or corners | It moves or changes size. It is measured from the corner of the window nearest to it |
| Click it | "Look", "To front", "Duplicate", "Remove" and "More", which also puts it into the space under it, takes its place and size as numbers and takes off its frame |
| Shift-click or `Mod`-click others, or `Mod+A` | Several are picked |
| Click a piece of a group | The whole group is picked and moves as one. `Alt`-click picks that piece alone |
| Line up | The picked pieces share a side or a middle. One alone is lined up with the window |
| Space out, with three or more | Equal gaps between them, across or down |
| `Mod+G`, `Mod+Shift+G` | Group, ungroup. A group holds no other group |
| `]`, `[`, and with `Mod` | To the front, to the back, one step forward or back |
| `Mod+D`, `Mod+C`, `Mod+X`, `Mod+V` | Duplicate, copy, cut and paste. A copy has the same look and lies a little aside |
| `Mod+Shift+L`, or the lock | The picked pieces stay where they are until unlocked, and their groups with them (`REQ-WRK-49`) |
| `Mod+Shift+H`, or the eye | The picked pieces are not shown, and stay in the file |
| "List of pieces" in the bar | Every piece over the window from the top one down, hidden ones too, each with its eye and its lock |

Nothing snaps. While Shift is held, a line goes to halves, thirds, quarters and other lines within 16 pixels. A space is at least 40 pixels each way. One under 100 pixels keeps that size when the window changes, because a space that stretches gets no less than 100.

With the keyboard, Tab reaches every space, piece and line in the order they are read. Enter opens what a click opens. Arrow keys move a line or a floating piece by 1 pixel, or 20 with Shift, and size a piece with Alt. Delete removes a space or a piece, or rubs out a line. Escape closes what is open.

**Motion.** Spaces glide to their new place, a lifted one tilts, and trays, panels and rows open, all within `--motion-slow`. Nothing waits for them, and with reduced motion they do not move.

**Saving.** Each change is one `arrange` edit that names every part of the new tree by where it is in the file now. The core moves those parts whole, so panel IDs, unknown members and key order stay. It refuses an edit that uses a part twice or names one that is not there. If the file changed since it was read, the Layout editor reads it again, says so, and writes nothing. Undo puts back the exact earlier text. The steps to undo and redo are kept for each layout of each folder until the app closes. They come back when the Layout editor is opened again only if the file is still as they left it, and are dropped otherwise and when the layout is deleted. A layout that was emptied is no longer the one in use, so the Layout editor opens on it again rather than on the fallback.

**Sizes.** The Layout editor starts from the sizes on screen. A change writes all of them to the file, and this device's own sizes for that layout are dropped.

**Docks.** A dock shows as a space at its edge and stays a dock while that space is whole. Moved to another side of the window it is the dock of that side, with its look and names, unless the file has one there. Once divided or moved inside it is an ordinary space. A hidden dock is not shown and not changed.

**Layouts.** "More looks" lists the folder's layouts. "New layout" makes one that is a single empty space. Under them the one in use can be renamed, duplicated, emptied, opened as JSON, deleted, or given a theme with "Edit theme" (`REQ-WRK-55`). A new or emptied layout is used once it holds a panel, and an empty space is left out of the workbench. The first change made on the built-in layout creates a layout file.

### Drawing

"Draw" stays on until it is pressed again or Escape is pressed, so several lines can follow each other (`REQ-WRK-74`). While the hand is down, the window shows the lines or the box the stroke would make, with their sizes. Where it would make nothing, the ink turns gray and dotted, and says "Too small here" beside it. Escape leaves everything as it was.

- **A box.** One under 360 by 220 pixels is for a piece over the window. A larger one becomes a space, unless there is no room for one. "What goes here?" then offers the six pieces closest to it in shape, and the one chosen takes the box's place and size. "In the window" and "Over the window" change which of the two it is.
- **A line.** "Halves", "Thirds", "Quarters" and "Grid" stand beside it until the next press. Each starts again from the space as it was before the line. A line through several spaces divides them all and offers none of these.
- **Guides.** Within 6 pixels of a half, a third or a quarter, a faint line names it. A piece that is dragged shows when it is close to lining up with another piece or the middle of the window, or to having equal gaps on both sides. Nothing snaps unless Shift is held.

Without drawing: "Add" and then "Place and size" behind "More" lay a piece anywhere, "Size and split" divides into parts or a grid, and the tools behind "More" line pieces up and space them out.

### Pieces

Each piece has one name, one word as component libraries write it, with a small drawing of it over the name (`REQ-WRK-69`). "Add" shows six of them, and "More pieces" shows all, in groups, with a search that also finds a piece by its group and by the word on its tab. A file keeps the `kind` it always had, and a [`form`](#small-pieces) where one kind has several names. "Shown as", behind "More", turns a piece into another of its kind.

| Group | Name | `kind` |
| --- | --- | --- |
| Typography | Heading, Text, Label | `heading`, `text`, `label` |
| Buttons | ButtonGroup, Button, ToggleButton | `buttons`, with `filled` and `toggle` |
| Fields | SearchField, TextField, NumberField, DateField, Select, Checkbox, Switch, PropertyForm | `search` with `field`, `property` with each of its forms, `buttons` with `switch`, `record` |
| Navigation | FileTree, OutlineTree, Breadcrumbs, Link, SearchList | `file_tree`, `outline`, `path`, `buttons` with `link`, `search` |
| Collections | TagGroup, LinkList, RelationList, ProblemList, TrashList | `tags`, `links`, `relations`, `diagnostics`, `trash` |
| Data display | NoteEditor, Badge | `editor`, `label` with `badge` |
| Layout | Surface, Toolbar, Separator | `surface`, `buttons` with `bar`, `line` |
| Media | Image, Shape | `picture`, `ornament` |
| Your views | Each saved view, by its own name | `list`, `table`, `board`, `tree`, `canvas` |

### Looks

"Looks" offers the window as it could be, each drawn small (`REQ-WRK-70`): the other way round, only the spaces that hold a note, and with an outline on the right. Each is made from the layout as it is when the tray opens, and one that would change nothing is left out. Choosing one shows it on the window. Choosing another, or "Yours now", first takes back the one before. "Dark", or "Light", is the same switch as `toggle-theme`.

### Motion

Words, labels, pictures, lines and ornaments can move (`REQ-WRK-71`). A panel says how in `motion`:

```json
{ "kind": "heading", "text": "Alpha", "motion": {
  "parts": "letters",
  "steps": [{ "on": "show", "change": { "down": 60, "opacity": 0 }, "time": 0.5, "gap": 0.03 }]
} }
```

`parts` is what moves one after another: `whole` (the usual), `lines` as they are written, `words` or `letters`. Scripts whose letters join, such as Arabic, move by the word.

Each step has a reason, `on`, and a `change`: what is then different from rest. Steps add up, so a shape can turn all the time and lean toward the pointer too. There are at most 12.

| `on` | When the change shows |
| --- | --- |
| `show` | At the start, and then it comes to rest. Once, when the piece is first on screen |
| `hover` | While the pointer is over the piece |
| `near` | On each part, the more the closer the pointer is to it. `reach` is how far away it is felt, 120 pixels if not said |
| `pointer` | The more, the further the pointer is from the middle of the window. Sideways and upright each go the pointer's way |
| `scroll` | The more, the further the note is scrolled |
| `always` | Over and over. `play` is `back` (the usual: there and back), `loop` (from the start again) or `wander` (around its place, never the same way) |

| In `change` | What it is |
| --- | --- |
| `x`, `y` | Pixels to the right, and down |
| `across`, `down` | The same as a percentage of the part's own width and height |
| `along` | Percent of the path, for a piece on one |
| `turn`, `turn_x`, `turn_y` | Degrees: like a wheel, like a page that tips, like a door |
| `slant` | Degrees that it leans |
| `size`, `opacity` | Times its size, and how much shows from 0 to 1 |
| `blur` | Pixels |
| `weight`, `color` | The weight of its letters, and a color such as `#336699`. A font without that weight shows its nearest |
| `mark` | How much of the mark is drawn, from 0 to 1 |
| `scramble` | How many of the letters are other letters, from 0 to 1 |
| `count` | What a number in the text counts from |

A step may also have `time` (seconds that one part takes, 0.5 if not said), `wait` (before the first), `gap` (from one part to the next), `order` (`first`, `last`, `center` or `random` starts) and `ease` (`out`, `in`, `in_out`, `linear` or `spring`).

| Member of `motion` | What it does |
| --- | --- |
| `cut: true` | Each part shows only inside its own place, as if it came out of a slot |
| `caret: true` | A blinking bar after the last part that shows |
| `mark` | A line `under` the words or a color `behind` them, by `place`, with a `color`. With `hidden: true` it is not drawn at rest, so that a step can draw it |
| `swap` | `words` that take the place of these, each for `every` seconds, or only while the pointer is over the piece if `every` is left out. They come as the `show` steps say, and leave to the other side |
| `path` | The parts stand on a path as large as the piece (`REQ-WRK-72`). Its `shape` is `row`, `column`, `circle`, `arch`, `wave` or `box`, `copies` is how many times the piece is there (up to 60), `gap` is the room between parts in pixels, and with `upright: true` they do not turn with the path. What goes past the end comes back at the start |

In the Layout editor, "Motion" beside a picked piece offers a few to start from: Rise, Fade, Blur, Type and Underline for words, and Rise, Fade, Blur, Grow and Turn for the rest. "Adjust" says the chosen one as a sentence, such as "When it appears, its letters move up and fade in, quickly". Each part of the sentence can be pressed and changed, "+" changes something else too, and "Add another motion" adds a step. "More" has the rest: a path, and for words the cut, the bar, the mark and other words to swap in.

While the system asks for less motion, every piece shows at rest (`REQ-WRK-37`). A screen reader is given the text whole, and words that are swapped in are not read out. A motion that cannot be used is reported as `layout_motion_invalid`, and the piece shows without it. The app's own layout uses none.

## Status bar

A layout may carry `status` (`REQ-WRK-45`):

```json
"status": { "place": "top", "items": ["notes", { "command": "new-note", "label": "Add" }, "layout"] }
```

`place` is `bottom` (the usual), `top` or `hidden`. `items` names what shows, in order: `notes`, `layout`, `arrange`, `position`, and buttons written as in a `buttons` panel. Without `items` the note count and line and column show; the layout list and the Layout editor are in [Settings](#settings). A value that cannot be used is reported as `layout_status_invalid`.

Right-click the bar to hide or show an item, move the one under the pointer, move the bar, hide it, or reset it. The command "Status bar…" opens the same menu, and keys can name the `status.*` commands, which the palette does not list. Errors, problem counts, unsaved notes and other warnings are not items: they always show, and a hidden bar returns while there is one.

The first change made on the built-in layout saves it as a layout file and switches to it. A read-only folder writes nothing.

## The built-in layout

The app opens with the layout in `app/src/features/workspace/defaultLayout.json`. It is an ordinary layout file that ships with the app: the Layout editor shows every part of it and can make or change each one, and nothing in it is drawn by code of its own (`REQ-WRK-68`). Each command has a place in it, or in what its panels show by themselves:

| Place | Holds | Why there |
| --- | --- | --- |
| The menu on the folder's name | Open, create, import, export, back up, migrate, what extensions add, Settings | What is done to the whole folder is on the folder |
| The bar over a note | Back, forward, properties, style | What is used all the time stays in sight |
| The last button of that bar | The rest of what is done to one note | A second level, one step from the note |
| A strip of icons beside the note | Go to a note, the command palette, saved views, encyclopedias, Problems, the trash, and the Layout menu | Ways to other parts of the app, in one fixed column |
| The Layout menu | The layouts, the Layout editor, "Edit theme", the sides, zoom | What changes the window itself |
| The corner of a space and a row's own menu | Fill, fold, style; rename, move, trash | Commands beside what they act on |
| Settings | What is set once, and relations | One window for choices that last |

The commands that only move the keyboard's focus have no button, because a click does the same.

## Settings

The gear at the end of the status bar, `Cmd`/`Ctrl`+`,` or the command `settings.open` opens one window with five tabs (`REQ-WRK-67`):

| Tab | Holds |
| --- | --- |
| Layout | The layout list, the Layout editor, "Edit as JSON", and "Open this folder in this layout" |
| Appearance | Theme, "Edit theme", "Use this theme for this folder", light or dark, compact, icon names, the live background, free-form CSS and its two guards |
| Status bar | The place, which items show, and reset |
| Relations | [The Relations panel](ontology-and-relations.md#the-relations-panel), and "RDF coverage" |
| Schemas | [The Schemas section](properties-and-schemas.md#the-schemas-section) |

It keeps no setting of its own: each control does what its command does, and writes where that command writes. A hidden status bar has no gear, so the folder's menu, the key and the command remain.

## A layout as a whole design

A layout says where things are. It may also say what they look like and how much of the frame shows, so that two layouts can be two unrelated designs. The layout list in [Settings](#settings) goes between them.

Copying a layout in the Layout editor copies the theme it names, with its stylesheet, and the space looks it uses, under new names, so that changing the copy leaves the first as it was (`REQ-WRK-46`). Choosing a theme while the layout names one changes the layout's theme (`REQ-WRK-52`).

```json
{ "format": 2, "id": "quiet", "theme": "quiet", "note_bar": "hidden", "status": { "place": "hidden" },
  "root": { "tabs": [{ "kind": "editor" }] } }
```

`theme` is the ID of a file in `.notes-app/themes/` (`REQ-WRK-46`). While the layout is in use it stands ahead of this device's choice and `bindings.json`, for the theme's values and for its own stylesheet alike. A value that is not an ID is reported as `layout_theme_invalid` and ignored.

`note_bar` is `shown` (the usual) or `hidden` (`REQ-WRK-47`). The command `layout.note_bar` changes it. A hidden bar returns while the note cannot be saved, is in conflict, is read only, has stopped syncing or has a notice. Back and forward, and styling the note, keep their commands and keys. Another value is reported as `layout_note_bar_invalid`.

The status bar is set with `status`, and the arrangement with `root` and `docks`. How a folder names its opening layout is below.

### The layout a folder opens in

The app writes no theme and no layout on its own (`REQ-WRK-50`), so a new folder shows the built-in look and layout.

`layouts.json`, holding `{ "default": "<layout id>" }`, names the layout a folder opens in on a device that has not chosen one. "Open this folder in this layout" writes it (`REQ-WRK-58`). A name of a layout that is not there opens the built-in one, and a file that cannot be read is reported as `layout_default_invalid`.

## Note tabs

One note fills a note space, as before. Asking for a new tab keeps the note in front and opens the other beside it (`REQ-WRK-51`). The row of tabs sits above the bar over the note and shows from two tabs on. Opening a note that already has a tab goes to that tab. Trashing the note in front shows the tab beside it, as closing its tab does.

A name that cannot be taken, such as one already in use, is not lost: Enter in a tree row's rename field or in a note's title leaves what was typed there with the reason under it. Escape keeps the old name. Opening another note drops a title's reason. If the title was left by a click elsewhere, or is refused after another note opened, the status bar says so then.

| Do this | And this happens |
| --- | --- |
| Ctrl or Cmd and click a link or a file, click it with the middle button, or choose "Open in new tab" in a file's menu | The note opens in a new tab after the one in front. Ctrl or Cmd with Enter does the same in the file tree |
| Choose a tab, or `tab.next` and `tab.previous` (Ctrl with Page Down and Page Up; on a Mac, Cmd+Shift+] and Cmd+Shift+[) | That note comes forward |
| Choose a tab's cross, click it with the middle button, or `tab.close` (Ctrl or Cmd and W) | The tab closes and the one to its right comes forward, or else the one to its left |
| `tab.reopen` (Ctrl or Cmd, Shift and T) | The last closed note opens in a new tab |
| Drag a tab, or `tab.move_left` and `tab.move_right` (with Shift and Page Up or Down) | The tab moves |

On a focused tab, the arrow keys, Home and End choose another tab and Delete closes it. A right-click, Shift+F10 or the Menu key offers "Close tab" and "Close other tabs".

The tabs are kept in the app's storage on this device, by folder. With two or more, a folder opens on the note that was in front. The tab of a note that is gone is not shown. Closing the last tab leaves no note open. In a read-only folder the file menu offers nothing, so use Ctrl or Cmd.

## Pages in a note

A page is a named part of one note (`REQ-WRK-60`). In the file it starts with a line of its own:

```markdown
Text above the first page shows with every page.

<!-- page: Alpha -->

Alpha's text.

<!-- page: Beta -->

Beta's text.
```

The line is an HTML comment, so other Markdown tools show the note as one continuous text. A name is 1 to 100 characters, differs from the note's other page names in more than letter case, and cannot hold `-->`. A line like it inside a code block, a list, a quote, or a longer comment is ordinary text. A code fence that is left open takes in the lines after it, so later pages show as text until it is closed.

| Do this | And this happens |
| --- | --- |
| "Add a page to this note", or the + tab | A new page at the end of the note |
| "Start a new page here" | The text from the cursor's line on becomes a new page |
| Choose a tab | That page shows, with the text above the first page, and the cursor goes to it |
| Choose "Whole note" | Every page shows, each under a rule with its name |
| Double-click a tab, or F2 on it | Rename it |
| Drag a tab, or "Move left" and "Move right" in its menu | The page and its text move |
| "Remove page break, keep text" | Its text joins the page before it |
| "Delete page and its text" | Both go; Undo brings them back |
| Select all while a page shows | Selects the page, or the shared text if the cursor is there |

The tabs are in the row only when the note has a page. Copying a selection that runs from the shared text into the page also copies the hidden pages between them.

## A note in several folders

A note lives in one folder, where its file is. It can be listed in others (`REQ-WRK-61`): choose "Show in other folders" in its menu, tick the folders, and tick pages under a folder to open only those from there. No ticked page means the whole note.

A listed row has its own icon and comes after the folder's own files. Choosing it opens the note with that folder's pages and a "More pages" button that shows the rest. "Remove from this folder", Delete, or Ctrl or Cmd with Backspace takes only the listing away. Rename acts on the note itself. A listed row cannot be dragged.

The list is kept in the catalog as `note.folder` events, one record for each note and folder, the newest one winning, so it syncs like the rest of `.notes-app/`. Schema rules, queries, and other apps see the note only in the folder where its file is.

## Commands and keys

Every action is a command in one registry, run from the palette or a key. `keymap.json` lies over the built-in bindings (`REQ-WRK-10`). A `when` clause joins atoms with `&&`: `panel:<kind>`, `selection`, `dirty`, `clean`, `schema:<id>`, each negatable with `!` (`REQ-WRK-11`). Schema matching order picks values, not `when` atoms, so a note that matches two schemas satisfies both. In a field, or in a note's text being typed, a plain key with no `when` types and runs nothing; in a note's text, Alt chords and keys that type or edit nothing (function keys, Escape, the page, Home, End and arrow keys) still run theirs. A key pressed while an input method is composing, such as the Enter that accepts a candidate, belongs to the input method: it runs no command and confirms no field.

While a modal dialog is open, a key runs no command behind it. Zoom still works, and in the open palette `Mod+P` and `Mod+K` switch between commands and notes.

"Go to note" (`note.open`, `Mod+K`) opens the same palette on the folder's notes, matched by name or alias. Declared concepts are left out (`REQ-WRK-01`).

**Back and forward.** `note.back` and `note.forward` (Ctrl or Cmd, Alt and the left or right arrow) go through the notes you have been on (`REQ-WRK-42`), as do two arrows at the start of the bar over the note and, where the system passes them to the app, the mouse's side buttons (the Linux web view does not). An arrow is off when there is nowhere to go that way. Going back and then opening another note drops the way forward. The last 100 notes are kept in memory, so the history starts empty with the app and with each folder. A note renamed or moved, alone or with its folder, keeps its place. One that is gone is passed over, unless it holds unsaved text.

"Show tags" and "Show outline" open the sidebar if it is hidden or its dock is folded, and move focus to the chosen tab.

### Names for picture buttons

Rule: REQ-WRK-34.

- **One tooltip.** The app draws one tooltip for everything (`features/icons/tooltip.ts`). An element asks for it with `data-tip="…"`, and `data-command="id"` adds that command's key. A button, summary, tab, or `role="button"` element that holds a picture and no words gets it from its `title`, or else its `aria-label`, without asking. While the tooltip is open the `title` is set aside, so the system's own tooltip does not cover it.
- **When.** On hover after half a second, at once on a neighbor, and at once on keyboard focus. Not on touch, and not on the focus a click gives.
- **Names shown.** The command "Show icon names: on or off" writes each name beside its picture, on this device (`REQ-WRK-40`). A button is then as wide as its name, a row of them wraps, and the folder's name has a row of its own.
- **Leaving.** Escape closes the tooltip and nothing behind it. A press, a scroll of the control, or losing the window closes it too.
- **The button.** `IconButton` (`features/icons/IconButton.tsx`) is the component for a new picture button. One that cannot be used takes `aria-disabled`, so it can still be reached and its name read.

### Moving and menus by keyboard

Rule: REQ-WRK-36.

- **Parts.** `F6` goes to the next space, dock, or the status bar, and `Shift+F6` to the one before (`features/commands/regions.ts`). They are found by `data-part`. A part with nothing that takes focus is passed over.
- **Menus.** `attachContextMenu(element, items)` gives any element one menu for right click, `Shift+F10`, and the Menu key. An item may be checked, unusable, or start a new group. There are no submenus.

### Finding a command

Rule: REQ-WRK-38.

- **Matching.** In order: the title starts with the text; each typed word starts a word of the title ("sho pro"); the first letters ("sp"); the text is anywhere in the title or id.
- **Used last.** The last eight commands run from the palette are kept on this device and come first among equals.
- **Icons.** `features/commands/commandIcons.ts` holds the icon of each command that has one. A menu or button for the same action uses the same icon.
- **Views and layouts.** "Open view: <name>" (`view.open.<id>`) shows a saved view over the window, for the open note, and choosing an entry opens it and closes the view. "Use layout: <name>" (`layout.use.<id>`) goes to a layout, and "Use the built-in layout" (`layout.use_builtin`) goes back. The layout commands are left out while the Layout editor is open, which has its own list. Keys may name them all.

### Where to start

Rule: REQ-WRK-39.

- **No folder open.** The "Open folder" and "Create folder" buttons, and under them "Import a vault into a new folder" and the command palette with its key. "Create folder" asks for a name and place, then makes the folder and opens it. A name that is taken is refused. The same action is the command `create-folder`, so a layout can put it on a button.
- **No note open.** "New note", "Go to note", and the command palette, each with its key.

## Constructors

A schema can declare how to make a new note of its kind. The picker offers those recipes, with range schemas preselected for an unresolved typed link (`REQ-WRK-12`).

## Look

**Shared values.** `app/src/styles/tokens.css` and `tokens-dark.css` hold the values every part is drawn from: colors, spacing (multiples of `--space`), type sizes, radius and border, icon size and stroke, the side of an icon button (`--control-size`, 44 px for a coarse pointer), hover and pressed surfaces, motion times (zero under reduced motion), and layers. Component styles use these and hold no colors of their own; the color picker is the exception.

Three things change how the app looks, from broad to narrow:

1. **Theme tokens.** `themes/bindings.json` picks a `.tokens.json` file. A theme applies whole or not at all, and contrast and line height are checked (`REQ-WRK-13`, `REQ-WRK-14`). `--window-material` is `none`, `auto`, `vibrancy`, `mica`, or `acrylic`; reduced transparency means `none` (`REQ-WRK-18`).

   A theme file has `id`, `name`, `tokens`, and optionally `dark`:

   ```json
   { "id": "alpha", "name": "Alpha",
     "tokens": { "--surface-canvas": "#ffffff", "--radius": "8px" },
     "dark": { "--surface-canvas": "#101418" } }
   ```

   Without `dark`, `tokens` apply in light and dark, and their colors must be readable in both. With `dark`, the colors in `tokens` apply in light only and those in `dark` in dark only; `dark` holds colors and nothing else, and `{}` leaves dark as the app draws it. Colors are six-digit hex:

   | Name | Colors |
   | --- | --- |
   | `--surface-canvas` | The paper; also menus and code unless named below |
   | `--surface-sidebar`, `--surface-menu`, `--surface-code` | Sidebars; menus and popovers; code |
   | `--surface-backdrop` | Behind the frame and between spaces |
   | `--ink-primary`, `--ink-muted` | Text and quieter text |
   | `--border-subtle`, `--border-control` | Lines; edges of fields |
   | `--color-accent` | Links and marks. The selection tint, the color of text selected in a note and the link hover color follow it |
   | `--color-ornament`, `--color-highlight` | Small marks; `==highlight==`. A highlight may be see-through hex, used as written |
   | `--color-selection`, `--color-link-hover`, `--color-on-accent` | Optional. The selection tint, a link under the pointer and text on the accent. Each is made from the accent when left out, and a named one that carries text is checked for contrast |

   The rest apply in light and dark:

   | Name | Value |
   | --- | --- |
   | `--font-text`, `--font-ui`, `--font-heading`, `--font-code` | A CSS family list of names and closed strings, without `var()` or a word such as `inherit` |
   | `--text-size` | Up to 14 px |
   | `--radius`, `--border-width` | 0 to 48 px; 0 to 8 px |
   | `--radius-small` | 0 to 48 px, for rows, tabs and fields. Half of `--radius` when left out |
   | `--row-height`, `--bar-height` | 22 to 44 px, a row in a list; 40 to 72 px, the bars at the top. Compact density makes both smaller |
   | `--lines` | `ruled` for lines around the window, under the top bars, and in tables and boards; or `none` |
   | `--chosen-mark` | `fill`, or `underline` for a line under the chosen tab, side view and note |
   | `--link-style` | `accent`, or `text` for links in the text's color with a thick line under them |
   | `--space-unit` | 3 to 6 px, the step every gap is a multiple of |
   | `--frame-gap`, `--pane-gap` | 0 to 48 px around the window; 0 to 32 px between spaces |
   | `--shadow-size`, `--shadow-style` | 0 to 32 px; `soft` or `hard` (a solid offset) |
   | `--pane-style` | `flat`, or `raised` for the shadow under each space |
   | `--heading-weight`, `--heading-case` | `400` to `700`; `none` or `uppercase` |
   | `--label-case`, `--label-tracking` | Status bar and tabs: `none` or `uppercase`; 0 to 0.2 em |
   | `--display-size` | 1 to 4 em, for a layout's heading |
   | `--ornament-shape` | `burst`, `circle`, `square` or `none` |
   | `--note-glow` | `soft` or `none`, the shade at the top of a note |
   | `--window-material` | See above |
   | `--control-radius` | 0 to 999 px, for buttons and fields; a large value makes pills |
   | `--blur` | 0 to 40 px behind see-through spaces and menus |
   | `--press-offset` | 0 to 4 px a button moves while held |

   **Painted parts.** In `tokens` or `dark`: `--paint-window`, `--paint-space`, `--paint-sidebar`, `--paint-bar`, `--paint-menu` and `--paint-control` take colors and gradients; `--shadow-space`, `--shadow-menu`, `--shadow-control`, `--shadow-pressed` and `--heading-glow` take shadow lists. They may hold `linear-`, `radial-` and `conic-gradient` (also repeating), `rgb()`, hex colors with or without alpha, lengths, and the words those need. Anything else, such as `url()` or `var()`, rejects the theme. `--border-subtle` and `--border-control` may be see-through hex. A see-through space shows the window's paint behind it. Text over a paint is checked against each of its colors, and a result under 4.5:1 is listed with the theme warnings while the theme still applies.

   **Choosing one.** The palette lists "Use theme: <name>" for every theme file that loads, and "Use the vault's own theme" once this device has chosen (`REQ-WRK-52`). The choice is kept outside the vault and comes before `bindings.json`; a layout that names a theme comes before both.
2. **Visual rules.** `[[style]]` entries in `rules/*.toml` choose which items look different by setting `--rule-*` tokens and a `style_tag` (`REQ-WRK-15`, `REQ-WRK-16`).
   "Use this theme for this folder" writes `themes/bindings.json`, for devices that have not chosen a theme. Both commands keep what else the file holds, leave a file that cannot be read as it is, and are not offered in a read-only folder (`REQ-WRK-58`).

   **Light or dark, and density.** "Switch light and dark" and "Toggle compact density" are kept on this device for the next start. Switching back to what the system shows follows the system again (`REQ-WRK-57`).
3. **CSS.** `themes/free-form.css` decides how things are drawn, over the chosen theme's own `themes/<id>.css` when it has one. Neither decides which notes a rule matches.

The full contract for CSS, its makers, limits, diagnostics, and tests is [free-form-css.md](../free-form-css.md). In short:

- A theme file's color names, such as `--color-accent`, work in both stylesheets (`REQ-WRK-56`).
- "Free-form CSS: on or off" in the palette switches it for this device only (`REQ-WRK-20`). Saving the file shows the change at once.
- The core filters each file. The page puts a theme's stylesheet in the `theme-css` layer and the vault's own in `user-override` above it (`REQ-WRK-19`). [Looks](#where-looks-are-kept) are in the last layer, `looks`.
- The window, the workbench, the open palette and the height of a note's lines are protected. A version that still makes a line change height with the cursor is not applied, and the diagnostics panel says so (`REQ-WRK-21`).
- `notes-app --safe`, `notes css disable`, and a guard that notices a start which never finished each lead back to a usable app (`REQ-WRK-21`).
- Parts carry `data-part` and panels `data-panel-kind`, so a rule can name them (`REQ-WRK-22`).

The app never writes in that file, except to move [look blocks](#where-looks-are-kept) out of it once (`REQ-WRK-23`).

Styles for view blocks and canvas cards are scoped by `data-scope-id`, with `@scope` where the webview has it (`REQ-WRK-17`).

The chosen sidebar tab is filled and bold, so color is not its only mark, and the tabs control one tab panel named by it.

### Editing a theme

"Edit theme" in the palette opens a panel beside the workspace for the theme drawn now (`REQ-WRK-55`). It takes the style panel's place, and the style panel takes it back while open.

- **What it changes.** Colors, through the app's own color picker, with an opacity for lines, the selection and the highlight. Shapes and spacing. The four typefaces. Gradients and shadow lists, typed as text. [The parts of the window](#the-parts-of-the-window).
- **Saving.** Each change is one save. The core checks the whole result with the reader that loads themes, and refuses a value it would not load, with its reason. A file that changed since the editor read it is left as it is, and the panel reads it again.
- **The file.** Only what changed is rewritten. Members keep their order, and a byte order mark and CRLF line endings are kept. The file is written as indented JSON.
- **Light and dark.** A theme has one set of colors for both, or its own set for dark. The moon button gives dark its own, starting from the shared ones, or takes it away. With its own, a color goes to whichever appearance is shown and only has to be readable there. With one set, it has to be readable in both.
- **A new theme** is empty, looks plain and has its own dark colors. A copy takes the theme's stylesheet with it. Neither replaces a file. The new one is chosen as any theme is (`REQ-WRK-52`). With no theme drawn, the panel offers to make one.
- **Undo and redo** last while the panel is open on the same theme.

A theme is deleted by deleting its file.

### Live background

A theme may put a picture or a video behind the window (`REQ-WRK-66`). Two tokens in its `tokens` part say so, the same in light and dark:

```json
"--backdrop-media": "alpha.mp4",
"--backdrop-show": "30%"
```

`--backdrop-media` is the name of a file in `.notes-app/backgrounds/`, ending in `mp4`, `webm`, `gif`, `webp`, `png`, `jpg` or `jpeg`. A name with a folder in it, or one that starts with a dot, makes the theme invalid. `--backdrop-show` is how see-through the spaces are, from `0%` to `70%`, and `20%` when left out. The more shows through, the harder text may be to read over a busy picture; the app does not check that.

In **Edit theme**, "Live background" chooses a file, removes it and sets the see-through amount. Choosing copies the file into the folder. The same file chosen again is used again, and a different file of the same name gets a number. Removing it leaves the file in the folder. A file over 100 MiB, a link, or a file a cloud provider has not downloaded is refused.

The picture or video fills the window and is cropped to fit. A video plays muted and repeats. The command "Pause or play the live background" holds it still on this device. It also holds still while the system asks for reduced motion and the motion guard is on; a GIF or moving WebP then shows its first frame. A video stops while the window is hidden. Whether a video plays depends on the formats the system's web view can decode.

A space the theme paints with its own gradient keeps that paint. A page from the web is not a background: nothing in a background runs.

### The built-in look

The look built into the app is plain (`REQ-WRK-33`): neutral surfaces, an indigo accent, the device's own typefaces, rounded corners, no mark and no glow. It is what shows where a theme sets nothing.

- **Lines.** No margin (`--frame-gap`) or line goes around the window or under the top bars, and a faint line (`--border-subtle`) sets the side columns and the status bar apart. Cards and popups have round corners (`--radius`), rows, tabs and fields smaller ones (`--radius-small`), and only what floats has a shadow (`--shadow`). The side columns are on `--surface-elevated` and popups on `--surface-overlay`. The folder's name, the note's path, and the head of a properties panel share one height, `--bar-height`. The open note, the chosen side view and the open tab sit on a filled pill and are bold. A button, field, list or tick box that nothing else styles takes the theme's line, corners, colors and accent, so the system does not draw its own.
- **Typefaces.** IBM Plex Mono and Poppins ship with the app under the SIL Open Font License 1.1, for a theme or a look to name; the license texts are in `font-licenses.txt` beside the app's page. The built-in look uses the device's own typefaces.
- **The mark.** A theme draws one with `--ornament-shape`. `--ornament` is for shapes and lines and never for text, since it need not reach 4.5:1. The open note is bold, with the mark, where there is one, in place of its icon. A link in a note is in the accent with a faint line under it, and one that names no file has a dashed line (except in a table cell). Tables have rules between rows only.
- **Changing it.** A theme can put back the lines (`--lines`), mark what is chosen with a line in place of the pill (`--chosen-mark`), draw links in the text's color (`--link-style`), and set the heights and small corners, in its file or in "Edit theme". A theme that sets `--color-accent` moves the mark along with it, and one that sets `--font-text` moves the headings along with the text, as does a look with its own typeface. A look with its own colors draws the mark in a color near its own text.

### A look for one note

Rule: REQ-WRK-30.

"Style this note" is in the palette, in the note's menu in the file tree, and beside the note's path. It opens a panel with its own place in the window's frame, so every change is seen on the note itself. On a narrow window the panel is a sheet at the bottom. A value is drawn while it is dragged, and written when it is let go. Undo and Redo go through up to 50 changes, until the app closes.

- **Icons.** The panel is made of icon buttons (`REQ-WRK-35`): what is styled, then the controls, then what can be done with the look. One control is open at a time. A button's name shows when the pointer rests on it or it has the focus, a dot marks a control the look sets, and the two color buttons show their color. The panel takes its colors and corners from the theme, like a dock, so it is light in a light window and dark in a dark one.
- **What a look is.** A named set of values in [the looks file](#where-looks-are-kept). The first change to a note without a look makes one named after the note. Its name is a style tag, so it has at most 32 lowercase letters, digits, and hyphens.
- **A theme of its own.** "Theme" gives the note one of the folder's themes, or "Same as the window". The theme changes that note and the bar over it: its paper, colors, typefaces, text size, corners, lines, link style, heading glow and buttons, with the theme's light or dark as the window shows. Where the theme paints the spaces, the note's paper has that paint. Nothing of the window's theme stays in the note. What belongs to the window stays the window's: panels, tabs, menus, what the theme says about [the parts of the window](#the-parts-of-the-window), the height of bars and rows, a live background, and the theme's [own stylesheet](../free-form-css.md#10-the-file), which applies only while the theme is the window's. The look's other values lie over its theme. The look holds the theme's file name, so notes that share the look share the theme. While that theme is missing or does not load, the note looks like the window, the panel and the Problems list say so, and the choice stays.
- **Who has it.** The catalog event `note.look` holds the note's ID and the look's name, or no name when the look is taken away. The newest event of a note counts, and a checkpoint keeps only that one. A note with a look counts as one that holds something a person would miss, so moving it outside the app asks which note it is now.
- **Several notes.** Another note can be given the same look, and the panel says how many notes a change reaches. "Copy to a new look" makes one that only this note has. "Delete this look" takes it from every note and out of the file, and Undo brings it back.
- **Looks written by hand.** Any style tag `free-form.css` names can be given to a note. The panel cannot change such a look, says why, and offers to turn the file on if it is off.
- **Lines.** Text size and line spacing also write `--editor-line-height` and the six heading heights in `em`, so lines grow with the text and still keep one height wherever the cursor is. Text width writes `--measure`.
- **Colors.** The picker has a square for shade, a strip for hue, a field for the code, the colors already in use, and a way to pick from the screen where the system offers one. With a new background the text turns near black or near white, until its own color is chosen. A look that sets a color also moves the note's quieter text, lines, and links toward its text color.
- **Light and dark.** A color picked while the app shows dark goes to dark alone. "Back to theme" on a value takes it away, the dark one first.
- **Fonts.** The list holds the fonts on this device. The two the app ships come first. The look names one, so a device without it shows the app's own. Headings use it too, unless the look names one for them (`--font-heading`).
- **Graphics.** A note can have a burst at its top, a curl at its end, both, or none, in a color of their own. The look writes their sizes (`--graphic-burst`, `--graphic-curl`) and `--ornament`. They are drawn around the text and are not part of it.

### A look for spaces and lines

Rule: REQ-WRK-31.

"Style this space" (`layout.style`) and the button in a panel's corner open the same panel as for a note. Its first row switches between this note and this space. Pointing at a button there draws a line around what it styles. A space can be styled once the folder has a layout.

```json
{
  "type": "row",
  "children": [
    { "tabs": [{ "kind": "editor" }], "look": "quiet" },
    { "tabs": [{ "kind": "outline" }], "line": { "width": 3, "style": "dashed", "color": "#336699" } }
  ]
}
```

- **One space.** `look` on a tab group, a dock or a floating piece names a space look, drawn on `[data-part="space"][data-style~="<name>"]`. Several spaces can share one.
- **Every space.** The theme says how every space looks ([below](#the-parts-of-the-window)). A space's own look wins over it.
- **Size.** Text size writes `--text-size`, and the lists, labels, and notes in the space grow with it. Line spacing, text width, the heading typeface, and graphics belong to a note, so a space does not offer them.
- **Colors.** With a color of its own, a space also moves its quieter text, borders, and marks toward its text color.
- **Lines.** `line` on a part of a row or column is the line before it, and on a dock it is the line between the dock and the middle. `width` is 0 to 40 pixels, `style` is `solid`, `dashed`, `dotted`, or `double`, and `color` is a code like `#336699`. Each may be left out. The line before the first part is not drawn, nor is one beside an empty space. A line of no width can still be dragged.
- **Problems.** A line that cannot be used is reported as `layout_line_invalid`, and a look's name as `layout_look_invalid`.

### Where looks are kept

Rule: REQ-WRK-59.

Note and space looks are app data in `.notes-app/looks.json`. They apply whether or not custom CSS is on, so a folder shared with someone carries them.

```json
{
  "version": 1,
  "notes": { "alpha": { "values": { "theme": "paper", "color": "#102030" }, "dark": { "color": "#e0e0e0" } } },
  "spaces": { "quiet": { "values": { "--text-size": "17px" } } }
}
```

- **What a look may set.** For a note, `theme`, the name of a theme file without `.tokens.json`, in `values` only. Text color, background and border color, `--ornament`, `font-family`, `--font-heading`, weight and border style, and these lengths within bounds: text size (8 to 96 px), text width, line heights, space around, corners, border (up to 20 px) and graphics. Nothing that can hide a part or move it off the window, such as `display`, `opacity` or `margin`.
- **Problems.** A value that cannot be used is left out, listed with the other problems as `looks.invalid`, and kept in the file. A file that is not valid is not written over. A color that is hard to read is listed and still applies.
- **Older looks.** A look block the style maker wrote in `free-form.css` is read from there. The first change to any look copies the stylesheet to `themes/free-form.before-looks.css`, writes the looks into `looks.json` and takes their blocks out. A block changed by hand stays. Blocks for every space, the tabs, the status bar and menus stay as ordinary CSS, which applies while the file is on.
- **A dark appearance** uses `dark` over `values`.

### The parts of the window

Rule: REQ-WRK-35.

"Edit theme" has a section for every space, the tabs, the status bar and menus. A theme file holds them as tokens named `--<part>-<setting>`, where the part is `space`, `tab`, `bar` (the status bar) or `menu`. Colors may be given for dark.

| Setting | What it takes |
| --- | --- |
| `ink`, `border-color` | A color |
| `font` | A typeface list |
| `size` | 10 to 24 px; not for spaces, whose text follows `--text-size` |
| `weight` | `"100"` to `"900"` |
| `radius`, `pad`, `border` | Up to 48 px, 60 px and 8 px |
| `border-style` | `solid`, `dashed`, `dotted` or `double` |

`--paint-tab` paints tabs, as the other painted parts are painted. Text that is hard to read is listed with the theme warnings. A part the theme says nothing about looks as before.
