import { Show } from "solid-js";
import { host, type LayoutButton, type NotePropertiesPlace } from "../../host";
import { Editor, type EmbedContent, hostBackend, type ImageSource, type Suggestions } from "../editor";
import { conceptsApi } from "../../host/api/concepts";
import { openNewConcept } from "../definitions/dialogState";
import { createAndOpenFolder, followLink, notePathChanged, pickAndOpenFolder, runSearch, setState, state } from "../../state/vault";
import { openConstructorCreation } from "../constructors/actions";
import { renameFromTitle, titleFocus } from "../file-tree/actions";
import { Backlinks } from "../backlinks/Backlinks";
import { RecordPanel } from "../record/RecordPanel";
import { panelOnScreen } from "../workspace/panelsOnScreen";
import { NoteNav } from "../history/NoteNav";
import { NoteTabs } from "../tabs/NoteTabs";
import { openBeside } from "../tabs/tabState";
import { FolderOpenIcon } from "../icons";
import { pagesFor } from "../folders/noteFolders";
import { StartActions } from "../start/StartActions";
import { themeOf } from "../looks/looks";
import { noteThemes } from "../theme/apply";
import { NoteMenu } from "./NoteMenu";
import { previewBadge, statusBadge } from "./badges";

/** Markdown link destinations may be percent-encoded; wikilinks are not. */
function linkTarget(raw: string): string {
  try {
    return decodeURIComponent(raw);
  } catch {
    return raw;
  }
}

function unresolvedTitle(target: string): string {
  return target.split("#", 1)[0]!.split("/").pop()!.replace(/\.md$/i, "");
}

/** `![[note]]` content: the host resolves the link and renders the note (sanitised), in
 *  one call, so both steps read the same vault. */
async function embed(target: string, currentPath: string): Promise<EmbedContent | null> {
  const loaded = await host.embedLoad(target, currentPath);
  if (!loaded) return null;
  return {
    path: loaded.target.path,
    html: loaded.note?.html ?? null,
    line: loaded.slice?.line ?? (loaded.note ? loaded.target.line : null),
    blockId: loaded.slice?.block_id ?? null,
    anchor: loaded.slice?.anchor ?? null,
    headingPath: loaded.slice?.heading_path ?? null,
    ambiguous: loaded.slice?.ambiguous ?? false,
    fragmentMissing: loaded.target.fragment_missing,
  };
}

/** The enrichment line under a link's hover preview; empty when the note has none. */
async function badge(path: string): Promise<string | null> {
  const [found] = await host.noteBadges([path]).catch(() => []);
  return found ? previewBadge(found) : null;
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
  notes: async (q, field, currentNote) => {
    const found = await (field && currentNote
      ? host.linkSuggestForNote(currentNote, field, q, 30).catch(() => [])
      : host.linkSuggest(q, 30).catch(() => []));
    if (!found.length) return found;
    // Enrichment is optional: a failed read leaves the plain suggestions.
    const badges = new Map((await host.noteBadges(found.filter((note) => !note.concept).map((note) => note.path)).catch(() => []))
      .map((badge) => [badge.path, statusBadge(badge)] as const));
    return found.map((note) => ({ ...note, badge: badges.get(note.path) ?? null }));
  },
  async anchors(note) {
    try {
      const target = note.trim() ? await host.linkResolve(note) : state.current ? { path: state.current } : null;
      if (!target) return null;
      const [anchors, blocks] = await Promise.all([host.noteAnchors(target.path), host.noteBlocks(target.path)]);
      return {
        path: target.path,
        headings: anchors.headings.map((heading) => ({ text: heading.text })),
        blocks: blocks.blocks.map((block) => ({
          id: block.authored_anchor ?? "",
          blockId: block.block.block_id,
          line: block.line,
          portable: block.authored_anchor !== null,
        })),
      };
    } catch {
      return null;
    }
  },
  async makePortable(path, blockId) {
    try {
      const source = await host.noteRead(path);
      const result = await host.blockMakePortable(path, source.revision, blockId);
      if (result.outcome !== "saved") return null;
      const updated = await host.noteRead(path);
      return { anchor: result.anchor, sourceAfter: updated.text };
    } catch {
      return null;
    }
  },
  tags: () => host.tagList().catch(() => []),
  async newConcept(field, currentNote) {
    if (state.readOnly) return null;
    if (field && currentNote && !(await conceptsApi.fieldTakes(currentNote, field).catch(() => false))) return null;
    return openNewConcept;
  },
};

