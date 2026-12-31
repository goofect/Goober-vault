import { createDockview, type DockviewApi, type DockviewTheme, type SerializedDockview } from "dockview";
import { createEffect, createMemo, createSignal, For, on, onCleanup, onMount, Show, type Component } from "solid-js";
import { Dynamic } from "solid-js/web";
import { host, type LayoutDock, type LayoutNode, type LayoutPanelEntry } from "../../host";
import { state } from "../../state/vault";
import { acceptsPanelDrop, createPanelGroupDragGhost, draggedPanelId } from "./workspaceDnd";
import { runWorkspaceTransition, skipWorkspaceTransition } from "./workspaceTransition";
import { frameTask } from "./frameTask";
import { installSplitKeyboardResize } from "./splitKeyboardResize";
import { ChevronDownIcon, ChevronLeftIcon, ChevronRightIcon, ChevronUpIcon, FileIcon, FilesIcon, FolderIcon, FolderOpenIcon, ImageIcon, NewFolderIcon, NewNoteIcon, NoteIcon, SearchIcon, TagIcon, TrashIcon } from "../icons";
import { reopenPanels } from "./panelsOnScreen";
import { nameTabs } from "./tabHooks";

const theme: DockviewTheme = { name: "workspace", className: "workspace-theme", gap: 0, dndTabIndicator: "line" };
const dockIcons: Record<string, Component<{ class?: string }>> = {
  file: FileIcon,
  files: FilesIcon,
  folder: FolderIcon,
  "folder-open": FolderOpenIcon,
  image: ImageIcon,
  "new-folder": NewFolderIcon,
  "new-note": NewNoteIcon,
  note: NoteIcon,
  search: SearchIcon,
  tag: TagIcon,
  trash: TrashIcon,
};

/** The arrow on the fold button: towards the window's edge to fold, away from it to open. */
function foldIcon(side: LayoutDock["side"], folded: boolean) {
  const [toEdge, fromEdge] = {
    left: [ChevronLeftIcon, ChevronRightIcon],
    right: [ChevronRightIcon, ChevronLeftIcon],
    top: [ChevronUpIcon, ChevronDownIcon],
    bottom: [ChevronDownIcon, ChevronUpIcon],
  }[side];
  return folded ? fromEdge : toEdge;
}

function runDockControlAction(event: MouseEvent, update: () => void) {
  if (event.detail === 0) {
    skipWorkspaceTransition();
    update();
  } else runWorkspaceTransition(update);
}

function DockIcon(props: { name: string; label: string }) {
  const Icon = dockIcons[props.name];
  return Icon
    ? <Icon class="icon" aria-hidden="true" />
    : <span aria-hidden="true">{props.label}</span>;
}

type PanelChoice = { id: string; name: string; icon: string; badgeView: string | null };
type ComponentFactory = Parameters<typeof createDockview>[1]["createComponent"];

export interface DockAreaProps {
  dock: LayoutDock;
  layout: SerializedDockview;
  folded: boolean;
  /** Another area fills the window for now. */
  away?: boolean;
  size: number;
  maximumSize?: number;
  workspaceWidth: number;
  workspaceHeight: number;
  createComponent: ComponentFactory;
  onApi: (dockId: string, api: DockviewApi | null) => void;
  onFoldChange: (dockId: string, folded: boolean) => void;
  onSizeChange: (dockId: string, size: number) => void;
  onActivePanel: (dockId: string, groupId: string, panelId: string) => void;
  onDropPanel: (panelId: string, dockId: string, groupId: string) => void;
  onChanged: (
    dockId: string,
    api: DockviewApi,
    cause: "resize" | "move",
    movedPanel?: { id: string; name: string; groupId: string },
  ) => void;
  onDiagnostic: (message: string) => void;
}

function asRecord(value: unknown): Record<string, unknown> | null {
  return value !== null && typeof value === "object" && !Array.isArray(value)
    ? value as Record<string, unknown>
    : null;
}

function choices(node: LayoutNode): PanelChoice[] {
  if (node.node_type === "split") return node.children.flatMap((child) => choices(child.node));
  if (node.node_type === "placeholder") {
    return node.id ? [{ id: node.id, name: node.type_name ?? "Unavailable panel", icon: "", badgeView: null }] : [];
  }
  return node.panels.map((entry) => panelChoice(entry)).filter((entry): entry is PanelChoice => entry !== null);
}

