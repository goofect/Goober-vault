# Canvas and collaboration

How the `COL` rules of [the rulebook](../implementation-roadmap.md#col-canvas-and-collaboration) behave.

## The canvas

A canvas is a saved view with card positions. Cards are notes or blocks bound to their identity. It draws with Canvas2D and the DOM, and uses WebGPU for lines when a device is there (`REQ-COL-01`). A card mounts an editor only while focused (`REQ-COL-02`). Drawing a connection is a view write-back, so it follows the rules under Queries and views. Moves and JSON Canvas files are `REQ-COL-03` and `REQ-COL-04`.

## Collaboration

Co-editing uses Yrs logs. The synced `.notes-app/collab.json` names the shared folders or the whole vault (`REQ-COL-05`). One device holds a lease and writes the Markdown file (`REQ-COL-06`). Undo is scoped to the client (`REQ-COL-07`). When histories start from different text, the person decides (`REQ-COL-08`). Retries follow `REQ-COL-09`.
