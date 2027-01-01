// The last button of the bar over a note: what can be done to this note (REQ-WRK-32). The layout
// says what is in it.

import { Show } from "solid-js";
import type { LayoutButton } from "../../host";
import { setState } from "../../state/vault";
import { MoreIcon } from "../icons";
import { NOTE_MENU } from "../workspace/fallbackLayout";
import { openLayoutMenu } from "../workspace/layoutMenu";

export function NoteMenu(props: { path: string; entries?: readonly LayoutButton[] }) {
  const entries = () => props.entries ?? NOTE_MENU;
  let button!: HTMLButtonElement;
  /** Commands act on the note with the focus, and "Move to trash" on the row the file list is at,
   *  so both are this note before one runs. */
  const aim = () => {
    setState({ cursor: props.path, cursorVia: null });
    button.closest(".editor")?.querySelector<HTMLElement>(".cm-content")?.focus({ preventScroll: true });
  };
  return (
    <Show when={entries().length}>
      <button
        ref={button}
        class="editor-action"
        data-kind="icon"
        aria-label="Note menu"
        title="What can be done to this note"
        aria-haspopup="menu"
        onMouseDown={(event) => event.preventDefault()}
        onClick={() => void openLayoutMenu(button, entries(), aim)}
      >
        <MoreIcon aria-hidden="true" />
      </button>
    </Show>
  );
}