function panelChoice(entry: LayoutPanelEntry): PanelChoice | null {
  if (entry.kind === "placeholder") {
    return entry.id ? { id: entry.id, name: entry.name ?? "Unavailable panel", icon: "", badgeView: null } : null;
  }
  const raw = asRecord(entry.raw);
  const badge = asRecord(raw?.badge);
  return {
    id: entry.id,
    name: entry.name,
    icon: typeof raw?.icon === "string" ? raw.icon : "",
    badgeView: typeof badge?.view === "string" ? badge.view : null,
  };
}

function DockBadge(props: { viewId: string }) {
  const [count, setCount] = createSignal<number | null>(null);
  let sequence = 0;
  // Counted again after each index pass. The core reads the view from disk.
  createEffect(on(() => state.indexVersion, () => {
    const current = ++sequence;
    void host.savedViewRun({
      id: props.viewId,
      focused_note: null,
      cursor: null,
      page_size: 1,
    }).then((result) => {
      if (current === sequence) setCount(result.total ?? result.page.rows.length);
    }).catch(() => {
      if (current === sequence) setCount(null);
    });
  }));
  onCleanup(() => { sequence += 1; });
  return <span data-part="dock-badge" aria-label={count() === null ? "Count unavailable" : `${count()} rows`}>
    {count() === null ? "–" : count()}
  </span>;
}

function firstGroupId(node: unknown): string | null {
  const value = asRecord(node);
  if (!value) return null;
  if (value.type === "leaf") {
    const data = asRecord(value.data);
    return typeof data?.id === "string" && Array.isArray(data.views) && data.views.length > 0 ? data.id : null;
  }
  if (value.type === "branch" && Array.isArray(value.data)) {
    for (const child of value.data) {
      const group = firstGroupId(child);
      if (group) return group;
    }
  }
  return null;
}

function resizedSize(props: DockAreaProps, event: PointerEvent, start: { coordinate: number; size: number }): number {
  const horizontal = props.dock.side === "left" || props.dock.side === "right";
  const delta = horizontal ? event.clientX - start.coordinate : event.clientY - start.coordinate;
  const inward = props.dock.side === "right" || props.dock.side === "bottom" ? -delta : delta;
  const extent = horizontal ? props.workspaceWidth : props.workspaceHeight;
  return Math.max(0.05, Math.min(props.maximumSize ?? 0.5, start.size + inward / Math.max(1, extent)));
}