/** The open note, in live preview. There is no source mode and no separate reading view. */
export function NoteView(props: { path?: string; properties?: NotePropertiesPlace; menu?: readonly LayoutButton[] } = {}) {
  return (
    <div class="note-pane">
      <Show when={!props.path && state.info}>
        <NoteTabs />
      </Show>
      <Show
        when={state.info}
        fallback={
          <div class="welcome">
            <FolderOpenIcon aria-hidden="true" />
            <h1 class="welcome-title">No folder open</h1>
            <p class="welcome-text">Open a folder of Markdown notes, such as an Obsidian vault, or create a new one. Notes stay as files in that folder.</p>
            <button class="button" data-kind="primary" onClick={() => void pickAndOpenFolder()}>
              Open folder…
            </button>
            <button class="button" onClick={() => void createAndOpenFolder()}>
              Create folder…
            </button>
            <StartActions commands={["import-vault", "palette.open"]} />
          </div>
        }
      >
        {(info) => (
          <Show
            when={props.path ?? state.current}
            fallback={
              <div class="start-empty">
                <p class="empty">No note open.</p>
                <StartActions commands={["new-note", "note.open", "palette.open"]} />
              </div>
            }
          >
            {(path) => (
              // What the note's own theme is set on. It is around the editor, whose own values build on the theme's.
              <div class="note-theme" data-note-theme={themeOf(path())} data-materials={noteThemes().get(themeOf(path()) ?? "") || undefined}>
                <Editor
                  path={path()}
                  leading={props.path ? undefined : <NoteNav />}
                  trailing={<NoteMenu path={path()} entries={props.menu} />}
                  scope={info().root}
                  vaultKey={state.vaultKey ?? ""}
                  indexVersion={state.indexVersion}
                  line={props.path ? null : state.scrollToLine}
                  onlyPages={props.path ? null : pagesFor(path(), state.via)}
                  backend={hostBackend}
                  properties={(place, close) => <RecordPanel path={path()} place={place} onClose={close} />}
                  propertiesPlace={props.properties}
                  onPathChange={notePathChanged}
                  onFollowLink={(target, position, inNewTab) => {
                    const decoded = linkTarget(target);
                    const follow = () => followLink(decoded, async () => {
                      const plainNotePath = decoded.split("#", 1)[0]!;
                      if (position === undefined) {
                        setState("notice", `No note called “${decoded}” in this folder.`);
                        return;
                      }
                      const schemaHints = await host.constructorSchemaHints(path(), position);
                      openConstructorCreation({
                        schemaHints,
                        title: unresolvedTitle(plainNotePath),
                        plainNotePath,
                      });
                    });
                    void (inNewTab ? openBeside(follow) : follow());
                  }}
                  onInstantiate={(schemaId, created) => openConstructorCreation({
                    schemaId,
                    onCreated: created,
                  })}
                  onTag={(tag) => void runSearch(tag)}
                  embed={embed}
                  badge={badge}
                  image={image}
                  saveAttachment={host.attachmentSave}
                  onAttachmentError={(message) => setState("notice", message)}
                  suggest={suggest}
                  sanitize={host.htmlSanitize}
                  onRename={state.readOnly ? undefined : renameFromTitle}
                  focusTitle={!props.path && titleFocus() === path()}
                  footer={<Show when={props.path || !panelOnScreen("links")}><Backlinks path={path()} /></Show>}
                />
              </div>
            )}
          </Show>
        )}
      </Show>
    </div>
  );
}
