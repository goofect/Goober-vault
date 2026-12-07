import { createResource, createSignal, For, onCleanup, Show } from "solid-js";
import { host, type TagCount } from "../../host";
import { pickAndOpenFolder, runSearch, setState, state } from "../../state/vault";
import { FileTree } from "../file-tree/FileTree";
import { SearchField, SearchResults } from "../search/Search";
import { FilesIcon, TagIcon, VaultIcon } from "../icons";

const WIDTH = "notes.sidebarWidth";
const HIDDEN = "notes.sidebarHidden";
const MIN = 180;
const MAX = 640;

const [width, setWidth] = createSignal(Number(localStorage.getItem(WIDTH)) || 280);
const [hidden, setHidden] = createSignal(localStorage.getItem(HIDDEN) === "1");
export { hidden as sidebarHidden, width as sidebarWidth };

export function toggleSidebar() {
  setHidden(!hidden());
  localStorage.setItem(HIDDEN, hidden() ? "1" : "0");
}

function resizeTo(px: number) {
  const w = Math.round(Math.min(MAX, Math.max(MIN, px)));
  setWidth(w);
  localStorage.setItem(WIDTH, String(w));
}

/** The edge between the sidebar and the note: drag it, or use the arrow keys on it. */
export function SidebarResizer() {
  function onPointerDown(e: PointerEvent) {
    e.preventDefault();
    const el = e.currentTarget as HTMLElement;
    el.setPointerCapture(e.pointerId);
    const move = (m: PointerEvent) => resizeTo(m.clientX);
    const up = () => {
      el.removeEventListener("pointermove", move);
      el.removeEventListener("pointerup", up);
    };
    el.addEventListener("pointermove", move);
    el.addEventListener("pointerup", up);
    onCleanup(up);
  }
  return (
    <div
      class="sidebar-resizer"
      role="separator"
      aria-orientation="vertical"
      aria-label="Sidebar width"
      aria-valuenow={width()}
      aria-valuemin={MIN}
      aria-valuemax={MAX}
      tabIndex={0}
      onPointerDown={onPointerDown}
      onDblClick={() => resizeTo(280)}
      onKeyDown={(e) => {
        if (e.key === "ArrowLeft") resizeTo(width() - 16);
        else if (e.key === "ArrowRight") resizeTo(width() + 16);
        else return;
        e.preventDefault();
      }}
    />
  );
}

function TagList() {
  const [tags] = createResource(
    () => state.indexVersion + (state.info ? 1 : 0),
    () => host.tagList().catch(() => [] as TagCount[]),
  );
  return (
    <div class="tag-list" role="list" aria-label="Tags">
      <Show when={(tags() ?? []).length > 0} fallback={<p class="empty">No tags in this folder.</p>}>
        <For each={tags()}>
          {(t) => (
            <button class="tag-row" role="listitem" style={{ "--depth": String(t.name.split("/").length - 1) }} onClick={() => void runSearch(`#${t.name}`)}>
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

/** The folder's name (click to open another), the search field, and files or tags. */
export function Sidebar() {
  return (
    <nav class="sidebar" aria-label={state.info?.name ?? "Folder"} hidden={hidden() || !state.info}>
      <header class="sidebar-head">
        <button class="vault-switch" title="Open another folder (Mod+O)" onClick={() => void pickAndOpenFolder()}>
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
              <div class="sidebar-views" role="tablist" aria-label="List">
                <button role="tab" class="sidebar-view" aria-selected={state.sidebarView === "files"} onClick={() => setState("sidebarView", "files")}>
                  <FilesIcon aria-hidden="true" />
                  Notes
                </button>
                <button role="tab" class="sidebar-view" aria-selected={state.sidebarView === "tags"} onClick={() => setState("sidebarView", "tags")}>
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
