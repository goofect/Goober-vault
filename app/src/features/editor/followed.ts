import { createEffect, createRoot, createSignal, on } from "solid-js";
import { state } from "../../state/vault";
import type { EditorSession } from "./session";

const [focused, setFocused] = createSignal<EditorSession | null>(null);

/** The note that follow_focus panels show (REQ-WRK-06): that of the last focused editor,
 *  until another note is opened. Reading it never moves the keyboard. */
export const followedNote = (): string | null => focused()?.path() ?? state.current;

export const editorFocused = (session: EditorSession) => void setFocused(() => session);

export function editorClosed(session: EditorSession): void {
  if (focused() === session) setFocused(null);
}

createRoot(() => createEffect(on(() => state.current, () => setFocused(null), { defer: true })));
