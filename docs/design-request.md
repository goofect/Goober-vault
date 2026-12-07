# Request to Claude Design: right-click menus

The main window design ("Notes app — main window design") is being built. It does not
yet show right-click menus. Please design them in the same language: the same colours
for light and dark, Inter 14px with 1.6 line height, 6px radius, 28px rows, the
`raised` surface and the `line` border.

## Where menus open

1. **A note in the file tree:** New note, New folder, Rename, Move to trash.
2. **A folder in the file tree:** the same four; new items go inside the folder.
3. **Empty space in the file tree:** New note, New folder (at the vault's top level).
4. **In the note text (proposed):** Cut, Copy, Paste, plus *Open link* or *Open in new
   pane* over a link, and *Copy block link* over a paragraph.

The app's first version, built from the main window design, is in
`app/src/features/file-tree/ContextMenu.tsx` and `.context-menu` in
`app/src/styles/components.css`: raised surface, line border, 6px radius, shadow, 4px
inset, items 28px with the selection colour on hover and focus, shortcuts at the right
in the label size, and *Move to trash* in the danger colour after a separator.

## What to decide

- The surface: background, border, shadow or none, radius, padding, minimum width.
- An item at rest, hovered, and focused from the keyboard (menus open from the
  ContextMenu key and Shift+F10 as well as the mouse; arrow keys move, Enter runs,
  Escape closes).
- A destructive item (*Move to trash*): red, set apart by a separator, or neither.
- Whether keyboard shortcuts are shown at the right (F2, Mod+N, Mod+Backspace).
- Separators between groups, and whether a disabled item shows greyed with its reason.

## Constraints

- Menus are drawn in the page, not natively, so they follow the app's tokens.
- Every item has a 16px Lucide icon (stroke 1.75) before its words: file-plus,
  folder-plus, pencil, trash. Please design the icon's colour and spacing, and suggest
  icons for the note-text menu.
- A menu must stay inside the window: it flips up or left near an edge.
