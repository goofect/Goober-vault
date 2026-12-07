import { Show } from "solid-js";
import { ContextMenu } from "./features/file-tree/ContextMenu";
import { FileTree } from "./features/file-tree/FileTree";
import { StatusBar } from "./features/metrics/StatusBar";
import { NoteView } from "./features/note-view/NoteView";
import { SearchField, SearchResults } from "./features/search/Search";
import { state } from "./state/vault";

export function App() {
  return (
    <div class="app" aria-busy={state.opening}>
      <nav class="sidebar" aria-label={state.info?.name ?? "Folder"}>
        <Show when={state.info}>
          <SearchField />
          <Show when={state.query.trim()} fallback={<FileTree />}>
            <SearchResults />
          </Show>
        </Show>
      </nav>
      <NoteView />
      <StatusBar />
      <ContextMenu />
    </div>
  );
}
