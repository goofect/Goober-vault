import { ContextMenu } from "./features/file-tree/ContextMenu";
import { CommandPalette } from "./features/commands/CommandPalette";
import { StatusBar } from "./features/metrics/StatusBar";
import { LayoutEditorDialog } from "./features/workspace/LayoutEditorDialog";
import { lazy, Suspense } from "solid-js";
import { state } from "./state/vault";

const Workspace = lazy(() => import("./features/workspace/Workspace").then(({ Workspace: component }) => ({ default: component })));

export function App() {
  return (
    <div
      class="app"
      aria-busy={state.opening}
    >
      <Suspense fallback={<div class="workspace" aria-label="Workspace" aria-busy="true" />}>
        <Workspace />
      </Suspense>
      <StatusBar />
      <ContextMenu />
      <CommandPalette />
      <LayoutEditorDialog />
    </div>
  );
}
