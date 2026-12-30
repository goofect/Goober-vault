import { createUniqueId, For, Match, Show, Suspense, Switch } from "solid-js";
import { runCommand } from "../../commands";
import type { LayoutButton } from "../../host";
import { pickAndOpenFolder, setState, state } from "../../state/vault";
import { keyLabel } from "../file-tree/ContextMenu";
import { FileTree } from "../file-tree/FileTree";
import { SearchField, SearchResults } from "../search/Search";
import { CommandsIcon, FilesIcon, NewNoteIcon, OutlineIcon, TagIcon, VaultIcon } from "../icons";
import { IconButton } from "../icons/IconButton";
import { LayoutButtonView } from "../workspace/ButtonsPanel";
import { markPanelOnScreen, panelOnScreen } from "../workspace/panelsOnScreen";
import { Outline } from "./Outline";
import { SIDEBAR_BUTTONS, sidebarHidden } from "./sidebarState";
import { TagList } from "./TagList";

const VIEWS = [
  { id: "files", label: "Notes", Icon: FilesIcon },
  { id: "tags", label: "Tags", Icon: TagIcon },
  { id: "outline", label: "Outline", Icon: OutlineIcon },
] as const;

/** A list with a panel of its own is left out here. */
const views = () => VIEWS.filter((view) => view.id === "files" || !panelOnScreen(view.id));
const chosen = () => views().find((view) => view.id === state.sidebarView)?.id ?? "files";

/** Arrow keys move between the views, as in any tab list; only the chosen tab is a Tab stop. */
function onTabsKeyDown(event: KeyboardEvent & { currentTarget: HTMLElement }) {
  const shown = views();
  const at = shown.findIndex((view) => view.id === chosen());
  const next = event.key === "ArrowRight" ? (at + 1) % shown.length
    : event.key === "ArrowLeft" ? (at + shown.length - 1) % shown.length
    : event.key === "Home" ? 0 : event.key === "End" ? shown.length - 1 : null;
  if (next === null) return;
  event.preventDefault();
  setState("sidebarView", shown[next]!.id);
  event.currentTarget.querySelectorAll<HTMLElement>('[role="tab"]')[next]?.focus();
}

/** A button with a picture here keeps it unless the layout words it; any other shows its words. */
const PICTURES: Readonly<Record<string, { label: string; icon: typeof NewNoteIcon }>> = {
  "new-note": { label: "New note", icon: NewNoteIcon },
  "palette.open": { label: "Open command palette", icon: CommandsIcon },
};

function HeadButton(props: { item: LayoutButton }) {
  const picture = () => (props.item.label === undefined ? PICTURES[props.item.command ?? ""] : undefined);
  // A read-only folder takes no new note, however the button is worded.
  return (
    <Show when={!(state.readOnly && props.item.command === "new-note")}>
      <Show when={picture()} fallback={<LayoutButtonView item={props.item} />}>
        {(shown) => <IconButton label={shown().label} command={props.item.command} icon={shown().icon} press={() => runCommand(props.item.command!)} />}
      </Show>
    </Show>
  );
}

/** The folder's name (click to open another), the search field, and files, tags or outline. */
export function Sidebar(props: { buttons?: readonly LayoutButton[] }) {
  const id = createUniqueId();
  markPanelOnScreen("file_tree");
  return (
    <nav class="sidebar" data-part="sidebar" aria-label={state.info?.name ?? "Folder"} hidden={sidebarHidden() || !state.info}>
      <header class="sidebar-head" data-own-buttons={props.buttons ? "" : undefined}>
        <button class="vault-switch" title={`${state.info?.name ? `${state.info.name}\n` : ""}Open another folder (${keyLabel("Mod+O")})`} onClick={() => void pickAndOpenFolder()}>
          <span class="vault-switch-name">{state.info?.name ?? "Open folder"}</span>
          <VaultIcon aria-hidden="true" />
        </button>
        <Show when={state.info}>
          <For each={props.buttons ?? SIDEBAR_BUTTONS}>{(item) => <HeadButton item={item} />}</For>
        </Show>
      </header>
      <Show when={state.info}>
        <Show when={!panelOnScreen("search")}><SearchField /></Show>
        <Show
          when={!panelOnScreen("search") && state.query.trim()}
          fallback={
            <>
              <Show when={views().length > 1}>
                <div class="sidebar-views" role="tablist" aria-label="List" onKeyDown={onTabsKeyDown}>
                  <For each={views()}>
                    {(view) => (
                      <button role="tab" id={`${id}-${view.id}`} aria-controls={id} class="sidebar-view" tabIndex={chosen() === view.id ? 0 : -1} aria-selected={chosen() === view.id} onClick={() => setState("sidebarView", view.id)}>
                        <view.Icon aria-hidden="true" />
                        {view.label}
                      </button>
                    )}
                  </For>
                </div>
              </Show>
              <div id={id} class="sidebar-panel" role={views().length > 1 ? "tabpanel" : undefined} aria-labelledby={views().length > 1 ? `${id}-${chosen()}` : undefined}>
                <Switch fallback={<FileTree />}>
                  <Match when={chosen() === "tags"}><TagList /></Match>
                  <Match when={chosen() === "outline"}><Suspense><Outline /></Suspense></Match>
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
