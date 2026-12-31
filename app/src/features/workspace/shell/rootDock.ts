import { createDockview, type DockviewApi, type DockviewTheme } from "dockview";
import { onCleanup, untrack, type Accessor, type Setter } from "solid-js";
import { setState, state } from "../../../state/vault";
import { setFilledSpace } from "../filledSpace";
import { frameTask } from "../frameTask";
import { layoutMoveTargets } from "../layoutMovement";
import { installSplitKeyboardResize } from "../splitKeyboardResize";
import { nameTabs } from "../tabHooks";
import { createPanelGroupDragGhost } from "../workspaceDnd";
import { attachWorkspaceTransitionRoot, runWorkspaceTransition, skipWorkspaceTransition } from "../workspaceTransition";
import type { ActivePanels } from "./activePanels";
import type { Applied } from "./applied";
import type { SpaceCommands } from "./commands";
import { NOTE_COMPONENT, NOTE_PANEL } from "./constants";
import type { Docks } from "./docks";
import type { LayoutWrites } from "./layoutWrites";
import type { PanelMoves } from "./moves";
import type { SavedState } from "./savedState";
import type { Spaces } from "./spaces";
import { hasDeclaredTabPanel } from "./tabs";

const theme: DockviewTheme = {
  name: "workspace",
  className: "workspace-theme",
  gap: 0,
  dndTabIndicator: "line",
};

