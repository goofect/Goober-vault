import { ContextMenu } from "./features/file-tree/ContextMenu";
import { CommandPalette } from "./features/commands/CommandPalette";
import { StatusBar } from "./features/metrics/StatusBar";
import { folderDialogFor } from "./features/folders/noteFolders";
import { backdrop } from "./features/theme/apply";
import { followLayoutTheme } from "./features/theme/layoutTheme";
import { statusPlace } from "./features/metrics/statusSetting";
import { lazy, Show, Suspense } from "solid-js";
import { state } from "./state/vault";
import { defineRelationRequest, defineTypeRequest, conceptCardRequest, coverageRequest, newConceptRequest } from "./features/definitions/dialogState";
import { libraryOpen } from "./features/library/state";
import { lookPanelFor } from "./features/looks/looks";
import { themeEditorOpen } from "./features/theme/editorOpen";
import { arrangeOpen } from "./features/arrange/arrangeState";
import { settingsOpen } from "./features/settings/settingsState";
import { insertViewOpen } from "./features/views/insertViewState";

const Arrange = lazy(() => import("./features/arrange/Arrange").then(({ Arrange: component }) => ({ default: component })));
const Workspace = lazy(() => import("./features/workspace/Workspace").then(({ Workspace: component }) => ({ default: component })));
const ConstructorPicker = lazy(() => import("./features/constructors/ConstructorPicker").then(({ ConstructorPicker: component }) => ({ default: component })));
const InsertViewDialog = lazy(() => import("./features/views/InsertViewDialog").then(({ InsertViewDialog: component }) => ({ default: component })));
const DefineRelationDialog = lazy(() => import("./features/definitions/DefineRelationDialog").then(({ DefineRelationDialog: component }) => ({ default: component })));
const DefineTypeDialog = lazy(() => import("./features/definitions/DefineTypeDialog").then(({ DefineTypeDialog: component }) => ({ default: component })));
const ConceptCardDialog = lazy(() => import("./features/definitions/ConceptCardDialog").then(({ ConceptCardDialog: component }) => ({ default: component })));
const CoverageDialog = lazy(() => import("./features/definitions/CoverageDialog").then(({ CoverageDialog: component }) => ({ default: component })));
const NewConceptDialog = lazy(() => import("./features/definitions/NewConceptDialog").then(({ NewConceptDialog: component }) => ({ default: component })));
const ExtractDialog = lazy(() => import("./features/extract/ExtractDialog").then(({ ExtractDialog: component }) => ({ default: component })));
const Settings = lazy(() => import("./features/settings/Settings").then(({ Settings: component }) => ({ default: component })));
const LayoutEditor = lazy(() => import("./features/workspace/LayoutEditor").then(({ LayoutEditor: component }) => ({ default: component })));
const ThemeEditor = lazy(() => import("./features/theme/editor/ThemeEditor").then(({ ThemeEditor: component }) => ({ default: component })));
const FolderDialog = lazy(() => import("./features/folders/FolderDialog").then(({ FolderDialog: component }) => ({ default: component })));
const LookPanel = lazy(() => import("./features/looks/LookPanel").then(({ LookPanel: component }) => ({ default: component })));
const LiveBackdrop = lazy(() => import("./features/theme/LiveBackdrop").then(({ LiveBackdrop: component }) => ({ default: component })));
const LibraryDrawer = lazy(() => import("./features/library/LibraryDrawer").then(({ LibraryDrawer: component }) => ({ default: component })));

export function App() {
  followLayoutTheme();
  return (
    <div
      data-part="workbench"
      aria-busy={state.opening}
      data-layout={state.activeLayoutId ?? undefined}
      data-library-open={libraryOpen() ? "" : undefined}
      data-look-open={lookPanelFor() || themeEditorOpen() ? "" : undefined}
    >
      {/* Behind everything: CSS paints it, and it holds only the theme's background (REQ-WRK-62, 66). */}
      <div data-layer="backdrop" aria-hidden="true">
        <Show when={backdrop()}>
          {(shown) => (
            <Suspense>
              <LiveBackdrop name={shown().name} show={shown().show} />
            </Suspense>
          )}
        </Show>
      </div>
      {/* Before the workspace when on top, so reading and Tab order match what is seen. */}
      <Show when={statusPlace() === "top"}>
        <StatusBar />
      </Show>
      <Suspense fallback={<div data-part="shell" aria-label="Workspace" aria-busy="true" />}>
        <Workspace />
      </Suspense>
      <Show when={arrangeOpen()}>
        <Suspense>
          <Arrange />
        </Suspense>
      </Show>
      <Show when={libraryOpen()}>
        <Suspense>
          <LibraryDrawer />
        </Suspense>
      </Show>
      <Show when={statusPlace() !== "top"}>
        <StatusBar />
      </Show>
      <Show when={settingsOpen()}>
        <Suspense>
          <Settings />
        </Suspense>
      </Show>
      <ContextMenu />
      <CommandPalette />
      <Suspense>
        <ConstructorPicker />
      </Suspense>
      <Show when={insertViewOpen()}>
        <Suspense>
          <InsertViewDialog />
        </Suspense>
      </Show>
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
      <Show when={conceptCardRequest()}>
        <Suspense>
          <ConceptCardDialog />
        </Suspense>
      </Show>
      <Show when={coverageRequest()}>
        <Suspense>
          <CoverageDialog />
        </Suspense>
      </Show>
      <Show when={newConceptRequest()}>
        <Suspense>
          <NewConceptDialog />
        </Suspense>
      </Show>
      <Show when={folderDialogFor()}>
        {(path) => (
          <Suspense>
            <FolderDialog path={path()} />
          </Suspense>
        )}
      </Show>
      <Show when={lookPanelFor()}>
        {(styled) => (
          <Suspense>
            <LookPanel styled={styled()} />
          </Suspense>
        )}
      </Show>
      {/* It sits where the style panel does, so a style panel opened over it takes the place. */}
      <Show when={themeEditorOpen() && !lookPanelFor()}>
        <Suspense>
          <ThemeEditor />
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
