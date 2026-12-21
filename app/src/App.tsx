import { ContextMenu } from "./features/file-tree/ContextMenu";
import { CommandPalette } from "./features/commands/CommandPalette";
import { StatusBar } from "./features/metrics/StatusBar";
import { currentThemeWarnings } from "./features/theme/apply";
import { lazy, Show, Suspense } from "solid-js";
import { state } from "./state/vault";
import { defineRelationRequest, defineTypeRequest } from "./features/definitions/dialogState";
import { libraryOpen } from "./features/library/state";
import { layoutMakerOpen } from "./features/workspace/layoutMakerState";

const Workspace = lazy(() => import("./features/workspace/Workspace").then(({ Workspace: component }) => ({ default: component })));
const ConstructorPicker = lazy(() => import("./features/constructors/ConstructorPicker").then(({ ConstructorPicker: component }) => ({ default: component })));
const DefineRelationDialog = lazy(() => import("./features/definitions/DefineRelationDialog").then(({ DefineRelationDialog: component }) => ({ default: component })));
const DefineTypeDialog = lazy(() => import("./features/definitions/DefineTypeDialog").then(({ DefineTypeDialog: component }) => ({ default: component })));
const ExtractDialog = lazy(() => import("./features/extract/ExtractDialog").then(({ ExtractDialog: component }) => ({ default: component })));
const LayoutEditor = lazy(() => import("./features/workspace/LayoutEditor").then(({ LayoutEditor: component }) => ({ default: component })));
const LayoutMaker = lazy(() => import("./features/workspace/LayoutMaker").then(({ LayoutMaker: component }) => ({ default: component })));
const LibraryDrawer = lazy(() => import("./features/library/LibraryDrawer").then(({ LibraryDrawer: component }) => ({ default: component })));
const ThemeDiagnostics = lazy(() => import("./features/theme/ThemeDiagnostics").then(({ ThemeDiagnostics: component }) => ({ default: component })));

export function App() {
  return (
    <div
      class="app"
      aria-busy={state.opening}
      data-library-open={libraryOpen() ? "" : undefined}
      data-layout-maker-open={layoutMakerOpen() ? "" : undefined}
    >
      <Suspense fallback={<div class="workspace" aria-label="Workspace" aria-busy="true" />}>
        <Workspace />
      </Suspense>
      <Show when={layoutMakerOpen()}>
        <Suspense>
          <LayoutMaker />
        </Suspense>
      </Show>
      <Show when={libraryOpen()}>
        <Suspense>
          <LibraryDrawer />
        </Suspense>
      </Show>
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
      <Show when={defineRelationRequest()}>
        <Suspense>
          <DefineRelationDialog />
        </Suspense>
      </Show>
      <Show when={defineTypeRequest()}>
        <Suspense>
          <DefineTypeDialog />
        </Suspense>
      </Show>
      <Suspense>
        <ExtractDialog />
      </Suspense>
      <Suspense>
        <LayoutEditor />
      </Suspense>
    </div>
  );
}
