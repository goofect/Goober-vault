// The layout maker sheet (W1b, docs/free-form-css.md section 4). It edits the active layout file
// beside the workbench, which is the preview. Every change is one core `LayoutEdit` applied to the
// file as it is on disk (revision-checked, validated by the layout reader); the renderer holds no
// file or SQL capability. Loaded on demand from `App.tsx`.

import { createEffect, createMemo, createSignal, For, on, onCleanup, onMount, Show, type Accessor } from "solid-js";
import { errorText, host, type LayoutDocument, type LayoutEdit } from "../../host";
import { refreshLayouts, setState, state } from "../../state/vault";
import { fallbackLayoutRaw } from "./fallbackLayout";
import { deviceSplitWeights } from "./deviceSplitWeights";
import { closeLayoutMaker } from "./layoutMakerState";
import { composing } from "../../ime";
import {
  dropEdit,
  EMPTY_PANEL_FIELDS,
  findOutlineNode,
  makerOutline,
  moveTargets,
  nearestKey,
  newPanel,
  panelDescriptor,
  PANEL_KINDS,
  saveSizeEdits,
  valueAtPath,
  viewSources,
  type NewPanelFields,
} from "./layoutMakerModel";
import type { LayoutOutlineNode } from "./layoutTree";
import "./layoutMaker.css";

const HISTORY_LIMIT = 50;

interface Base {
  text: string;
  hash: string;
}
interface HistoryEntry {
  before: string;
  after: string;
}

function object(value: unknown): Record<string, unknown> | null {
  return value !== null && typeof value === "object" && !Array.isArray(value)
    ? value as Record<string, unknown>
    : null;
}

type DockSide = "left" | "right" | "bottom";
const DOCK_SIDES: readonly DockSide[] = ["left", "right", "bottom"];

function slug(name: string): string {
  return name.trim().toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "").slice(0, 48);
}

function Outline(props: {
  nodes: readonly LayoutOutlineNode[];
  selected: Accessor<string>;
  select: (key: string) => void;
  drop: (dragKey: string, targetKey: string) => void;
  root?: boolean;
}) {
  return (
    <ul class="layout-maker-tree" role={props.root ? "tree" : "group"} aria-label={props.root ? "Layout outline" : undefined}>
      <For each={props.nodes}>
        {(node) => (
          <li
            role="treeitem"
            class="layout-maker-item"
            aria-label={node.label}
            aria-selected={props.selected() === node.key}
            aria-expanded={node.children.length > 0 ? "true" : undefined}
            data-layout-key={node.key}
            data-layout-parent-key={node.parentKey}
            draggable={node.kind === "panel" || node.kind === "tabs" || node.kind === "split"}
            tabIndex={props.selected() === node.key ? 0 : -1}
            onFocus={(event) => {
              if (event.currentTarget === event.target) props.select(node.key);
            }}
            onClick={(event) => {
              if (event.currentTarget === event.target || event.currentTarget.firstElementChild === event.target) {
                props.select(node.key);
              }
            }}
            onDragStart={(event) => {
              event.stopPropagation();
              event.dataTransfer?.setData("text/x-layout-node", node.key);
              if (event.dataTransfer) event.dataTransfer.effectAllowed = "move";
            }}
            onDragOver={(event) => {
              if (event.dataTransfer?.types.includes("text/x-layout-node")) {
                event.preventDefault();
                event.stopPropagation();
              }
            }}
            onDrop={(event) => {
              const dragKey = event.dataTransfer?.getData("text/x-layout-node");
              if (!dragKey) return;
              event.preventDefault();
              event.stopPropagation();
              props.drop(dragKey, node.key);
            }}
            onKeyDown={(event) => {
              if (event.currentTarget !== event.target) return;
              const tree = event.currentTarget.closest<HTMLElement>("[role='tree']");
              if (!tree) return;
              const items = [...tree.querySelectorAll<HTMLLIElement>("[role='treeitem']")];
              const index = items.indexOf(event.currentTarget);
              let target: HTMLLIElement | undefined;
              if (event.key === "ArrowDown") target = items[index + 1];
              else if (event.key === "ArrowUp") target = items[index - 1];
              else if (event.key === "Home") target = items[0];
              else if (event.key === "End") target = items.at(-1);
              else if (event.key === "ArrowRight" && node.children.length > 0) target = items[index + 1];
              else if (event.key === "ArrowLeft" && node.parentKey) {
                target = items.find((item) => item.dataset.layoutKey === node.parentKey);
              }
              if (!target) return;
              event.preventDefault();
              const key = target.dataset.layoutKey;
              if (key) props.select(key);
              target.focus();
            }}
          >
            <span class="layout-maker-label">{node.label}</span>
            <Show when={node.children.length > 0}>
              <Outline nodes={node.children} selected={props.selected} select={props.select} drop={props.drop} />
            </Show>
          </li>
        )}
      </For>
    </ul>
  );
}