export function DockArea(props: DockAreaProps) {
  let hostElement!: HTMLDivElement;
  const [api, setApi] = createSignal<DockviewApi>();
  const [dragOver, setDragOver] = createSignal(false);
  const activePanelsByGroup = new Map<string, string>();
  const activePanelRevisionsByGroup = new Map<string, number>();
  const nextActivePanelRevision = (groupId: string) => {
    const revision = (activePanelRevisionsByGroup.get(groupId) ?? 0) + 1;
    activePanelRevisionsByGroup.set(groupId, revision);
    return revision;
  };
  const invalidateActivePanelTransitions = () => {
    for (const [groupId, revision] of activePanelRevisionsByGroup) {
      activePanelRevisionsByGroup.set(groupId, revision + 1);
    }
  };
  const rememberActivePanels = (dock: DockviewApi) => {
    invalidateActivePanelTransitions();
    activePanelsByGroup.clear();
    for (const panel of dock.panels) {
      const activePanel = panel.group.activePanel;
      if (activePanel) activePanelsByGroup.set(panel.group.id, activePanel.id);
    }
  };
  const items = createMemo(() => choices(props.dock.root));
  let lastLayout: SerializedDockview | null = null;
  // Applying a layout moves the panels it keeps; only a person's moves are reported.
  let applying = false;

  onMount(() => {
    const dock = createDockview(hostElement, {
      proportionalLayout: true,
      theme,
      createComponent: props.createComponent,
      createGroupDragGhostComponent: createPanelGroupDragGhost,
    });
    const detachSplitKeyboardResize = installSplitKeyboardResize(
      hostElement,
      () => props.onChanged(props.dock.id, dock, "resize"),
    );
    let laidOutWidth = -1;
    let laidOutHeight = -1;
    const resize = () => {
      const width = hostElement.clientWidth;
      const height = hostElement.clientHeight;
      if (width <= 0 || height <= 0) {
        laidOutWidth = -1;
        laidOutHeight = -1;
        return;
      }
      if (width === laidOutWidth && height === laidOutHeight) return;
      laidOutWidth = width;
      laidOutHeight = height;
      dock.layout(width, height);
    };
    // Scheduled, not run in the callback: laying out the dock resizes what the observer watches.
    const resizeFrame = frameTask(resize);
    const observer = new ResizeObserver(resizeFrame.schedule);
    observer.observe(hostElement);
    const moveListener = dock.onDidMovePanel(({ panel, to }) => {
      if (!applying) props.onChanged(props.dock.id, dock, "move", {
        id: panel.id,
        name: panel.title ?? panel.id,
        groupId: to.id,
      });
    });
    const layoutListener = dock.onDidLayoutChange((event) => {
      nameTabs(hostElement);
      if (event.reasons.has("geometry")) props.onChanged(props.dock.id, dock, "resize");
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
    hostElement.addEventListener("keydown", onTabKeyDown, true);
    hostElement.addEventListener("click", onTabClick, true);
    window.addEventListener("keyup", onTabKeyUp, true);
    window.addEventListener("blur", clearKeyboardTabSelection);
    // Dockview reports a change made inside a person's pick as theirs too (the list of hidden
    // tabs picks that way), so the changes made here come back and must not count as new picks.
    let switching = false;
    const show = (target: { api: { setActive(): void } }) => {
      switching = true;
      try { target.api.setActive(); } finally { switching = false; }
    };
    const activeListener = dock.onDidActivePanelChange(({ panel, origin }) => {
      if (!panel || switching) return;
      const groupId = panel.group.id;
      const previousPanelId = activePanelsByGroup.get(groupId);
      if (origin !== "user") {
        activePanelsByGroup.set(groupId, panel.id);
        return;
      }
      const update = (activePanel = panel) => props.onActivePanel(props.dock.id, activePanel.group.id, activePanel.id);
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
    setApi(dock);
    props.onApi(props.dock.id, dock);
    onCleanup(() => {
      detachSplitKeyboardResize();
      observer.disconnect();
      resizeFrame.cancel();
      moveListener.dispose();
      layoutListener.dispose();
      activeListener.dispose();
      hostElement.removeEventListener("keydown", onTabKeyDown, true);
      hostElement.removeEventListener("click", onTabClick, true);
      window.removeEventListener("keyup", onTabKeyUp, true);
      window.removeEventListener("blur", clearKeyboardTabSelection);
      props.onApi(props.dock.id, null);
      dock.dispose();
    });
  });

  createEffect(() => {
    const dock = api();
    const layout = props.layout;
    if (!dock || layout === lastLayout) return;
    try {
      activePanelsByGroup.clear();
      applying = true;
      dock.fromJSON(layout, { reuseExistingPanels: true });
      rememberActivePanels(dock);
      lastLayout = layout;
      requestAnimationFrame(() => {
        if (hostElement.clientWidth > 0 && hostElement.clientHeight > 0) {
          dock.layout(hostElement.clientWidth, hostElement.clientHeight);
        }
      });
    } catch (error) {
      props.onDiagnostic(`Dock '${props.dock.id}' could not be restored: ${String(error)}`);
    } finally {
      applying = false;
    }
  });

  const focusPanel = (panelId: string, event: MouseEvent) => {
    const selectedPanel = api()?.getPanel(panelId);
    if (!selectedPanel) {
      // The strip still names a panel that was closed.
      if (props.folded) props.onFoldChange(props.dock.id, false);
      reopenPanels();
      return;
    }
    const groupId = selectedPanel.group.id;
    const revision = nextActivePanelRevision(groupId);
    const activatePanel = () => {
      const active = api()?.getPanel(panelId);
      if (!active) return;
      if (event.detail !== 0 && activePanelRevisionsByGroup.get(groupId) !== revision) return;
      if (props.folded) props.onFoldChange(props.dock.id, false);
      active.api.setActive();
      activePanelsByGroup.set(active.group.id, active.id);
      props.onActivePanel(props.dock.id, active.group.id, active.id);
    };
    if (props.folded || selectedPanel.group.activePanel?.id !== selectedPanel.id) {
      runDockControlAction(event, activatePanel);
    } else {
      if (event.detail === 0) skipWorkspaceTransition();
      activatePanel();
    }
  };

  const startResize = (event: PointerEvent & { currentTarget: HTMLDivElement }) => {
    event.preventDefault();
    const coordinate = props.dock.side === "left" || props.dock.side === "right" ? event.clientX : event.clientY;
    const start = { coordinate, size: props.size };
    const target = event.currentTarget;
    target.setPointerCapture(event.pointerId);
    const move = (next: PointerEvent) => props.onSizeChange(props.dock.id, resizedSize(props, next, start));
    const end = () => {
      target.removeEventListener("pointermove", move);
      target.removeEventListener("pointerup", end);
      target.removeEventListener("pointercancel", end);
    };
    target.addEventListener("pointermove", move);
    target.addEventListener("pointerup", end);
    target.addEventListener("pointercancel", end);
  };

  const onResizeKey = (event: KeyboardEvent) => {
    if (!["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown"].includes(event.key)) return;
    const horizontal = props.dock.side === "left" || props.dock.side === "right";
    const inwardKey = props.dock.side === "left" ? "ArrowRight"
      : props.dock.side === "right" ? "ArrowLeft"
      : props.dock.side === "top" ? "ArrowDown" : "ArrowUp";
    if ((horizontal && !["ArrowLeft", "ArrowRight"].includes(event.key)) || (!horizontal && !["ArrowUp", "ArrowDown"].includes(event.key))) return;
    event.preventDefault();
    const extent = horizontal ? props.workspaceWidth : props.workspaceHeight;
    const stepPixels = Number.parseFloat(getComputedStyle(document.documentElement).getPropertyValue("--dock-resize-step"));
    if (!Number.isFinite(stepPixels) || stepPixels <= 0) return;
    const step = stepPixels / Math.max(1, extent);
    props.onSizeChange(props.dock.id, Math.max(0.05, Math.min(props.maximumSize ?? 0.5, props.size + (event.key === inwardKey ? step : -step))));
  };

  return (
    <section
      data-part="dock"
      data-side={props.dock.side}
      data-folded={props.folded ? "" : undefined}
      data-strip={props.dock.strip}
      data-drag-over={dragOver() ? "" : undefined}
      role="region"
      aria-label={`Dock ${props.dock.id}`}
      data-dock-id={props.dock.id}
      inert={props.away}
      onDragOver={(event) => {
        const transfer = event.dataTransfer;
        if (!acceptsPanelDrop(event) || !transfer) return;
        event.preventDefault();
        transfer.dropEffect = "move";
        setDragOver(true);
      }}
      onDragLeave={(event) => {
        if (!event.currentTarget.contains(event.relatedTarget as Node | null)) setDragOver(false);
      }}
      onDrop={(event) => {
        setDragOver(false);
        const panelId = draggedPanelId(event);
        const groupId = firstGroupId(props.layout.grid.root);
        if (!panelId || !groupId) return;
        event.preventDefault();
        props.onDropPanel(panelId, props.dock.id, groupId);
      }}
    >
      <div data-part="dock-strip" role="toolbar" aria-label={`Panels in dock ${props.dock.id}`}>
        <Show when={props.dock.strip === "always" || props.folded}>
          <For each={items()}>{(item) => (
            <button type="button" data-part="dock-strip-item" aria-label={item.name} title={item.name} onClick={(event) => focusPanel(item.id, event)}>
              <DockIcon name={item.icon} label={item.name} />
              <Show when={item.badgeView}><DockBadge viewId={item.badgeView!} /></Show>
            </button>
          )}</For>
        </Show>
      </div>
      <div data-part="dock-viewport" hidden={props.folded}>
        <div data-part="dock-root" ref={hostElement} />
      </div>
      <button
        type="button"
        data-part="dock-fold"
        aria-expanded={!props.folded}
        aria-label={`${props.folded ? "Open" : "Fold"} dock ${props.dock.id}`}
        title={`${props.folded ? "Open" : "Fold"} dock ${props.dock.id}`}
        onClick={(event) => {
          runDockControlAction(event, () => {
            props.onFoldChange(props.dock.id, !props.folded);
          });
        }}
      >
        <Dynamic component={foldIcon(props.dock.side, props.folded)} class="icon" aria-hidden="true" />
      </button>
      <div
        data-part="dock-sash"
        role="separator"
        tabindex="0"
        aria-label={`Resize dock ${props.dock.id}`}
        aria-orientation={props.dock.side === "left" || props.dock.side === "right" ? "vertical" : "horizontal"}
        aria-valuemin={5}
        aria-valuemax={Math.round((props.maximumSize ?? 0.5) * 100)}
        aria-valuenow={Math.round(props.size * 100)}
        onPointerDown={startResize}
        onKeyDown={onResizeKey}
      />
    </section>
  );
}
