import { BackIcon, ForwardIcon } from "../icons";
import { IconButton } from "../icons/IconButton";
import { canGoBack, canGoForward, goBack, goForward } from "./noteHistory";

/** Back and forward, at the start of the bar over the note. */
export function NoteNav() {
  return (
    <span class="note-nav" data-part="notenav">
      <IconButton class="note-nav-button" label="Go back" icon={BackIcon} command="note.back" disabled={!canGoBack()} press={goBack} />
      <IconButton class="note-nav-button" label="Go forward" icon={ForwardIcon} command="note.forward" disabled={!canGoForward()} press={goForward} />
    </span>
  );
}
