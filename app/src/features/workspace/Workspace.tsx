import { createDockview, type DockviewApi, type DockviewTheme, type SerializedDockview } from "dockview";
import { batch, createEffect, createSignal, onCleanup, onMount, Show, untrack } from "solid-js";
import { render } from "solid-js/web";
import "../../styles/workspace-vendor.css";
import { errorText, host } from "../../host";
import type { LayoutNode } from "../../host";
import { setState, state } from "../../state/vault";
import { restoreSidebarState, Sidebar, sidebarHidden, sidebarWidth, storeSidebarWidth, SIDEBAR_MAX_WIDTH, SIDEBAR_MIN_WIDTH } from "../sidebar/Sidebar";
import { NoteView } from "../note-view/NoteView";
import { RecordPanel } from "../record/RecordPanel";
import { SavedViewPanel } from "../views/SavedViewPanel";
import { splitSizes } from "./splitWeights";
import { projectLayoutToDockview } from "./layoutProjection";
import { captureLayoutWeights } from "./layoutWeights";
import { attachWorkspaceTransitionRoot } from "./workspaceTransition";

const FILE_TREE_PANEL = "fallback-file-tree";
const NOTE_PANEL = "fallback-note";
const RECORD_PANEL = "fallback-record";
const FILE_TREE_COMPONENT = "file-tree";
const NOTE_COMPONENT = "note";
const RECORD_COMPONENT = "record";

function hasDeclaredTabPanel(node: LayoutNode, groupId: string, panelId: string): boolean {
  if (node.node_type === "tabs") {
    return node.id === groupId && node.panels.some((panel) => panel.entry_type === "panel" && panel.id === panelId);
  }
  return node.node_type === "split" && node.children.some((child) =>
    hasDeclaredTabPanel(child.node, groupId, panelId));
}

const theme: DockviewTheme = {
  name: "workspace",
  className: "workspace-theme",
  gap: 0,
  dndTabIndicator: "line",
};

function followsFocusedNote(params: Record<string, unknown> | undefined): boolean {
  if (!params || (!Object.hasOwn(params, "source") && !Object.hasOwn(params, "scope"))) return true;
  return params.source === "focus" && params.scope === "follows_focus";
}

function pinnedNoteId(scope: unknown): string | null {
  if (!scope || typeof scope !== "object" || Array.isArray(scope)) return null;
  const entries = Object.entries(scope);
  return entries.length === 1 && entries[0][0] === "pinned" && typeof entries[0][1] === "string"
    ? entries[0][1]
    : null;
}

/** A note or record panel pinned to one note: the catalog ID is resolved to its current
 *  path. Focus-following panels render NoteView and RecordPanel directly, which follow
 *  the focused note themselves. */
function PinnedNotePanel(props: { scope: unknown; kind: "note" | "record" }) {
  const [reference, setReference] = createSignal<{ path: string | null; reason: "pinned" | "invalid" }>({
    path: null,
    reason: "invalid",
  });
  let sequence = 0;

  createEffect(() => {
    const scope = props.scope;
    const vaultKey = state.vaultKey;
    const identityVersion = state.noteIdentityVersion;
    const current = ++sequence;
    const noteId = pinnedNoteId(scope);
    if (!noteId) {
      setReference({ path: null, reason: "invalid" });
      return;
    }
    setReference({ path: null, reason: "pinned" });
    void host.noteIdentityPath(noteId).then((path) => {
      if (
        current === sequence
        && state.vaultKey === vaultKey
        && state.noteIdentityVersion === identityVersion
      ) setReference({ path, reason: "pinned" });
    }).catch(() => {
      if (
        current === sequence
        && state.vaultKey === vaultKey
        && state.noteIdentityVersion === identityVersion
      ) setReference({ path: null, reason: "pinned" });
    });
  });

  return (
    <Show when={reference().path} fallback={
      <p role="status">
        {reference().reason === "pinned"
          ? "Pinned note unavailable. Relink this panel in the layout."
          : "This panel scope is invalid."}
      </p>
    }>
      {(path) => props.kind === "note"
        ? <NoteView path={path()} />
        : <RecordPanel path={path()} />}
    </Show>
  );
}

