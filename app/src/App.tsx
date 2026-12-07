import { ContextMenu } from "./features/file-tree/ContextMenu";
import { StatusBar } from "./features/metrics/StatusBar";
import { NoteView } from "./features/note-view/NoteView";
import { Sidebar, SidebarResizer, sidebarHidden, sidebarWidth } from "./features/sidebar/Sidebar";
import { state } from "./state/vault";

export function App() {
  return (
    <div
      class="app"
      aria-busy={state.opening}
      data-sidebar={sidebarHidden() || !state.info ? "hidden" : undefined}
      style={{ "--sidebar-width": `${sidebarWidth()}px` }}
    >
      <Sidebar />
      <SidebarResizer />
      <NoteView />
      <StatusBar />
      <ContextMenu />
    </div>
  );
}