export function LayoutMaker() {
  let sheet!: HTMLElement;
  let nameInput: HTMLInputElement | undefined;
  let kindSelect: HTMLSelectElement | undefined;
  let layoutNameInput: HTMLInputElement | undefined;
  const [editingId, setEditingId] = createSignal<string | null>(state.activeLayoutId);
  const [base, setBase] = createSignal<Base | null>(null);
  const [problem, setProblem] = createSignal("");
  const [message, setMessage] = createSignal("");
  const [busy, setBusy] = createSignal(false);
  const [selected, setSelected] = createSignal("root");
  const [undoStack, setUndoStack] = createSignal<HistoryEntry[]>([]);
  const [redoStack, setRedoStack] = createSignal<HistoryEntry[]>([]);
  const [kind, setKind] = createSignal<string>("editor");
  const [fields, setFields] = createSignal<NewPanelFields>({ ...EMPTY_PANEL_FIELDS });
  const [viewIds, setViewIds] = createSignal<string[]>([]);
  const [deleted, setDeleted] = createSignal<{ id: string; deletedAs: string } | null>(null);
  let loadSeq = 0;

  const readOnly = () => state.readOnly;
  const registryDocument = (): LayoutDocument | undefined =>
    state.layoutRegistry?.layouts.find((layout) => layout.spec.id === editingId());
  const raw = createMemo<unknown>(() => {
    const current = base();
    if (!current) return null;
    try {
      return JSON.parse(current.text);
    } catch {
      return null;
    }
  });
  const outline = createMemo(() => makerOutline(raw()));
  const selectedKey = createMemo(() => nearestKey(outline(), selected()));
  const selectedNode = createMemo(() => findOutlineNode(outline(), selectedKey()));
  const selectedPanel = createMemo(() => {
    const node = selectedNode();
    return node?.kind === "panel" ? object(valueAtPath(raw(), node.targetPath)) : null;
  });
  const docksPresent = createMemo(() => {
    const docks = object(object(raw())?.docks);
    return DOCK_SIDES.filter((side) => object(docks?.[side]) !== null);
  });
  const canWrite = () => !readOnly() && !busy() && base() !== null && raw() !== null && !registryDocument()?.read_only;
  const descriptor = createMemo(() => panelDescriptor(kind()));
  const layouts = () => state.layoutRegistry?.layouts ?? [];

  const reload = async (note?: string) => {
    const id = editingId();
    const seq = ++loadSeq;
    if (!id) {
      setBase(null);
      setProblem("");
      return;
    }
    try {
      const read = await host.layoutReadText(id);
      if (seq !== loadSeq) return;
      setBase({ text: read.text, hash: read.hash });
      try {
        JSON.parse(read.text);
        setProblem("");
      } catch (error: unknown) {
        setProblem(`This layout file is not valid JSON (${error instanceof Error ? error.message : "parse error"}). Nothing will be written until it is fixed.`);
      }
      if (note) setMessage(note);
    } catch (error: unknown) {
      if (seq !== loadSeq) return;
      setBase(null);
      setProblem(`${errorText(error)} Nothing will be written.`);
    }
  };

  createEffect(on(editingId, () => {
    setUndoStack([]);
    setRedoStack([]);
    setDeleted(null);
    void reload();
  }));
  createEffect(on(() => state.activeLayoutId, (id) => setEditingId(id), { defer: true }));
  // A hand edit while the sheet is open: re-read, keep the history (restore checks the revision).
  createEffect(on(() => registryDocument()?.hash, (hash) => {
    const current = base();
    if (hash && current && hash !== current.hash && !busy()) {
      void reload("The layout file changed on disk, so the sheet read it again.");
    }
  }, { defer: true }));
  onMount(() => {
    void host.savedViewsList().then((registry) => setViewIds(registry.views.map((view) => view.id))).catch(() => undefined);
    queueMicrotask(() => sheet.querySelector<HTMLElement>("[role='treeitem'][tabindex='0']")?.focus());
  });

  /** Runs one core edit against the file as it is now; records exact text for undo. */
  const run = async (edit: LayoutEdit, description: string, afterKey?: (key: string) => string): Promise<boolean> => {
    const id = editingId();
    const current = base();
    if (!id || !current || !canWrite()) return false;
    setBusy(true);
    try {
      const result = await host.layoutMakerEdit({ id, edit, expected_hash: current.hash, base_json: current.text });
      setBase({ text: result.text, hash: result.document.hash });
      if (!result.changed) {
        setMessage("That change does not apply here, so nothing was written.");
        return false;
      }
      await refreshLayouts();
      setUndoStack((stack) => [...stack, { before: result.previous_text, after: result.text }].slice(-HISTORY_LIMIT));
      setRedoStack([]);
      if (afterKey) setSelected(afterKey(selectedKey()));
      setMessage(result.reapplied
        ? `${description}. The file had changed on disk, so only this change was applied to the newer text.`
        : `${description}.`);
      return true;
    } catch (error: unknown) {
      setMessage(errorText(error));
      void reload();
      return false;
    } finally {
      setBusy(false);
    }
  };

  const restore = async (from: Accessor<HistoryEntry[]>, direction: "undo" | "redo") => {
    const id = editingId();
    const current = base();
    const stack = from();
    const entry = stack.at(-1);
    if (!id || !current || !entry || busy() || readOnly()) return;
    setBusy(true);
    try {
      const text = direction === "undo" ? entry.before : entry.after;
      const document = await host.layoutRestoreText({ id, text, expected_hash: current.hash });
      setBase({ text, hash: document.hash });
      await refreshLayouts();
      if (direction === "undo") {
        setUndoStack(stack.slice(0, -1));
        setRedoStack((redo) => [...redo, entry]);
      } else {
        setRedoStack(stack.slice(0, -1));
        setUndoStack((undo) => [...undo, entry].slice(-HISTORY_LIMIT));
      }
      setMessage(direction === "undo" ? "Undid the last change." : "Redid the change.");
    } catch (error: unknown) {
      setMessage(errorText(error));
      void reload();
    } finally {
      setBusy(false);
    }
  };

  const siblingKey = (key: string, offset: number) => {
    const cut = key.lastIndexOf("/");
    const index = Number(key.slice(cut + 1));
    return Number.isInteger(index) ? `${key.slice(0, cut + 1)}${index + offset}` : key;
  };

  const withNode = (kinds: ReadonlyArray<LayoutOutlineNode["kind"]>, use: (node: LayoutOutlineNode) => void) => {
    const node = selectedNode();
    if (!node || !kinds.includes(node.kind)) {
      setMessage("Select the item this applies to first.");
      return;
    }
    use(node);
  };

  const moveSibling = (offset: number) => withNode(["panel", "tabs", "split"], (node) => {
    void run({ op: "move_sibling", node: node.targetPath, offset }, "Moved", (key) => siblingKey(key, offset));
  });
  const indent = () => withNode(["panel", "tabs", "split"], (node) => {
    void run({ op: "indent_node", node: node.targetPath }, "Moved into the previous split", () => "root");
  });
  const outdent = () => withNode(["panel", "tabs", "split"], (node) => {
    void run({ op: "outdent_node", node: node.targetPath }, "Moved out of its split", () => "root");
  });
  const split = (direction: "row" | "column") => withNode(["tabs"], (node) => {
    void run({ op: "split_pane", node: node.targetPath, direction }, `Split into a ${direction}`);
  });
  const mergePrevious = () => withNode(["tabs"], (node) => {
    const parent = node.parentKey ? findOutlineNode(outline(), node.parentKey) : null;
    const index = parent?.children.findIndex((child) => child.key === node.key) ?? -1;
    const previous = index > 0 ? parent?.children[index - 1] : undefined;
    if (!previous || previous.kind !== "tabs") {
      setMessage("There is no tab group before this one to merge into.");
      return;
    }
    void run({ op: "merge_panes", source: node.targetPath, target: previous.targetPath }, "Merged the tab groups", () => previous.key);
  });
  const toggleFollowFocus = () => withNode(["panel"], (node) => {
    const panel = selectedPanel();
    const kindName = typeof panel?.kind === "string" ? panel.kind : "";
    if (!panelDescriptor(kindName).followFocus) {
      setMessage("This kind of panel has no follow-focus setting.");
      return;
    }
    void run({ op: "set_follow_focus", panel: node.targetPath, follow_focus: panel?.follow_focus !== true }, "Follow focus changed");
  });
  const removePanel = () => withNode(["panel"], (node) => {
    void run({ op: "remove_panel", panel: node.targetPath }, "Removed the panel");
  });
  const renamePanel = (name: string) => withNode(["panel"], (node) => {
    void run({ op: "rename_panel", panel: node.targetPath, name: name.trim() ? name.trim() : null }, "Renamed the panel");
  });
  const dockHidden = (side: DockSide) => object(valueAtPath(raw(), ["docks", side]))?.hidden === true;
  const toggleDock = (side: DockSide) => {
    if (!docksPresent().includes(side)) {
      setMessage(`This layout has no ${side} dock.`);
      return;
    }
    const hidden = !dockHidden(side);
    void run(
      { op: "set_dock_hidden", dock: ["docks", side], hidden },
      hidden ? `Hid the ${side} dock` : `Showed the ${side} dock`,
    );
  };
  const moveTo = (key: string) => {
    const target = moveTargets(raw(), outline(), selectedKey()).find((candidate) => candidate.key === key);
    if (target) void run(target.edit, "Moved", () => "root");
  };
  const drop = (dragKey: string, targetKey: string) => {
    const edit = dropEdit(raw(), outline(), dragKey, targetKey);
    if (!edit) {
      setMessage("That item cannot be dropped there.");
      return;
    }
    void run(edit, "Moved", () => "root");
  };

  const addPanel = async () => {
    const node = selectedNode();
    const parent = node?.kind === "panel" && node.parentKey ? findOutlineNode(outline(), node.parentKey) : node;
    if (!parent || parent.kind !== "tabs") {
      setMessage("Select a tab group, or a panel in one, to add the panel to.");
      return;
    }
    const built = newPanel(kind(), fields());
    if (!built.ok) {
      setMessage(built.reason);
      return;
    }
    const index = node?.kind === "panel"
      ? parent.children.findIndex((child) => child.key === node.key) + 1
      : parent.children.length;
    if (await run({ op: "add_panel", group: parent.targetPath, index, panel: built.panel }, "Added the panel")) {
      setFields({ ...EMPTY_PANEL_FIELDS });
    }
  };

  const saveSizes = async () => {
    const document = registryDocument();
    if (!document) {
      setMessage("The layout has not been read yet.");
      return;
    }
    const edits = saveSizeEdits(document, deviceSplitWeights()[document.spec.id] ?? {});
    if (edits.length === 0) {
      setMessage("There are no device sizes to save for this layout.");
      return;
    }
    let changed = 0;
    for (const edit of edits) {
      if (await run(edit, "Saved the current sizes to the layout")) changed += 1;
    }
    if (changed === 0) setMessage("The layout already has these sizes, so nothing was written.");
  };

  const uniqueId = (name: string) => {
    const stem = slug(name) || "layout";
    const taken = new Set(layouts().map((layout) => layout.spec.id));
    let candidate = stem;
    for (let n = 2; taken.has(candidate); n += 1) candidate = `${stem}-${n}`;
    return candidate;
  };

  const newLayout = async (duplicate: boolean) => {
    if (readOnly() || busy()) return;
    const name = layoutNameInput?.value.trim() ?? "";
    const newId = uniqueId(name || (duplicate ? `${editingId() ?? "layout"} copy` : "layout"));
    setBusy(true);
    try {
      const source = editingId();
      if (source) {
        await host.layoutCopy({ source_id: source, new_id: newId, name: name || null });
      } else {
        // The code fallback has no file: the new layout starts as a copy of that arrangement.
        const copy = object(fallbackLayoutRaw()) ?? {};
        copy.id = newId;
        if (name) copy.name = name;
        await host.layoutSaveText({ id: newId, raw_json: `${JSON.stringify(copy, null, 2)}\n`, expected_hash: null });
      }
      await refreshLayouts();
      setEditingId(newId);
      setMessage(`Created layout ${newId}. Choose "Use this layout" to switch to it.`);
    } catch (error: unknown) {
      setMessage(errorText(error));
    } finally {
      setBusy(false);
    }
  };

  const renameLayout = () => {
    const name = layoutNameInput?.value ?? "";
    void run({ op: "set_layout_name", name: name.trim() ? name.trim() : null }, "Renamed the layout");
  };

  const deleteLayout = async () => {
    const id = editingId();
    const current = base();
    if (!id || !current || !canWrite()) return;
    setBusy(true);
    try {
      const result = await host.layoutDelete({ id, expected_hash: current.hash });
      setDeleted({ id, deletedAs: result.deleted_as });
      if (state.activeLayoutId === id) setState("activeLayoutId", null);
      setBase(null);
      setEditingId(null);
      await refreshLayouts();
      setMessage(`Moved ${id} to .notes-app/layouts/.deleted/. Nothing was removed.`);
    } catch (error: unknown) {
      setMessage(errorText(error));
    } finally {
      setBusy(false);
    }
  };

  const undelete = async () => {
    const gone = deleted();
    if (!gone || busy()) return;
    setBusy(true);
    try {
      await host.layoutUndelete({ id: gone.id, deleted_as: gone.deletedAs });
      await refreshLayouts();
      setDeleted(null);
      setEditingId(gone.id);
      setMessage(`Restored layout ${gone.id}.`);
    } catch (error: unknown) {
      setMessage(errorText(error));
    } finally {
      setBusy(false);
    }
  };

  const useLayout = () => {
    const id = editingId();
    if (id) setState("activeLayoutId", id);
  };

  const actions: Record<string, () => void> = {
    "layout.maker.add_panel": () => kindSelect?.focus(),
    "layout.maker.move_up": () => moveSibling(-1),
    "layout.maker.move_down": () => moveSibling(1),
    "layout.maker.indent": indent,
    "layout.maker.outdent": outdent,
    "layout.maker.split_row": () => split("row"),
    "layout.maker.split_column": () => split("column"),
    "layout.maker.merge_previous": mergePrevious,
    "layout.maker.rename_panel": () => nameInput?.focus(),
    "layout.maker.toggle_follow_focus": toggleFollowFocus,
    "layout.maker.remove_panel": removePanel,
    "layout.maker.toggle_dock_left": () => toggleDock("left"),
    "layout.maker.toggle_dock_right": () => toggleDock("right"),
    "layout.maker.toggle_dock_bottom": () => toggleDock("bottom"),
    "layout.maker.save_sizes": () => void saveSizes(),
    "layout.maker.new_layout": () => void newLayout(false),
    "layout.maker.duplicate_layout": () => void newLayout(true),
    "layout.maker.rename_layout": renameLayout,
    "layout.maker.delete_layout": () => void deleteLayout(),
    "layout.maker.use_layout": useLayout,
    "layout.maker.undo": () => void restore(undoStack, "undo"),
    "layout.maker.redo": () => void restore(redoStack, "redo"),
    "layout.maker.show_json": () => {
      window.dispatchEvent(new CustomEvent("workspace:layout-edit", { detail: { layoutId: editingId() } }));
    },
  };
  const onAction = (event: Event) => {
    const action = (event as CustomEvent<{ action?: string }>).detail?.action;
    if (action) actions[action]?.();
  };
  const onFocus = () => sheet.querySelector<HTMLElement>("[role='treeitem'][tabindex='0']")?.focus();
  onMount(() => {
    window.addEventListener("layout-maker:action", onAction);
    window.addEventListener("layout-maker:focus", onFocus);
    onCleanup(() => {
      window.removeEventListener("layout-maker:action", onAction);
      window.removeEventListener("layout-maker:focus", onFocus);
    });
  });

  const setField = <K extends keyof NewPanelFields>(key: K, value: NewPanelFields[K]) =>
    setFields((current) => ({ ...current, [key]: value }));
  const diagnostics = () => registryDocument()?.diagnostics ?? [];
  const targets = createMemo(() => moveTargets(raw(), outline(), selectedKey()));
  const writeDisabled = () => !canWrite();

  return (
    <aside
      ref={sheet}
      class="layout-maker"
      aria-label="Layout maker"
      onKeyDown={(event) => {
        if (event.key === "Escape" && !event.defaultPrevented && !composing(event)) closeLayoutMaker();
      }}
    >
      <header class="layout-maker-header">
        <h2>Layout maker</h2>
        <button type="button" class="layout-maker-close" aria-label="Close layout maker" onClick={closeLayoutMaker}>×</button>
      </header>
      <div class="layout-maker-body">
        <Show when={readOnly()}>
          <p class="layout-maker-problem" role="alert">This vault is open read-only, so layouts cannot be changed.</p>
        </Show>
        <Show when={problem()}>
          <p class="layout-maker-problem" role="alert">{problem()}</p>
        </Show>
        <For each={diagnostics()}>
          {(diagnostic) => <p class="layout-maker-problem" role="status">{diagnostic.message} ({diagnostic.path})</p>}
        </For>
        <section aria-label="Layout" class="layout-maker-section">
          <label>
            <span>Layout</span>
            <select
              aria-label="Layout to edit"
              value={editingId() ?? ""}
              onChange={(event) => setEditingId(event.currentTarget.value || null)}
            >
              <option value="">Fallback (no file)</option>
              <For each={layouts()}>
                {(layout) => <option value={layout.spec.id}>{layout.spec.name || layout.spec.id}</option>}
              </For>
            </select>
          </label>
          <label>
            <span>Name</span>
            <input ref={layoutNameInput} type="text" aria-label="Layout name" value={registryDocument()?.spec.name ?? ""} />
          </label>
          <div class="layout-maker-buttons" role="group" aria-label="Layout files">
            <button type="button" disabled={readOnly() || busy()} onClick={() => void newLayout(false)}>New</button>
            <button type="button" disabled={readOnly() || busy() || !editingId()} onClick={() => void newLayout(true)}>Duplicate</button>
            <button type="button" disabled={writeDisabled()} onClick={renameLayout}>Rename</button>
            <button type="button" disabled={writeDisabled()} onClick={() => void deleteLayout()}>Delete</button>
            <button type="button" disabled={!editingId() || editingId() === state.activeLayoutId} onClick={useLayout}>Use this layout</button>
          </div>
          <Show when={deleted()}>
            {(gone) => (
              <p>
                {gone().id} is in .notes-app/layouts/.deleted/.{" "}
                <button type="button" onClick={() => void undelete()}>Put it back</button>
              </p>
            )}
          </Show>
        </section>
        <Show when={base() !== null && raw() !== null}>
          <section aria-label="Outline" class="layout-maker-section">
            <Outline nodes={outline()} selected={selectedKey} select={setSelected} drop={drop} root />
            <div class="layout-maker-buttons" role="group" aria-label="Arrange the selection">
              <button type="button" disabled={writeDisabled()} onClick={() => moveSibling(-1)}>Move up</button>
              <button type="button" disabled={writeDisabled()} onClick={() => moveSibling(1)}>Move down</button>
              <button type="button" disabled={writeDisabled()} onClick={indent}>Into previous split</button>
              <button type="button" disabled={writeDisabled()} onClick={outdent}>Out of split</button>
              <button type="button" disabled={writeDisabled()} onClick={() => split("row")}>Split row</button>
              <button type="button" disabled={writeDisabled()} onClick={() => split("column")}>Split column</button>
              <button type="button" disabled={writeDisabled()} onClick={mergePrevious}>Merge into previous</button>
            </div>
            <Show when={docksPresent().length > 0}>
              <div class="layout-maker-buttons" role="group" aria-label="Docks">
                <For each={docksPresent()}>
                  {(side) => (
                    <button
                      type="button"
                      disabled={writeDisabled()}
                      aria-label={`${dockHidden(side) ? "Show" : "Hide"} the ${side} dock`}
                      onClick={() => toggleDock(side)}
                    >
                      {dockHidden(side) ? "Show" : "Hide"} {side} dock
                    </button>
                  )}
                </For>
              </div>
            </Show>
            <Show when={targets().length > 0}>
              <label>
                <span>Move selection to</span>
                <select
                  aria-label="Move selection to"
                  disabled={writeDisabled()}
                  value=""
                  onChange={(event) => {
                    moveTo(event.currentTarget.value);
                    event.currentTarget.value = "";
                  }}
                >
                  <option value="">Choose a place</option>
                  <For each={targets()}>{(target) => <option value={target.key}>{target.label}</option>}</For>
                </select>
              </label>
            </Show>
          </section>
          <Show when={selectedPanel()}>
            {(panel) => (
              <section aria-label="Selected panel" class="layout-maker-section">
                <label>
                  <span>Panel name</span>
                  <input
                    ref={nameInput}
                    type="text"
                    value={typeof panel().name === "string" ? (panel().name as string) : ""}
                    disabled={writeDisabled()}
                    onChange={(event) => renamePanel(event.currentTarget.value)}
                  />
                </label>
                <Show when={panelDescriptor(String(panel().kind ?? "")).followFocus}>
                  <label class="layout-maker-check">
                    <input
                      type="checkbox"
                      checked={panel().follow_focus === true}
                      disabled={writeDisabled()}
                      onChange={toggleFollowFocus}
                    />
                    <span>Follow focus</span>
                  </label>
                </Show>
                <button type="button" disabled={writeDisabled()} onClick={removePanel}>Remove panel</button>
              </section>
            )}
          </Show>
          <section aria-label="Add a panel" class="layout-maker-section">
            <h3>Add a panel</h3>
            <label>
              <span>Kind</span>
              <select ref={kindSelect} value={kind()} onChange={(event) => setKind(event.currentTarget.value)}>
                <For each={PANEL_KINDS}>{(option) => <option value={option}>{option.replace(/_/g, " ")}</option>}</For>
              </select>
            </label>
            <label>
              <span>Name</span>
              <input type="text" value={fields().name} onInput={(event) => setField("name", event.currentTarget.value)} />
            </label>
            <Show when={descriptor().followFocus}>
              <label class="layout-maker-check">
                <input type="checkbox" checked={fields().followFocus} onChange={(event) => setField("followFocus", event.currentTarget.checked)} />
                <span>Follow focus</span>
              </label>
            </Show>
            <Show when={descriptor().target}>
              <label>
                <span>Target note (optional)</span>
                <input type="text" value={fields().targetNote} onInput={(event) => setField("targetNote", event.currentTarget.value)} />
              </label>
              <label>
                <span>Target scope (optional)</span>
                <input type="text" value={fields().targetScope} onInput={(event) => setField("targetScope", event.currentTarget.value)} />
              </label>
            </Show>
            <Show when={descriptor().source}>
              <label>
                <span>Items come from</span>
                <select value={fields().sourceMode} onChange={(event) => setField("sourceMode", event.currentTarget.value as NewPanelFields["sourceMode"])}>
                  <option value="">Choose</option>
                  <For each={viewSources(kind())}>{(mode) => <option value={mode}>{mode}</option>}</For>
                </select>
              </label>
              <Show when={fields().sourceMode !== "" && fields().sourceMode !== "focus"}>
                <label>
                  <span>{fields().sourceMode}</span>
                  <input
                    type="text"
                    list={fields().sourceMode === "view" ? "layout-maker-views" : undefined}
                    value={fields().sourceValue}
                    onInput={(event) => setField("sourceValue", event.currentTarget.value)}
                  />
                </label>
              </Show>
            </Show>
            <Show when={descriptor().tree}>
              <label>
                <span>Relation</span>
                <input type="text" value={fields().predicate} onInput={(event) => setField("predicate", event.currentTarget.value)} />
              </label>
            </Show>
            <Show when={descriptor().view}>
              <label>
                <span>Saved view</span>
                <input type="text" list="layout-maker-views" value={fields().view} onInput={(event) => setField("view", event.currentTarget.value)} />
              </label>
            </Show>
            <datalist id="layout-maker-views">
              <For each={viewIds()}>{(id) => <option value={id} />}</For>
            </datalist>
            <button type="button" disabled={writeDisabled()} onClick={() => void addPanel()}>Add panel</button>
          </section>
          <section aria-label="Sizes and history" class="layout-maker-section">
            <div class="layout-maker-buttons" role="group" aria-label="Sizes and history">
              <button type="button" disabled={writeDisabled()} onClick={() => void saveSizes()}>Save current sizes to the layout</button>
              <button type="button" disabled={readOnly() || busy() || undoStack().length === 0} onClick={() => void restore(undoStack, "undo")}>Undo</button>
              <button type="button" disabled={readOnly() || busy() || redoStack().length === 0} onClick={() => void restore(redoStack, "redo")}>Redo</button>
              <button type="button" onClick={actions["layout.maker.show_json"]}>Edit as JSON</button>
            </div>
          </section>
        </Show>
        <p class="layout-maker-message" role="status" aria-live="polite">{message()}</p>
      </div>
    </aside>
  );
}
