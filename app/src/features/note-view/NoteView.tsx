import { Show } from "solid-js";
import { Editor, hostBackend } from "../editor";
import { followLink, notePathChanged, pickAndOpenFolder, state } from "../../state/vault";

/** Markdown link destinations may be percent-encoded; wikilinks are not. */
function linkTarget(raw: string): string {
  try {
    return decodeURIComponent(raw);
  } catch {
    return raw;
  }
}

/** The open note, in live preview. There is no source mode and no separate reading view. */
export function NoteView() {
  return (
    <main class="note-pane">
      <Show
        when={state.info}
        fallback={
          <div class="empty">
            <p>No folder open.</p>
            <button class="link-button" onClick={() => void pickAndOpenFolder()}>
              Open folder
            </button>
          </div>
        }
      >
        {(info) => (
          <Show when={state.current} fallback={<p class="empty">No note open.</p>}>
            {(path) => (
              <Editor
                path={path()}
                scope={info().root}
                line={state.scrollToLine}
                backend={hostBackend}
                onPathChange={notePathChanged}
                onFollowLink={(target) => void followLink(linkTarget(target))}
              />
            )}
          </Show>
        )}
      </Show>
    </main>
  );
}
