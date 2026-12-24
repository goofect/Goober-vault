import { createEffect, For, Show } from "solid-js";
import { attachContextMenu, type MenuItem } from "../file-tree/ContextMenu";
import { CloseIcon } from "../icons";
import { IconButton } from "../icons/IconButton";
import { state } from "../../state/vault";
import { closeTab, moveTab, openTabs, selectTab } from "./tabState";
import "./tabs.css";

const DRAG_TYPE = "application/x-note-tab";
const name = (path: string) => path.slice(path.lastIndexOf("/") + 1).replace(/\.md$/i, "");

/** What a right click, Shift+F10 or the Menu key offers on a tab. */
const tabMenu = (path: string): MenuItem[] => [
  { label: "Close tab", icon: CloseIcon, run: () => closeTab(path) },
  { label: "Close other tabs", run: () => openTabs().filter((other) => other !== path).forEach((other) => closeTab(other)) },
];

/** The open notes, shown once there are two or more, so one note looks as it always has. */
export function NoteTabs() {
  let list!: HTMLDivElement;
  const front = () => (state.current !== null && openTabs().includes(state.current) ? state.current : openTabs()[0]);

  createEffect(() => {
    void state.current;
    // After the row has drawn the tab.
    queueMicrotask(() => list?.querySelector('[aria-selected="true"]')?.scrollIntoView?.({ block: "nearest", inline: "nearest" }));
  });

  function onKeyDown(event: KeyboardEvent, path: string) {
    const shown = openTabs();
    const at = shown.indexOf(path);
    const to = event.key === "ArrowRight" ? shown[(at + 1) % shown.length]
      : event.key === "ArrowLeft" ? shown[(at - 1 + shown.length) % shown.length]
      : event.key === "Home" ? shown[0]
      : event.key === "End" ? shown[shown.length - 1]
      : undefined;
    if (to !== undefined) selectTab(to);
    else if (event.key === "Delete") closeTab(path);
    else return;
    event.preventDefault();
    list.querySelector<HTMLElement>('[aria-selected="true"]')?.focus();
  }

  return (
    <Show when={openTabs().length > 1}>
      <div class="note-tabs" data-part="notetabs" role="tablist" aria-label="Open notes" ref={list}>
        <For each={openTabs()}>
          {(path) => (
            <div
              class="note-tab"
              role="presentation"
              ref={(tab) => attachContextMenu(tab, () => tabMenu(path))}
              data-front={state.current === path ? "" : undefined}
              draggable={true}
              onDragStart={(event) => event.dataTransfer?.setData(DRAG_TYPE, path)}
              onDragOver={(event) => { if (event.dataTransfer?.types.includes(DRAG_TYPE)) event.preventDefault(); }}
              onDrop={(event) => {
                const from = event.dataTransfer?.getData(DRAG_TYPE);
                if (!from) return;
                event.preventDefault();
                moveTab(from, path);
              }}
              onMouseDown={(event) => { if (event.button === 1) event.preventDefault(); }}
              onAuxClick={(event) => { if (event.button === 1) closeTab(path); }}
            >
              <button
                class="note-tab-name"
                role="tab"
                aria-selected={state.current === path}
                tabIndex={front() === path ? 0 : -1}
                title={path}
                onClick={() => selectTab(path)}
                onKeyDown={(event) => onKeyDown(event, path)}
              >
                {name(path)}
              </button>
              <IconButton class="note-tab-close" tabIndex={-1} label={`Close ${name(path)}`} icon={CloseIcon} press={() => closeTab(path)} />
            </div>
          )}
        </For>
      </div>
    </Show>
  );
}
