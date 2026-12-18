// View write-backs (6.3, D30). A drag in a saved view becomes one request to the core's
// revision-checked property path; the view has no write path of its own.

import {
  errorText,
  host,
  type PropertyTarget,
  type QueryRow,
  type SavedViewSpec,
} from "../../host";
import { state } from "../../state/vault";
import { editorSessionFor } from "../editor/registry";
import { fileName } from "./viewField";

export type WriteBackView = Pick<SavedViewSpec, "id" | "kind" | "on_drop" | "on_connect" | "tree" | "group_by" | "column_field">;

/** The property a board drop sets, when the board's columns are that property. */
export function dropField(view: WriteBackView): string | null {
  const set = view.on_drop?.set;
  if (!set || view.kind !== "board") return null;
  return (view.group_by ?? view.column_field) === set ? set : null;
}

export function rowTarget(row: QueryRow): PropertyTarget {
  return row.block_id ? { scope: "block", block_id: row.block_id } : { scope: "file" };
}

export function describeValue(value: unknown): string {
  if (typeof value === "string") return value;
  try {
    return JSON.stringify(value) ?? String(value);
  } catch {
    return String(value);
  }
}

export function unsavedMessage(path: string): string | null {
  const session = state.vaultKey ? editorSessionFor(state.vaultKey, path) : null;
  return session && session.status().kind !== "clean" ? `Save ${path} first before changing it from a view.` : null;
}

export function conflictMessage(reason: string | null | undefined, action: string): string {
  return reason
    ? `${action} was not saved: ${reason}`
    : `${action} was not saved because the note changed. Try again from the current view.`;
}

/** Sets the dragged entry's field to the column's value. Returns a sentence for a status line. */
export async function writeDrop(viewId: string, row: QueryRow, field: string, value: unknown): Promise<string> {
  const action = `Moving ${fileName(row.note)}`;
  const blocked = unsavedMessage(row.note);
  // `field` is the property the view declares; the core reads it from the view, not from here.
  if (blocked) return blocked;
  try {
    const note = await host.noteRead(row.note);
    const outcome = await host.savedViewWriteBack({
      action: "drop",
      view_id: viewId,
      note_path: row.note,
      base: note.revision,
      target: rowTarget(row),
      value,
    });
    if (outcome.outcome === "saved") return `${fileName(row.note)}: ${field} set to ${describeValue(value)}.`;
    if (outcome.outcome === "conflict") return conflictMessage(outcome.reason, action);
    return `${action} was not saved: the core asked for a confirmation a drop does not use.`;
  } catch (error: unknown) {
    return `${action} could not be saved: ${errorText(error)}`;
  }
}