/** Creates the main area's dock with the listeners of the whole shell. Call it from `onMount`. */
export function mountRootDock(shell: HTMLDivElement, root: HTMLDivElement, deps: {
  saved: SavedState;
  spaces: Spaces;
  docks: Docks;
  moves: PanelMoves;
  writes: LayoutWrites;
  commands: SpaceCommands;
  panels: ActivePanels;
  applied: Applied;
  fallbackProtected: () => boolean;
  setApi: Setter<DockviewApi | undefined>;
  shellDimensions: Accessor<{ width: number; height: number }>;
  setShellDimensions: Setter<{ width: number; height: number }>;
  setWorkspaceSized: Setter<boolean>;
}) {
  const { applied, fallbackProtected, setApi, shellDimensions, setShellDimensions, setWorkspaceSized } = deps;
  const { recordActiveTab, persisted, setSplitWeightsByLayout, setDockSizesByLayout, setFoldedSpacesByLayout, setKeptSizesByLayout } = deps.saved;
  const { areaSizes, registerAreaApi } = deps.spaces;
  const { isDockFolded, setDockFolded } = deps.docks;
  const { createComponentFor } = deps.moves;
  const { cancelLayoutWrite, scheduleLayoutWrite } = deps.writes;
  const { showProblems, onShowPanel, onPanelsClosed, onReopen, onFill, onFold, onSide } = deps.commands;
  const { activePanelsByGroup, activePanelRevisionsByGroup, nextActivePanelRevision, rememberActivePanels } = deps.panels;

  const detachTransitionRoot = attachWorkspaceTransitionRoot(shell);
  const onToggleDock = (event: Event) => {
    const detail = (event as CustomEvent<{ layoutId?: string; dockId?: string }>).detail;
    const layoutId = detail?.layoutId;
    const dockId = detail?.dockId;
    if (!layoutId || !dockId || state.activeLayoutId !== layoutId) return;
    const document = state.layoutRegistry?.layouts.find((layout) => layout.spec.id === layoutId);
    if (!document?.spec.docks.some((dock) => dock.id === dockId)) return;
    skipWorkspaceTransition();
    setDockFolded(layoutId, dockId, !isDockFolded(layoutId, dockId));
  };
  const onForgetSizes = (event: Event) => {
    const layoutId = (event as CustomEvent<{ layoutId?: string }>).detail?.layoutId;
    if (!layoutId) return;
    cancelLayoutWrite();
    const without = <T,>(current: Record<string, T>) => {
      if (!(layoutId in current)) return current;
      const { [layoutId]: _gone, ...rest } = current;
      return rest;
    };
    setSplitWeightsByLayout(without);
    setDockSizesByLayout(without);
    // A space is named by where it is, so a redrawn layout could fold another one.
    setFoldedSpacesByLayout(without);
    setKeptSizesByLayout(without);
  };
  window.addEventListener("workspace:toggle-dock", onToggleDock);
  window.addEventListener("workspace:forget-sizes", onForgetSizes);
  window.addEventListener("problems:show", showProblems);
  window.addEventListener("panel:show", onShowPanel);
  window.addEventListener("panel:closed", onPanelsClosed);
  window.addEventListener("panel:reopen", onReopen);
  window.addEventListener("workspace:fill", onFill);
  window.addEventListener("workspace:fold", onFold);
  window.addEventListener("workspace:side", onSide);
  const dock = createDockview(root, {
    proportionalLayout: true,
    theme,
    createComponent: createComponentFor("root"),
    createGroupDragGhostComponent: createPanelGroupDragGhost,
  });
  const detachSplitKeyboardResize = installSplitKeyboardResize(root, () => scheduleLayoutWrite(dock));
  registerAreaApi("root", dock);
  dock.addPanel({
    id: NOTE_PANEL,
    component: NOTE_COMPONENT,
    title: "Note",
    params: { followFocus: false },
  });
  rememberActivePanels(dock);
  applied.fallback = dock.toJSON();

  let initialized = false;
  let appliedWidth = -1;
  let appliedHeight = -1;
  const applyInitialSize = () => {
    const width = root.clientWidth;
    const height = root.clientHeight;
    const shellWidth = Math.max(shell.clientWidth, width);
    const shellHeight = Math.max(shell.clientHeight, height);
    const shellSize = untrack(shellDimensions);
    if (shellSize.width !== shellWidth || shellSize.height !== shellHeight) {
      setShellDimensions({ width: shellWidth, height: shellHeight });
    }
    if (width <= 0 || height <= 0) {
      appliedWidth = -1;
      appliedHeight = -1;
      return;
    }
    if (initialized && width === appliedWidth && height === appliedHeight) return;
    appliedWidth = width;
    appliedHeight = height;
    (areaSizes.get("root") ?? dock).layout(width, height);
    if (initialized) return;
    initialized = true;
    applied.fallback = dock.toJSON();
    setWorkspaceSized(true);
  };
  // The callback only schedules: laying out the dock inside it resizes what it observes.
  const resizeFrame = frameTask(applyInitialSize);
  const resizeObserver = new ResizeObserver(resizeFrame.schedule);
  resizeObserver.observe(root);
  applyInitialSize();

  const updateWidth = (event: { reasons: ReadonlySet<string> }) => {
    nameTabs(root);
    if (!event.reasons.has("geometry")) return;
    if (state.activeLayoutId === null) return;
    scheduleLayoutWrite(dock);
  };
  const layoutListener = dock.onDidLayoutChange(updateWidth);
  const panelMoveListener = dock.onDidMovePanel(({ panel, to }) => {
    if (state.activeLayoutId !== null) {
      const document = state.layoutRegistry?.layouts.find((layout) => layout.spec.id === state.activeLayoutId);
      const targetLabel = document && layoutMoveTargets(document, panel.id)
        .find((target) => target.areaId === "root" && target.groupId === to.id)?.label;
      setState("notice", targetLabel
        ? `Moved ${panel.title ?? panel.id} to ${targetLabel}.`
        : `Moved ${panel.title ?? panel.id}.`);
      scheduleLayoutWrite(dock, "move");
    }
  });
  let keyboardTabSelection = false;
  const onTabKeyDown = (event: KeyboardEvent) => {
    if (!(event.target instanceof Element)) return;
    const tab = event.target.closest<HTMLElement>(".dv-tab");
    if (!tab) return;
    keyboardTabSelection = true;
    if (event.key !== "Enter" && event.key !== " ") return;
    const panelId = tab.dataset.tabPanelId;
    const panel = panelId ? dock.getPanel(panelId) : undefined;
    if (!panel) return;
    nextActivePanelRevision(panel.group.id);
    skipWorkspaceTransition();
  };
  const onTabClick = (event: MouseEvent) => {
    if (event.detail !== 0 || !(event.target instanceof Element) || !event.target.closest(".dv-tab")) return;
    keyboardTabSelection = true;
    queueMicrotask(() => { keyboardTabSelection = false; });
  };
  const clearKeyboardTabSelection = () => { keyboardTabSelection = false; };
  const onTabKeyUp = () => { queueMicrotask(clearKeyboardTabSelection); };
  root.addEventListener("keydown", onTabKeyDown, true);
  root.addEventListener("click", onTabClick, true);
  window.addEventListener("keyup", onTabKeyUp, true);
  window.addEventListener("blur", clearKeyboardTabSelection);
  // Dockview reports a change made inside a person's pick as theirs too (the list of hidden
  // tabs picks that way), so the changes made here come back and must not count as new picks.
  let switching = false;
  const show = (target: { api: { setActive(): void } }) => {
    switching = true;
    try { target.api.setActive(); } finally { switching = false; }
  };
  const activePanelListener = dock.onDidActivePanelChange(({ panel, origin }) => {
    if (!panel || switching) return;
    const groupId = panel.group.id;
    const previousPanelId = activePanelsByGroup.get(groupId);
    if (origin !== "user") {
      activePanelsByGroup.set(groupId, panel.id);
      return;
    }
    const update = (activePanel = panel) => {
      const layoutId = state.activeLayoutId;
      if (!layoutId) return;
      const currentDocument = state.layoutRegistry?.layouts.find((layout) => layout.spec.id === layoutId);
      if (persisted.signature !== null
        && currentDocument
        && hasDeclaredTabPanel(currentDocument.spec.root, activePanel.group.id, activePanel.id)) {
        recordActiveTab(layoutId, activePanel.group.id, activePanel.id);
      }
    };
    if (keyboardTabSelection) {
      nextActivePanelRevision(groupId);
      activePanelsByGroup.set(groupId, panel.id);
      skipWorkspaceTransition();
      update();
      return;
    }
    const previousPanel = previousPanelId ? dock.getPanel(previousPanelId) : undefined;
    if (!previousPanel || previousPanel.group.id !== groupId || previousPanel.id === panel.id) {
      nextActivePanelRevision(groupId);
      activePanelsByGroup.set(groupId, panel.id);
      update();
      return;
    }
    const revision = nextActivePanelRevision(groupId);
    show(previousPanel);
    runWorkspaceTransition(() => {
      if (activePanelRevisionsByGroup.get(groupId) !== revision) return;
      const activePanel = dock.getPanel(panel.id);
      if (!activePanel || activePanel.group.id !== groupId) return;
      show(activePanel);
      activePanelsByGroup.set(groupId, activePanel.id);
      update(activePanel);
    });
  });
  // Dockview closes a focused tab on Delete, and the fallback cannot reopen a panel.
  const onTabCloseKey = (event: KeyboardEvent) => {
    if (!fallbackProtected() || (event.key !== "Delete" && event.key !== "Backspace")) return;
    if (!(event.target instanceof Element) || !event.target.closest(".dv-tab")) return;
    event.preventDefault();
    event.stopPropagation();
  };
  shell.addEventListener("keydown", onTabCloseKey, true);
  setApi(dock);

  onCleanup(() => {
    detachTransitionRoot();
    detachSplitKeyboardResize();
    window.removeEventListener("workspace:toggle-dock", onToggleDock);
    window.removeEventListener("workspace:forget-sizes", onForgetSizes);
    window.removeEventListener("problems:show", showProblems);
    window.removeEventListener("panel:show", onShowPanel);
    window.removeEventListener("panel:closed", onPanelsClosed);
    window.removeEventListener("panel:reopen", onReopen);
    window.removeEventListener("workspace:fill", onFill);
    window.removeEventListener("workspace:fold", onFold);
    window.removeEventListener("workspace:side", onSide);
    setFilledSpace(null);
    cancelLayoutWrite();
    registerAreaApi("root", null);
    root.removeEventListener("keydown", onTabKeyDown, true);
    root.removeEventListener("click", onTabClick, true);
    window.removeEventListener("keyup", onTabKeyUp, true);
    window.removeEventListener("blur", clearKeyboardTabSelection);
    shell.removeEventListener("keydown", onTabCloseKey, true);
    resizeObserver.disconnect();
    resizeFrame.cancel();
    layoutListener.dispose();
    panelMoveListener.dispose();
    activePanelListener.dispose();
    dock.dispose();
  });
}
