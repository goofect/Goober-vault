import { createDockview, type DockviewApi, type DockviewTheme } from "dockview";
import { batch, createEffect, createSignal, onCleanup, onMount } from "solid-js";
import { render } from "solid-js/web";
import "../../styles/workspace-vendor.css";
import { errorText, host } from "../../host";
import { setState, state } from "../../state/vault";
import { restoreSidebarState, Sidebar, sidebarHidden, sidebarWidth, storeSidebarWidth, SIDEBAR_MAX_WIDTH, SIDEBAR_MIN_WIDTH } from "../sidebar/Sidebar";
import { NoteView } from "../note-view/NoteView";
import { RecordPanel } from "../record/RecordPanel";
import { SavedViewPanel } from "../views/SavedViewPanel";
import { splitSizes } from "./splitWeights";
import { attachWorkspaceTransitionRoot } from "./workspaceTransition";

const FILE_TREE_PANEL = "fallback-file-tree";
const NOTE_PANEL = "fallback-note";
const RECORD_PANEL = "fallback-record";
const FILE_TREE_COMPONENT = "file-tree";
const NOTE_COMPONENT = "note";
const RECORD_COMPONENT = "record";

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
          return followsFocusedNote(params)
            ? <NoteView />
            : <p role="status">This note panel source or scope is not available yet.</p>;
        }
        if (name === RECORD_COMPONENT) {
          return followsFocusedNote(params)
            ? <RecordPanel />
            : <p role="status">This record panel source or scope is not available yet.</p>;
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

/** The code fallback workspace contains the file tree, open note, and record inspector. */
export function Workspace() {
  let root!: HTMLDivElement;
  const [api, setApi] = createSignal<DockviewApi>();
  const [preferencesLoaded, setPreferencesLoaded] = createSignal<string | null>(null);
  let loadSequence = 0;
  let lastSavedSignature: string | null = null;
  let saveQueue: Promise<void> = Promise.resolve();

  createEffect(() => {
    const vaultKey = state.vaultKey;
    const sequence = ++loadSequence;
    lastSavedSignature = null;
    setPreferencesLoaded(null);
    restoreSidebarState(280, false);
    if (!vaultKey) return;

    void host.workspaceStateRead().then((value) => {
      if (sequence !== loadSequence || state.vaultKey !== vaultKey) return;
      batch(() => {
        restoreSidebarState(value.sidebar_width, value.sidebar_hidden);
        lastSavedSignature = `${value.sidebar_width}:${value.sidebar_hidden ? 1 : 0}`;
        setPreferencesLoaded(vaultKey);
      });
    }).catch((error: unknown) => {
      if (sequence !== loadSequence || state.vaultKey !== vaultKey) return;
      setPreferencesLoaded(vaultKey);
      setState("error", `Workspace state could not be read: ${errorText(error)}`);
    });
  });

  createEffect(() => {
    const vaultKey = state.vaultKey;
    const width = sidebarWidth();
    const hidden = sidebarHidden();
    if (!vaultKey || preferencesLoaded() !== vaultKey || state.readOnly || lastSavedSignature === null) return;
    const signature = `${width}:${hidden ? 1 : 0}`;
    if (signature === lastSavedSignature) return;

    const value = { format_version: 1, sidebar_width: width, sidebar_hidden: hidden };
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
    const panel = dock.getPanel(FILE_TREE_PANEL);
    if (!panel || root.clientWidth <= 0) return;
    const hidden = sidebarHidden();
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
    };
    const resizeObserver = new ResizeObserver(applyInitialSize);
    resizeObserver.observe(root);
    applyInitialSize();

    const updateWidth = (event: { reasons: ReadonlySet<string> }) => {
      if (!event.reasons.has("geometry")) return;
      const current = files.group.api.width;
      if (!sidebarHidden() && current > 0) storeSidebarWidth(current);
      sashAttributes(root, current);
    };
    const layoutListener = dock.onDidLayoutChange(updateWidth);
    const onSashKeyDown = (event: KeyboardEvent) => {
      const sash = (event.target as Element | null)?.closest(".dv-sash");
      if (!sash || sidebarHidden() || (event.key !== "ArrowLeft" && event.key !== "ArrowRight")) return;
      event.preventDefault();
      const delta = event.key === "ArrowLeft" ? -16 : 16;
      const current = files.group.api.width;
      const next = clampWidth(current + delta, root.clientWidth);
      files.group.api.setSize({ width: next });
      storeSidebarWidth(next);
      sashAttributes(root, next);
    };
    root.addEventListener("keydown", onSashKeyDown);
    sashAttributes(root, files.group.api.width);
    setApi(dock);

    onCleanup(() => {
      detachTransitionRoot();
      root.removeEventListener("keydown", onSashKeyDown);
      resizeObserver.disconnect();
      layoutListener.dispose();
      dock.dispose();
    });
  });

  return <div class="workspace" aria-label="Workspace" ref={root} />;
}
