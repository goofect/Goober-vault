import { Show } from "solid-js";
import { host } from "../../host";
import { Editor, type EmbedContent, hostBackend, type ImageSource, type Suggestions } from "../editor";
import { followLink, notePathChanged, pickAndOpenFolder, runSearch, state } from "../../state/vault";
import { renameFromTitle, titleFocus } from "../file-tree/actions";
import { Backlinks } from "../backlinks/Backlinks";
import { FolderOpenIcon } from "../icons";

/** Markdown link destinations may be percent-encoded; wikilinks are not. */
function linkTarget(raw: string): string {
  try {
    return decodeURIComponent(raw);
  } catch {
    return raw;
  }
}

/** `![[note]]` content: the host resolves the link and renders the note (sanitised), in
 *  one call, so both steps read the same vault. */
async function embed(target: string): Promise<EmbedContent | null> {
  const loaded = await host.embedLoad(target);
  if (!loaded) return null;
  return { path: loaded.target.path, html: loaded.note?.html ?? null, line: loaded.note ? loaded.target.line : null };
}

/** An image link in the vault, as a URL the host serves, or why it cannot be shown. */
async function image(target: string): Promise<ImageSource> {
  const name = linkTarget(target).split("#")[0];
  try {
    const resolved = await host.linkResolve(name);
    if (!resolved) return { problem: `No image called “${name}” in this folder.` };
    return { url: await host.assetUrl(resolved.path) };
  } catch (e) {
    return { problem: (e as { message?: string }).message ?? `Could not show ${name}.` };
  }
}

/** Suggestions from the index. A refused read (another folder opened) offers nothing. */
const suggest: Suggestions = {
  notes: (q) => host.linkSuggest(q, 30).catch(() => []),
  async anchors(note) {
    try {
      const target = note.trim() ? await host.linkResolve(note) : state.current ? { path: state.current } : null;
      return target ? await host.noteAnchors(target.path) : null;
    } catch {
      return null;
    }
  },
  tags: () => host.tagList().catch(() => []),
};

/** The open note, in live preview. There is no source mode and no separate reading view. */
export function NoteView() {
  return (
    <main class="note-pane">
      <Show
        when={state.info}
        fallback={
          <div class="welcome">
            <FolderOpenIcon aria-hidden="true" />
            <h1 class="welcome-title">No folder open</h1>
            <p class="welcome-text">Open a folder of Markdown notes, such as an Obsidian vault. Notes stay as files in that folder.</p>
            <button class="button" data-kind="primary" onClick={() => void pickAndOpenFolder()}>
              Open folder…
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
                image={image}
                suggest={suggest}
                sanitize={host.htmlSanitize}
                propertyType={(key) => state.propertyTypes[key] ?? state.propertyTypes[key.toLowerCase()]}
                onRename={renameFromTitle}
                focusTitle={titleFocus() === path()}
                footer={<Backlinks path={path()} />}
              />
            )}
          </Show>
        )}
      </Show>
    </main>
  );
}
