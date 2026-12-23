import { keyLabel } from "../file-tree/ContextMenu";
import { BackIcon, ForwardIcon } from "../icons";
import { canGoBack, canGoForward, goBack, goForward } from "./noteHistory";

/** Back and forward, at the start of the bar over the note. */
export function NoteNav() {
  return (
    <span class="note-nav">
      <button class="note-nav-button" aria-label="Go back" title={`Go back (${keyLabel("Mod+Alt+Left")})`} disabled={!canGoBack()} onClick={goBack}>
        <BackIcon class="icon" aria-hidden="true" />
      </button>
      <button class="note-nav-button" aria-label="Go forward" title={`Go forward (${keyLabel("Mod+Alt+Right")})`} disabled={!canGoForward()} onClick={goForward}>
        <ForwardIcon class="icon" aria-hidden="true" />
      </button>
    </span>
  );
}