function panelContent(name: string) {
  const element = document.createElement("div");
  element.className = "workspace-panel-content";
  let dispose: (() => void) | undefined;
  return {
    element,
    init(options?: { params?: Record<string, unknown> }) {
      const params = options?.params;
      dispose = render(() => {
        if (name === FILE_TREE_COMPONENT) return <Sidebar />;
        if (name === NOTE_COMPONENT) {
          if (followsFocusedNote(params)) return <NoteView />;
          return params?.source === "focus" && pinnedNoteId(params.scope)
            ? <PinnedNotePanel scope={params.scope} kind="note" />
            : <p role="status">This note panel source or scope is invalid.</p>;
        }
        if (name === RECORD_COMPONENT) {
          if (followsFocusedNote(params)) return <RecordPanel />;
          return params?.source === "focus" && pinnedNoteId(params.scope)
            ? <PinnedNotePanel scope={params.scope} kind="record" />
            : <p role="status">This record panel source or scope is invalid.</p>;
        }
        if (name === "layout-placeholder") {
          const message = typeof params?.message === "string"
            ? params.message
            : "This layout entry cannot be displayed.";
          return (
            <section class="layout-placeholder" aria-label="Unavailable panel">
              <h2>Unavailable panel</h2>
              <p role="status">{message}</p>
            </section>
          );
        }
        if (name === "view") {
          const panel = params && typeof params === "object"
            ? params as { source?: unknown; scope?: unknown }
            : {};
          return <SavedViewPanel source={panel.source} scope={panel.scope} />;
        }
        return <p role="status">This panel is unavailable.</p>;
      }, element);
    },
    dispose() {
      dispose?.();
    },
  };
}

function sashAttributes(root: HTMLElement, width: number) {
  root.querySelectorAll<HTMLElement>(".dv-sash").forEach((sash) => {
    sash.tabIndex = 0;
    sash.setAttribute("role", "separator");
    sash.setAttribute("aria-orientation", "vertical");
    sash.setAttribute("aria-label", "Sidebar width");
    sash.setAttribute("aria-valuemin", String(SIDEBAR_MIN_WIDTH));
    sash.setAttribute("aria-valuemax", String(SIDEBAR_MAX_WIDTH));
    sash.setAttribute("aria-valuenow", String(Math.round(width)));
  });
}

function clearSidebarSashAttributes(root: HTMLElement) {
  root.querySelectorAll<HTMLElement>(".dv-sash").forEach((sash) => {
    if (sash.getAttribute("aria-label") !== "Sidebar width") return;
    sash.removeAttribute("aria-label");
    sash.removeAttribute("aria-orientation");
    sash.removeAttribute("aria-valuemin");
    sash.removeAttribute("aria-valuemax");
    sash.removeAttribute("aria-valuenow");
  });
}

function preferredWidth(availableWidth: number): number {
  const stored = sidebarWidth();
  const preferred = Number.isFinite(stored) ? stored : 280;
  const requested = Math.round(splitSizes([preferred, Math.max(0, availableWidth - preferred)], availableWidth)[0]);
  return clampWidth(requested, availableWidth);
}

function clampWidth(width: number, availableWidth: number): number {
  const maximum = Math.max(0, Math.min(SIDEBAR_MAX_WIDTH, availableWidth));
  const minimum = Math.min(SIDEBAR_MIN_WIDTH, maximum);
  return Math.min(maximum, Math.max(minimum, width));
}

function applyFallbackSidebar(root: HTMLElement, dock: DockviewApi, hidden: boolean) {
  if (root.clientWidth <= 0) return;
  const panel = dock.getPanel(FILE_TREE_PANEL);
  if (!panel) return;
  const group = panel.group.api;
  if (hidden) {
    group.setConstraints({ minimumWidth: 0, maximumWidth: 0 });
    group.setSize({ width: 0 });
    sashAttributes(root, 0);
  } else {
    group.setConstraints({ minimumWidth: SIDEBAR_MIN_WIDTH, maximumWidth: SIDEBAR_MAX_WIDTH });
    group.setSize({ width: preferredWidth(root.clientWidth) });
    sashAttributes(root, group.width);
  }
}

