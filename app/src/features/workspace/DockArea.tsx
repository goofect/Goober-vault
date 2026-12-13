import { createDockview, type DockviewApi, type DockviewTheme, type SerializedDockview } from "dockview";
import { createEffect, createMemo, createSignal, For, on, onCleanup, onMount, Show, type Component } from "solid-js";
import { host, type LayoutDock, type LayoutNode, type LayoutPanelEntry } from "../../host";
import { state } from "../../state/vault";
import { acceptsPanelDrop, createPanelGroupDragGhost, draggedPanelId } from "./workspaceDnd";
import { runWorkspaceTransition } from "./workspaceTransition";
import { installSplitKeyboardResize } from "./splitKeyboardResize";
import { FileIcon, FilesIcon, FolderIcon, FolderOpenIcon, ImageIcon, NewFolderIcon, NewNoteIcon, NoteIcon, SearchIcon, TagIcon, TrashIcon } from "../icons";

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

function DockIcon(props: { name: string; label: string }) {
  const Icon = dockIcons[props.name];
  return Icon
    ? <Icon class="icon" aria-hidden="true" />
    : <span aria-hidden="true">{props.label.slice(0, 1).toLocaleUpperCase()}</span>;
}

type PanelChoice = { id: string; name: string; icon: string; badgeView: string | null };
type ComponentFactory = Parameters<typeof createDockview>[1]["createComponent"];

export interface DockAreaProps {
  dock: LayoutDock;
  layout: SerializedDockview;
  folded: boolean;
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
  return <span class="workspace-dock-badge" aria-label={count() === null ? "Count unavailable" : `${count()} rows`}>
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
  const items = createMemo(() => choices(props.dock.root));
  let lastLayout: SerializedDockview | null = null;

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
    const resize = () => {
      if (hostElement.clientWidth > 0 && hostElement.clientHeight > 0) {
        dock.layout(hostElement.clientWidth, hostElement.clientHeight);
      }
    };
    const observer = new ResizeObserver(resize);
    observer.observe(hostElement);
    const moveListener = dock.onDidMovePanel(({ panel, to }) => props.onChanged(props.dock.id, dock, "move", {
      id: panel.id,
      name: panel.title ?? panel.id,
      groupId: to.id,
    }));
    const layoutListener = dock.onDidLayoutChange((event) => {
      if (event.reasons.has("geometry")) props.onChanged(props.dock.id, dock, "resize");
    });
    const activeListener = dock.onDidActivePanelChange(({ panel, origin }) => {
      if (panel && origin === "user") props.onActivePanel(props.dock.id, panel.group.id, panel.id);
    });
    setApi(dock);
    props.onApi(props.dock.id, dock);
    onCleanup(() => {
      detachSplitKeyboardResize();
      observer.disconnect();
      moveListener.dispose();
      layoutListener.dispose();
      activeListener.dispose();
      props.onApi(props.dock.id, null);
      dock.dispose();
    });
  });

  createEffect(() => {
    const dock = api();
    const layout = props.layout;
    if (!dock || layout === lastLayout) return;
    try {
      dock.fromJSON(layout, { reuseExistingPanels: true });
      lastLayout = layout;
      requestAnimationFrame(() => {
        if (hostElement.clientWidth > 0 && hostElement.clientHeight > 0) {
          dock.layout(hostElement.clientWidth, hostElement.clientHeight);
        }
      });
    } catch (error) {
      props.onDiagnostic(`Dock '${props.dock.id}' could not be restored: ${String(error)}`);
    }
  });

  const focusPanel = (panelId: string) => {
    const panel = api()?.getPanel(panelId);
    if (!panel) return;
    if (props.folded) {
      runWorkspaceTransition(() => props.onFoldChange(props.dock.id, false));
    }
    requestAnimationFrame(() => {
      const active = api()?.getPanel(panelId);
      if (!active) return;
      active.api.setActive();
      props.onActivePanel(props.dock.id, active.group.id, active.id);
    });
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
      class={`workspace-dock workspace-dock-${props.dock.side}`}
      classList={{ "workspace-dock-folded": props.folded, "workspace-dock-strip-always": props.dock.strip === "always", "workspace-dock-drag-over": dragOver() }}
      role="region"
      aria-label={`Dock ${props.dock.id}`}
      data-dock-id={props.dock.id}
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
      <div class="workspace-dock-strip" role="toolbar" aria-label={`Panels in dock ${props.dock.id}`}>
        <Show when={props.dock.strip === "always" || props.folded}>
          <For each={items()}>{(item) => (
            <button type="button" class="workspace-dock-strip-item" aria-label={item.name} title={item.name} onClick={() => focusPanel(item.id)}>
              <DockIcon name={item.icon} label={item.name} />
              <Show when={item.badgeView}><DockBadge viewId={item.badgeView!} /></Show>
            </button>
          )}</For>
        </Show>
      </div>
      <button
        type="button"
        class="workspace-dock-fold"
        aria-expanded={!props.folded}
        aria-label={`${props.folded ? "Unfold" : "Fold"} dock ${props.dock.id}`}
        onClick={() => runWorkspaceTransition(() => props.onFoldChange(props.dock.id, !props.folded))}
      >{props.folded ? "Open" : "Fold"}</button>
      <div class="workspace-dock-viewport" hidden={props.folded}>
        <div class="workspace-dock-root" ref={hostElement} />
      </div>
      <div
        class="workspace-dock-sash"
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
