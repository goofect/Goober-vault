# Canvas and collaboration

How the `COL` rules of [the rulebook](../implementation-roadmap.md#col-canvas-and-collaboration) behave.

## The canvas

A canvas is a saved view with card positions. Cards are notes or blocks bound to their identity. It draws with Canvas2D and the DOM, and uses WebGPU for lines when a device is there (`REQ-COL-01`). A card mounts an editor only while focused (`REQ-COL-02`). Drawing a connection is a view write-back, so it follows the rules under Queries and views. Moves and JSON Canvas files are `REQ-COL-03` and `REQ-COL-04`. An imported canvas is shown over the window at once; keeping it on screen takes a canvas panel in a layout. An imported canvas gets its view ID from its name as a view saved from a block does: lower case, each run of other characters as one hyphen, numbered when taken. Opening a `.canvas` file in the folder asks before importing it.

Dragging the background scrolls the canvas (`REQ-COL-10`). A text card is edited by double-clicking it or with its pencil button: the text is saved when the box loses focus or on Cmd or Ctrl with Enter, Escape leaves it as it was, and an emptied box keeps the old text. The arrows a canvas file holds are drawn straight from border to border with their labels and arrowheads. The sides a file names for them are kept but not yet followed. The minimap takes at most a third of each side of the canvas. Below 384 by 247 pixels there is none. Several relations between one pair of cards lie on one line, which shows their names joined, such as "parent, related". The relation prompt says which card leads to which. A text card's title, and the name messages use for it, is its first line without the Markdown marks around it, cut after 60 characters; an empty one is "Text card".

## Collaboration

Co-editing uses Yrs logs. The synced `.notes-app/collab.json` names the shared folders or the whole vault (`REQ-COL-05`). One device holds a lease and writes the Markdown file (`REQ-COL-06`). Undo is scoped to the client (`REQ-COL-07`). When histories start from different text, the person decides (`REQ-COL-08`). Retries follow `REQ-COL-09`.
