import { Show } from "solid-js";
import { host } from "../../host";
import { Editor, type EmbedContent, hostBackend } from "../editor";
import { followLink, notePathChanged, pickAndOpenFolder, runSearch, state } from "../../state/vault";

/** Markdown link destinations may be percent-encoded; wikilinks are not. */
function linkTarget(raw: string): string {
  try {
    return decodeURIComponent(raw);
  } catch {
    return raw;
  }
}

/** `![[note]]` content: the host resolves the link and renders the note (sanitised). */
async function embed(target: string): Promise<EmbedContent | null> {
  const resolved = await host.linkResolve(target);
  if (!resolved) return null;
  if (!/\.md$/i.test(resolved.path)) return { path: resolved.path, html: null, line: null };
  const rendered = await host.noteRender(resolved.path);
  return { path: resolved.path, html: rendered.html, line: resolved.line };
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
                onTag={(tag) => void runSearch(tag)}
                embed={embed}
              />
            )}
          </Show>
        )}
      </Show>
    </main>
  );
}