/** The code fallback workspace contains the file tree, open note, and record inspector. */
export function Workspace() {
  let root!: HTMLDivElement;
  const [api, setApi] = createSignal<DockviewApi>();
  const [preferencesLoaded, setPreferencesLoaded] = createSignal<string | null>(null);
  const [activeTabsByLayout, setActiveTabsByLayout] = createSignal<Record<string, Record<string, string>>>({});
  const [workspaceSized, setWorkspaceSized] = createSignal(false);
  let loadSequence = 0;
  let initialLayoutChoiceResolvedFor: string | null = null;
  let lastSavedSignature: string | null = null;
  let saveQueue: Promise<void> = Promise.resolve();
  let fallbackLayout: SerializedDockview | null = null;
  let appliedLayoutKey = "fallback";
  let appliedLayoutHash: string | null = null;
  let activeLayoutProjection: SerializedDockview | null = null;
  let layoutWriteTimer: ReturnType<typeof setTimeout> | undefined;
  let layoutWriteQueue: Promise<void> = Promise.resolve();

  const cancelLayoutWrite = () => {
    if (layoutWriteTimer !== undefined) clearTimeout(layoutWriteTimer);
    layoutWriteTimer = undefined;
  };

  const scheduleLayoutWrite = (dock: DockviewApi) => {
    cancelLayoutWrite();
    const layoutId = state.activeLayoutId;
    const vaultKey = state.vaultKey;
    if (!layoutId || !vaultKey || state.readOnly) return;

    layoutWriteTimer = setTimeout(() => {
      layoutWriteTimer = undefined;
      layoutWriteQueue = layoutWriteQueue.catch(() => undefined).then(async () => {
        if (state.vaultKey !== vaultKey || state.activeLayoutId !== layoutId || state.readOnly) return;
        const document = state.layoutRegistry?.layouts.find((layout) => layout.spec.id === layoutId);
        const expected = activeLayoutProjection;
        if (
          !document || document.read_only || !expected ||
          appliedLayoutKey !== `layout:${layoutId}` || document.hash !== appliedLayoutHash
        ) return;

        const capture = captureLayoutWeights(document, expected, dock.toJSON());
        if (!capture.ok) {
          setState("notice", capture.diagnostic.message);
          return;
        }
        if (!capture.changed) return;

        try {
          const saved = await host.layoutSave({
            id: document.spec.id,
            raw: capture.raw,
            expected_hash: document.hash,
          });
          if (state.vaultKey !== vaultKey || state.activeLayoutId !== layoutId) return;
          const current = state.layoutRegistry;
          const currentDocument = current?.layouts.find((layout) => layout.spec.id === layoutId);
          if (!current || !currentDocument || currentDocument.hash !== document.hash) return;
          appliedLayoutHash = saved.hash;
          setState("layoutRegistry", {
            ...current,
            layouts: current.layouts.map((layout) => layout.spec.id === layoutId ? saved : layout),
          });
        } catch (error: unknown) {
          if (state.vaultKey === vaultKey && state.activeLayoutId === layoutId) {
            setState("notice", `The layout changed before its resized weights could be saved: ${errorText(error)}`);
          }
        }
      });
    }, 220);
  };

  createEffect(() => {
    const vaultKey = state.vaultKey;
    const sequence = ++loadSequence;
    lastSavedSignature = null;
    setPreferencesLoaded(null);
    setActiveTabsByLayout({});
    setState("workspaceStateLoadedFor", null);
    restoreSidebarState(280, false);
    if (!vaultKey) return;

    void host.workspaceStateRead().then((value) => {
      if (sequence !== loadSequence || state.vaultKey !== vaultKey) return;
      batch(() => {
        restoreSidebarState(value.sidebar_width, value.sidebar_hidden);
        setActiveTabsByLayout(value.active_tabs);
        setState("activeLayoutId", value.active_layout_id);
        lastSavedSignature = `${value.sidebar_width}:${value.sidebar_hidden ? 1 : 0}:${value.active_layout_id ?? ""}:${JSON.stringify(value.active_tabs)}`;
        setPreferencesLoaded(vaultKey);
        setState("workspaceStateLoadedFor", vaultKey);
      });
    }).catch((error: unknown) => {
      if (sequence !== loadSequence || state.vaultKey !== vaultKey) return;
      setPreferencesLoaded(vaultKey);
      setState("workspaceStateLoadedFor", vaultKey);
      setState("error", `Workspace state could not be read: ${errorText(error)}`);
    });
  });

  createEffect(() => {
    const vaultKey = state.vaultKey;
    const registry = state.layoutRegistry;
    if (!vaultKey || state.workspaceStateLoadedFor !== vaultKey) {
      initialLayoutChoiceResolvedFor = null;
      return;
    }
    if (registry === null || initialLayoutChoiceResolvedFor === vaultKey) return;

    const storedId = state.activeLayoutId;
    const storedLayoutExists = storedId !== null && registry.layouts.some((layout) => layout.spec.id === storedId);
    const initialId = storedLayoutExists
      ? storedId
      : registry.layouts.length === 1
        ? registry.layouts[0].spec.id
        : null;

    initialLayoutChoiceResolvedFor = vaultKey;
    if (initialId !== storedId) setState("activeLayoutId", initialId);
  });

  createEffect(() => {
    const vaultKey = state.vaultKey;
    const width = sidebarWidth();
    const hidden = sidebarHidden();
    const activeLayoutId = state.activeLayoutId;
    const activeTabs = activeTabsByLayout();
    if (!vaultKey || preferencesLoaded() !== vaultKey || state.readOnly || lastSavedSignature === null) return;
    const serializedActiveTabs = JSON.stringify(activeTabs);
    const signature = `${width}:${hidden ? 1 : 0}:${activeLayoutId ?? ""}:${serializedActiveTabs}`;
    if (signature === lastSavedSignature) return;

    const value = {
      format_version: 3,
      sidebar_width: width,
      sidebar_hidden: hidden,
      active_layout_id: activeLayoutId,
      active_tabs: activeTabs,
    };
    const timer = setTimeout(() => {
      if (state.vaultKey !== vaultKey || preferencesLoaded() !== vaultKey || state.readOnly) return;
      saveQueue = saveQueue.catch(() => undefined).then(async () => {
        if (state.vaultKey !== vaultKey || preferencesLoaded() !== vaultKey || state.readOnly) return;
        try {
          await host.workspaceStateWrite(vaultKey, value);
          if (state.vaultKey === vaultKey) lastSavedSignature = signature;
        } catch (error: unknown) {
          if (state.vaultKey === vaultKey) {
            setState("error", `Workspace state could not be saved: ${errorText(error)}`);
          }
        }
      });
    }, 200);
    onCleanup(() => clearTimeout(timer));
  });

  createEffect(() => {
    const dock = api();
    if (!dock) return;
    if (state.activeLayoutId !== null) return;
    applyFallbackSidebar(root, dock, sidebarHidden());
  });

  createEffect(() => {
    const dock = api();
    const selectedId = state.activeLayoutId;
    const registry = state.layoutRegistry;
    if (!dock || !workspaceSized()) return;

    if (selectedId === null) {
      cancelLayoutWrite();
      activeLayoutProjection = null;
      if (appliedLayoutKey !== "fallback" && fallbackLayout) {
        try {
          dock.fromJSON(fallbackLayout, { reuseExistingPanels: false });
          appliedLayoutKey = "fallback";
          appliedLayoutHash = null;
          clearSidebarSashAttributes(root);
          applyFallbackSidebar(root, dock, sidebarHidden());
        } catch (error: unknown) {
          setState("error", `The code fallback could not be restored: ${errorText(error)}`);
        }
      }
      return;
    }
    if (!registry) return;
    const key = `layout:${selectedId}`;
    const document = registry.layouts.find((layout) => layout.spec.id === selectedId);
    if (!document) {
      cancelLayoutWrite();
      activeLayoutProjection = null;
      setState("notice", "The selected layout is no longer available. The code fallback is active.");
      setState("activeLayoutId", null);
      return;
    }
    if (appliedLayoutKey === key && appliedLayoutHash === document.hash) return;

    cancelLayoutWrite();
    activeLayoutProjection = null;
    const projection = projectLayoutToDockview(
      document,
      root.clientWidth,
      root.clientHeight,
      untrack(activeTabsByLayout)[selectedId] ?? {},
    );
    if (!projection.ok) {
      setState("notice", projection.diagnostic.message);
      setState("activeLayoutId", null);
      return;
    }
    try {
      dock.fromJSON(projection.layout, { reuseExistingPanels: false });
      appliedLayoutKey = key;
      appliedLayoutHash = document.hash;
      activeLayoutProjection = projection.layout;
      clearSidebarSashAttributes(root);
      if (projection.diagnostics.length > 0) {
        setState("notice", projection.diagnostics[0].message);
      }
    } catch (error: unknown) {
      activeLayoutProjection = null;
      setState("notice", `The selected layout could not be restored: ${errorText(error)}`);
      setState("activeLayoutId", null);
    }
  });

  onMount(() => {
    const detachTransitionRoot = attachWorkspaceTransitionRoot(root);
    const dock = createDockview(root, {
      proportionalLayout: true,
      theme,
      createComponent: ({ name }) => panelContent(name),
    });
    const files = dock.addPanel({
      id: FILE_TREE_PANEL,
      component: FILE_TREE_COMPONENT,
      title: "Files",
    });
    dock.addPanel({
      id: NOTE_PANEL,
      component: NOTE_COMPONENT,
      title: "Note",
      position: { referencePanel: FILE_TREE_PANEL, direction: "right" },
    });
    dock.addPanel({
      id: RECORD_PANEL,
      component: RECORD_COMPONENT,
      title: "Record",
      position: { referencePanel: NOTE_PANEL, direction: "right" },
    });
    fallbackLayout = dock.toJSON();

    let initialized = false;
    const applyInitialSize = () => {
      const width = root.clientWidth;
      const height = root.clientHeight;
      if (initialized || width <= 0 || height <= 0) return;
      dock.layout(width, height);
      if (sidebarHidden()) {
        files.group.api.setConstraints({ minimumWidth: 0, maximumWidth: 0 });
        files.group.api.setSize({ width: 0 });
      } else {
        files.group.api.setConstraints({ minimumWidth: SIDEBAR_MIN_WIDTH, maximumWidth: SIDEBAR_MAX_WIDTH });
        files.group.api.setSize({ width: preferredWidth(width) });
      }
      initialized = true;
      sashAttributes(root, files.group.api.width);
      fallbackLayout = dock.toJSON();
      setWorkspaceSized(true);
    };
    const resizeObserver = new ResizeObserver(applyInitialSize);
    resizeObserver.observe(root);
    applyInitialSize();

    const updateWidth = (event: { reasons: ReadonlySet<string> }) => {
      if (!event.reasons.has("geometry")) return;
      if (state.activeLayoutId !== null) {
        scheduleLayoutWrite(dock);
        return;
      }
      const panel = dock.getPanel(FILE_TREE_PANEL);
      if (!panel) return;
      const current = panel.group.api.width;
      if (!sidebarHidden() && current > 0) storeSidebarWidth(current);
      sashAttributes(root, current);
      fallbackLayout = dock.toJSON();
    };
    const layoutListener = dock.onDidLayoutChange(updateWidth);
    const activePanelListener = dock.onDidActivePanelChange(({ panel, origin }) => {
      const layoutId = state.activeLayoutId;
      const vaultKey = state.vaultKey;
      if (!panel || origin !== "user" || !layoutId || !vaultKey || state.readOnly || lastSavedSignature === null) return;
      const document = state.layoutRegistry?.layouts.find((layout) => layout.spec.id === layoutId);
      const groupId = panel.group.id;
      if (!document || !hasDeclaredTabPanel(document.spec.root, groupId, panel.id)) return;
      setActiveTabsByLayout((current) => {
        const layoutTabs = current[layoutId] ?? {};
        if (layoutTabs[groupId] === panel.id) return current;
        return { ...current, [layoutId]: { ...layoutTabs, [groupId]: panel.id } };
      });
    });
    const onSashKeyDown = (event: KeyboardEvent) => {
      const sash = (event.target as Element | null)?.closest(".dv-sash");
      if (state.activeLayoutId !== null || !sash || sidebarHidden() || (event.key !== "ArrowLeft" && event.key !== "ArrowRight")) return;
      event.preventDefault();
      const delta = event.key === "ArrowLeft" ? -16 : 16;
      const panel = dock.getPanel(FILE_TREE_PANEL);
      if (!panel) return;
      const current = panel.group.api.width;
      const next = clampWidth(current + delta, root.clientWidth);
      panel.group.api.setSize({ width: next });
      storeSidebarWidth(next);
      sashAttributes(root, next);
      fallbackLayout = dock.toJSON();
    };
    root.addEventListener("keydown", onSashKeyDown);
    sashAttributes(root, files.group.api.width);
    setApi(dock);

    onCleanup(() => {
      detachTransitionRoot();
      cancelLayoutWrite();
      root.removeEventListener("keydown", onSashKeyDown);
      resizeObserver.disconnect();
      layoutListener.dispose();
      activePanelListener.dispose();
      dock.dispose();
    });
  });

  return <div class="workspace" aria-label="Workspace" ref={root} />;
}
