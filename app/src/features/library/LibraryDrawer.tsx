// The library drawer (W8): Reference suggestions, search, the reader and the library
// manager, docked beside the workspace. Loaded lazily from `App.tsx` the first time the
// drawer opens, so the startup bundle carries only `state.ts`.

import { createEffect, For, Match, on, onCleanup, Switch } from "solid-js";
import { closeLibrary, libraryTab, setLibraryTab, type LibraryTab } from "./state";
import { composing } from "../../ime";
import { ReferencePanel } from "./ReferencePanel";
import { SearchPanel } from "./SearchPanel";
import { ReaderPanel } from "./ReaderPanel";
import { LibraryManager } from "./LibraryManager";
import "./library.css";

const TABS: { id: LibraryTab; title: string }[] = [
  { id: "reference", title: "Reference" },
  { id: "search", title: "Search" },
  { id: "reader", title: "Reader" },
  { id: "library", title: "Library" },
];

export function LibraryDrawer() {
  let drawer!: HTMLElement;
  const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  // Once whatever opened the drawer has settled, so Escape closes it.
  createEffect(on(libraryTab, () => setTimeout(() => {
    if (drawer.isConnected && !drawer.contains(document.activeElement)) drawer.querySelector<HTMLElement>('[aria-selected="true"]')?.focus();
  })));
  onCleanup(() => {
    if (drawer.contains(document.activeElement) && opener?.isConnected) opener.focus();
  });

  return (
    <aside
      ref={drawer}
      class="library-drawer"
      data-layer="overlay"
      aria-label="Encyclopedia library"
      onKeyDown={(event) => {
        if (event.key === "Escape" && !event.defaultPrevented && !composing(event)) closeLibrary();
      }}
    >
      <div class="library-tabs" role="tablist" aria-label="Library views">
        <For each={TABS}>
          {(tab) => (
            <button
              type="button"
              role="tab"
              id={`library-tab-${tab.id}`}
              aria-selected={libraryTab() === tab.id}
              aria-controls="library-body"
              onClick={() => setLibraryTab(tab.id)}
            >
              {tab.title}
            </button>
          )}
        </For>
        <button type="button" class="library-close" aria-label="Close library" onClick={closeLibrary}>×</button>
      </div>
      <div class="library-body" id="library-body" role="tabpanel" aria-labelledby={`library-tab-${libraryTab()}`}>
        {/* The reader stays mounted so its history survives switching tabs. */}
        <div hidden={libraryTab() !== "reader"}>
          <ReaderPanel />
        </div>
        <Switch>
          <Match when={libraryTab() === "reference"}><ReferencePanel /></Match>
          <Match when={libraryTab() === "search"}><SearchPanel /></Match>
          <Match when={libraryTab() === "library"}><LibraryManager /></Match>
        </Switch>
      </div>
    </aside>
  );
}
