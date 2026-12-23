// Moving a board card (REQ-VUE-24): the view's `on_drop` names the property, and the column
// dropped on gives its value. The write is the core's revision-checked patch (REQ-VUE-13).

import { createSignal } from "solid-js";
import { errorText, host, type QueryRow, type SavedViewSpec } from "../../host";
import { state } from "../../state/vault";
import { editorSessionFor } from "../editor/registry";
import { fileName } from "./viewField";

// A private type, so a card dropped on an editor inserts nothing.
const CARD_TYPE = "application/x-notes-card";

/**
 * The property a drop writes, when the board can move cards: the drop must set the field the
 * columns are grouped by, or a column's value would land in another property.
 */
export function movableField(view: Pick<SavedViewSpec, "on_drop" | "group_by" | "column_field">): string | null {
  const grouping = view.group_by ?? view.column_field;
  return view.on_drop && view.on_drop.set === grouping ? grouping : null;
}

/** Writes a moved card and returns the sentence that says what happened. */
export async function writeCardMove(viewId: string, row: QueryRow, value: unknown): Promise<string> {
  const name = fileName(row.note);
  const session = editorSessionFor(state.vaultKey ?? "", row.note);
  if (session && session.status().kind !== "clean") return `Save ${row.note} first before moving its card.`;
  try {
    const note = await host.noteRead(row.note);
    const outcome = await host.savedViewWriteBack({
      action: "drop",
      view_id: viewId,
      note_path: row.note,
      base: note.revision,
      target: row.block_id ? { scope: "block", block_id: row.block_id } : { scope: "file" },
      value,
    });
    return outcome.outcome === "saved"
      ? `Moved ${name} to ${Array.isArray(value) ? value.join(", ") : String(value)}.`
      : `${name} was not moved because the note changed. Try again.`;
  } catch (error: unknown) {
    return `${name} could not be moved: ${errorText(error)}`;
  }
}

export type MoveColumn = { value: unknown; rows: readonly QueryRow[] };

/** A card moved by key, to be focused again where it lands: a write redraws the board. */
let landing: { board: string; entityId: string; value: string } | null = null;

export function claimLanding(board: string, column: MoveColumn): string | null {
  if (!landing || landing.board !== board || landing.value !== JSON.stringify(column.value)) return null;
  const { entityId } = landing;
  if (!column.rows.some((row) => row.entity_id === entityId)) return null;
  landing = null;
  return entityId;
}

/** The pointer and keyboard handlers of one board. Without `onMove` nothing can be moved. */
export function createCardMoves(
  board: () => string,
  columns: () => readonly MoveColumn[],
  onMove: () => ((row: QueryRow, value: unknown) => void) | undefined,
) {
  const [held, setHeld] = createSignal<QueryRow | null>(null);
  const takesCards = (column: MoveColumn) => column.value !== null && column.value !== undefined;
  const accepts = (column: MoveColumn) => {
    const row = held();
    return row !== null && onMove() !== undefined && takesCards(column)
      && !column.rows.some((entry) => entry.entity_id === row.entity_id);
  };

  return {
    enabled: () => onMove() !== undefined,
    dragStart(event: DragEvent, row: QueryRow) {
      if (!onMove()) return;
      event.stopPropagation();
      event.dataTransfer?.setData(CARD_TYPE, row.entity_id);
      setHeld(row);
    },
    dragEnd() {
      setHeld(null);
    },
    dragOver(event: DragEvent, column: MoveColumn) {
      if (!accepts(column)) return;
      event.preventDefault();
      event.stopPropagation();
    },
    drop(event: DragEvent, column: MoveColumn) {
      const row = held();
      if (!row || !accepts(column)) return;
      event.preventDefault();
      event.stopPropagation();
      setHeld(null);
      onMove()!(row, column.value);
    },
    /** Alt with Left or Right moves the focused card to the next column that takes cards. */
    keyDown(event: KeyboardEvent, row: QueryRow | undefined, from: MoveColumn): boolean {
      if (!event.altKey || (event.key !== "ArrowLeft" && event.key !== "ArrowRight")) return false;
      const move = onMove();
      if (!move || !row) return false;
      event.preventDefault();
      const all = columns();
      const step = event.key === "ArrowRight" ? 1 : -1;
      const start = all.findIndex((column) => JSON.stringify(column.value) === JSON.stringify(from.value));
      for (let index = start + step; start >= 0 && index >= 0 && index < all.length; index += step) {
        const column = all[index];
        if (!takesCards(column)) continue;
        landing = { board: board(), entityId: row.entity_id, value: JSON.stringify(column.value) };
        move(row, column.value);
        break;
      }
      return true;
    },
  };
}

export type CardMoves = ReturnType<typeof createCardMoves>;
