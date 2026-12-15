import { ContextMenu } from "./features/file-tree/ContextMenu";
import { CommandPalette } from "./features/commands/CommandPalette";
import { StatusBar } from "./features/metrics/StatusBar";
import { LayoutEditor } from "./features/workspace/LayoutEditor";
import { currentThemeWarnings } from "./features/theme/apply";
import { lazy, Show, Suspense } from "solid-js";
import { state } from "./state/vault";

const Workspace = lazy(() => import("./features/workspace/Workspace").then(({ Workspace: component }) => ({ default: component })));
const ConstructorPicker = lazy(() => import("./features/constructors/ConstructorPicker").then(({ ConstructorPicker: component }) => ({ default: component })));
const MigrationSheet = lazy(() => import("./features/migrations/MigrationSheet").then(({ MigrationSheet: component }) => ({ default: component })));
const ThemeDiagnostics = lazy(() => import("./features/theme/ThemeDiagnostics").then(({ ThemeDiagnostics: component }) => ({ default: component })));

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
      <Show when={currentThemeWarnings().length > 0}>
        <Suspense>
          <ThemeDiagnostics />
        </Suspense>
      </Show>
      <ContextMenu />
      <CommandPalette />
      <Suspense>
        <ConstructorPicker />
      </Suspense>
      <Suspense>
        <MigrationSheet />
      </Suspense>
      <LayoutEditor />
    </div>
  );
}
