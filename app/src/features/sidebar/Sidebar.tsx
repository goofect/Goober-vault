import { createResource, createSignal, createUniqueId, For, Match, Show, Suspense, Switch } from "solid-js";
import { errorText, host, type TagCount } from "../../host";
import { pickAndOpenFolder, runSearch, setState, state } from "../../state/vault";
import { FileTree } from "../file-tree/FileTree";
import { SearchField, SearchResults } from "../search/Search";
import { FilesIcon, OutlineIcon, TagIcon, VaultIcon } from "../icons";
import { runWorkspaceTransition } from "../workspace/workspaceTransition";
import { Outline } from "./Outline";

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
    () => host.tagList().catch((error: unknown) => `Could not load: ${errorText(error)}`),
    // A string says why the list could not be read.
    { initialValue: null as TagCount[] | string | null },
  );
  const list = () => (typeof tags.latest === "string" ? undefined : tags.latest);
  return (
    <div class="tag-list" role="group" aria-label="Tags">
      <Show when={list()?.length} fallback={<Show when={tags.latest}><p class="empty" role="status">{list() ? "No tags in this folder." : String(tags.latest)}</p></Show>}>
        <For each={list()}>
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

const VIEWS = [
  { id: "files", label: "Notes", Icon: FilesIcon },
  { id: "tags", label: "Tags", Icon: TagIcon },
  { id: "outline", label: "Outline", Icon: OutlineIcon },
] as const;

/** Arrow keys move between the views, as in any tab list; only the chosen tab is a Tab stop. */
function onTabsKeyDown(event: KeyboardEvent & { currentTarget: HTMLElement }) {
  const at = VIEWS.findIndex((view) => view.id === state.sidebarView);
  const next = event.key === "ArrowRight" ? (at + 1) % VIEWS.length
    : event.key === "ArrowLeft" ? (at + VIEWS.length - 1) % VIEWS.length
    : event.key === "Home" ? 0 : event.key === "End" ? VIEWS.length - 1 : null;
  if (next === null) return;
  event.preventDefault();
  setState("sidebarView", VIEWS[next]!.id);
  event.currentTarget.querySelectorAll<HTMLElement>('[role="tab"]')[next]?.focus();
}

/** The folder's name (click to open another), the search field, and files, tags or outline. */
export function Sidebar() {
  const id = createUniqueId();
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
                <For each={VIEWS}>
                  {(view) => (
                    <button role="tab" id={`${id}-${view.id}`} aria-controls={id} class="sidebar-view" tabIndex={state.sidebarView === view.id ? 0 : -1} aria-selected={state.sidebarView === view.id} onClick={() => setState("sidebarView", view.id)}>
                      <view.Icon aria-hidden="true" />
                      {view.label}
                    </button>
                  )}
                </For>
              </div>
              <div id={id} class="sidebar-panel" role="tabpanel" aria-labelledby={`${id}-${state.sidebarView}`}>
                <Switch fallback={<FileTree />}>
                  <Match when={state.sidebarView === "tags"}><TagList /></Match>
                  <Match when={state.sidebarView === "outline"}><Suspense><Outline /></Suspense></Match>
                </Switch>
              </div>
            </>
          }
        >
          <SearchResults />
        </Show>
      </Show>
    </nav>
  );
}
