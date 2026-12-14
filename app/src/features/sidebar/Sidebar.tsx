import { createResource, createSignal, For, Show } from "solid-js";
import { host, type TagCount } from "../../host";
import { pickAndOpenFolder, runSearch, setState, state } from "../../state/vault";
import { FileTree } from "../file-tree/FileTree";
import { SearchField, SearchResults } from "../search/Search";
import { FilesIcon, TagIcon, VaultIcon } from "../icons";
import { runWorkspaceTransition } from "../workspace/workspaceTransition";

export const SIDEBAR_MIN_WIDTH = 180;
export const SIDEBAR_MAX_WIDTH = 640;

const [width, setWidth] = createSignal(280);
const [hidden, setHidden] = createSignal(false);
export { hidden as sidebarHidden, width as sidebarWidth };

export function toggleSidebar() {
  runWorkspaceTransition(() => setHidden(!hidden()));
}

export function setSidebarHidden(value: boolean) {
  setHidden(value);
}

export function storeSidebarWidth(px: number) {
  const w = Math.round(Math.min(SIDEBAR_MAX_WIDTH, Math.max(SIDEBAR_MIN_WIDTH, px)));
  setWidth(w);
}

export function restoreSidebarState(restoredWidth: number, restoredHidden: boolean) {
  const w = Number.isFinite(restoredWidth)
    ? Math.round(Math.min(SIDEBAR_MAX_WIDTH, Math.max(SIDEBAR_MIN_WIDTH, restoredWidth)))
    : 280;
  setWidth(w);
  setHidden(restoredHidden);
}

function TagList() {
  const [tags] = createResource(
    () => state.indexVersion + (state.info ? 1 : 0),
    () => host.tagList().catch(() => [] as TagCount[]),
  );
  return (
    <div class="tag-list" role="group" aria-label="Tags">
      <Show when={(tags() ?? []).length > 0} fallback={<p class="empty">No tags in this folder.</p>}>
        <For each={tags()}>
          {(t) => (
            <button class="tag-row" title={`#${t.name} (${t.notes})`} style={{ "--depth": String(t.name.split("/").length - 1) }} onClick={() => void runSearch(`#${t.name}`)}>
              <TagIcon aria-hidden="true" />
              <span class="tag-name">{t.name.split("/").pop()}</span>
              <span class="tag-count">{t.notes}</span>
            </button>
          )}
        </For>
      </Show>
    </div>
  );
}

/** Arrow keys move between the two views, as in any tab list; only the chosen tab is a Tab stop. */
function onTabsKeyDown(event: KeyboardEvent & { currentTarget: HTMLElement }) {
  const next = event.key === "ArrowRight" || event.key === "ArrowLeft" ? (state.sidebarView === "files" ? "tags" : "files")
    : event.key === "Home" ? "files" : event.key === "End" ? "tags" : null;
  if (!next) return;
  event.preventDefault();
  setState("sidebarView", next);
  event.currentTarget.querySelectorAll<HTMLElement>('[role="tab"]')[next === "files" ? 0 : 1]?.focus();
}

/** The folder's name (click to open another), the search field, and files or tags. */
export function Sidebar() {
  return (
    <nav class="sidebar" aria-label={state.info?.name ?? "Folder"} hidden={hidden() || !state.info}>
      <header class="sidebar-head">
        <button class="vault-switch" title={state.info?.name ? `${state.info.name}\nOpen another folder (Mod+O)` : "Open another folder (Mod+O)"} onClick={() => void pickAndOpenFolder()}>
          <span class="vault-switch-name">{state.info?.name ?? "Open folder"}</span>
          <VaultIcon aria-hidden="true" />
        </button>
      </header>
      <Show when={state.info}>
        <SearchField />
        <Show
          when={state.query.trim()}
          fallback={
            <>
              <div class="sidebar-views" role="tablist" aria-label="List" onKeyDown={onTabsKeyDown}>
                <button role="tab" class="sidebar-view" tabIndex={state.sidebarView === "files" ? 0 : -1} aria-selected={state.sidebarView === "files"} onClick={() => setState("sidebarView", "files")}>
                  <FilesIcon aria-hidden="true" />
                  Notes
                </button>
                <button role="tab" class="sidebar-view" tabIndex={state.sidebarView === "tags" ? 0 : -1} aria-selected={state.sidebarView === "tags"} onClick={() => setState("sidebarView", "tags")}>
                  <TagIcon aria-hidden="true" />
                  Tags
                </button>
              </div>
              <Show when={state.sidebarView === "tags"} fallback={<FileTree />}>
                <TagList />
              </Show>
            </>
          }
        >
          <SearchResults />
        </Show>
      </Show>
    </nav>
  );
}
