// Reads and writes the layout that Arrange edits. Every change is one core edit against the file as
// it was last read, and saves itself. Undo puts exact earlier text back (REQ-WRK-08, REQ-WRK-26).

import { batch, createEffect, createSignal, on, onCleanup, type Accessor } from "solid-js";
import { errorText, host, type LayoutDocument, type LayoutEdit } from "../../host";
import { setState, state } from "../../state/vault";
import { deviceDockSizes, deviceKeptSizes, deviceSplitWeights, forgetDeviceSizes, workbenchSize } from "../workspace/deviceSplitWeights";
import { FALLBACK_LAYOUT_KEY, fallbackLayoutRaw } from "../workspace/fallbackLayout";
import { dropHistory, keepHistory, leaveOnEmpty, leftOnEmpty, recallHistory, type Entry } from "./arrangeHistory";
import { arrangeEdit, keepAsDrawn, readFloats, readTree, rebase, rebaseFloats, sameNumbers, space, withoutTakenSides, type Float, type Path, type Tree } from "./arrangeTree";

const HISTORY_LIMIT = 80;
/** Arrow keys repeat faster than a file should be written. */
const NUDGE_DELAY = 250;

/** What is on the plan: the spaces, and the pieces over them. */
export interface Plan { tree: Tree; floats: readonly Float[] }

const object = (value: unknown): Record<string, unknown> => value as Record<string, unknown>;

const slug = (name: string) =>
  name.trim().toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "").slice(0, 48) || "layout";

const showsSomething = (document: LayoutDocument): boolean => {
  const shows = (node: LayoutDocument["spec"]["root"]): boolean =>
    node.node_type === "split" ? node.children.some((child) => shows(child.node)) : node.node_type !== "tabs" || node.panels.length > 0;
  return shows(document.spec.root) || document.spec.docks.some((dock) => !dock.hidden && shows(dock.root))
    || (document.spec.floating?.some((piece) => shows(piece.root)) ?? false);
};

/** The layout Arrange opens on: the one in use, or else the one it was left on with nothing in it. */
function openOn(): string | null {
  if (state.activeLayoutId !== null) return state.activeLayoutId;
  const left = state.layoutRegistry?.layouts.find((layout) => layout.spec.id === leftOnEmpty(state.vaultKey));
  return left && !showsSomething(left) ? left.spec.id : null;
}

export type ArrangeSession = ReturnType<typeof createArrangeSession>;

export function createArrangeSession(size: Accessor<{ w: number; h: number }>) {
  /** Null while the arrangement the app falls back to is on screen. It has no file. */
  const [editingId, setEditingId] = createSignal<string | null>(openOn());
  const [base, setBase] = createSignal<{ text: string; hash: string } | null>(null);
  const [plan, setPlan] = createSignal<Plan>({ tree: space(), floats: [] });
  const tree = () => plan().tree;
  const [ready, setReady] = createSignal(false);
  const [said, setSaid] = createSignal("");
  const [problem, setProblem] = createSignal("");
  const [undoStack, setUndoStack] = createSignal<Entry[]>([]);
  const [redoStack, setRedoStack] = createSignal<Entry[]>([]);
  const [deleted, setDeleted] = createSignal<{ id: string; name: string; deletedAs: string } | null>(null);
  const vaultKey = state.vaultKey;
  let loads = 0;
  let dirty = false;
  let running: Promise<void> | null = null;
  let timer: ReturnType<typeof setTimeout> | undefined;
  /** The layout as first shown, when this device's sizes differ from the file's. */
  let asFound: Plan | null = null;
  /** What was open when the editor opened, for "Put it back". The built-in layout has no text. */
  const [opened, setOpened] = createSignal<{ id: string | null; text: string | null } | null>(null);
  /** The file that the first change to the built-in layout made. */
  let made: string | null = null;

  const current = () => state.vaultKey === vaultKey;
  /** Kept after Arrange closes, for as long as the file stays as this leaves it. */
  const remember = () => {
    const id = editingId();
    const from = base();
    if (id !== null && from) keepHistory(vaultKey, id, { hash: from.hash, undo: undoStack(), redo: redoStack() });
  };
  const layouts = () => state.layoutRegistry?.layouts ?? [];
  const documentOf = (id: string | null) => layouts().find((layout) => layout.spec.id === id);
  const nameOf = (id: string | null) => {
    const document = documentOf(id);
    return document ? document.spec.name || document.spec.id : "Built-in";
  };
  const canEdit = () => ready() && !state.readOnly && problem() === "";

  const scale = () => {
    const { width, height } = workbenchSize();
    return { x: width > 0 ? size().w / width : 1, y: height > 0 ? size().h / height : 1 };
  };
  const show = (text: string, layoutId: string, asOnDevice: boolean) => {
    const { w, h } = size();
    const device = { splits: deviceSplitWeights()[layoutId] ?? {}, docks: deviceDockSizes()[layoutId] ?? {}, kept: deviceKeptSizes()[layoutId] ?? {} };
    const raw: unknown = JSON.parse(text);
    const next = sameNumbers(plan(), { tree: readTree(raw, layoutId, w, h, asOnDevice ? device : undefined, scale()), floats: readFloats(raw) });
    const differs = asOnDevice && (Object.keys(device.splits).length > 0 || Object.keys(device.docks).length > 0 || Object.keys(device.kept).length > 0);
    asFound = differs ? next : null;
    setPlan(next);
  };

  const load = async (note = "") => {
    const id = editingId();
    const seq = ++loads;
    dirty = false;
    try {
      if (id === null) {
        setBase(null);
        show(JSON.stringify(fallbackLayoutRaw()), FALLBACK_LAYOUT_KEY, true);
      } else {
        const read = await host.layoutReadText(id);
        if (seq !== loads || !current()) return;
        setBase({ text: read.text, hash: read.hash });
        const kept = recallHistory(vaultKey, id, read.hash);
        setUndoStack(kept?.undo ?? []);
        setRedoStack(kept?.redo ?? []);
        show(read.text, id, true);
      }
      setProblem(documentOf(id)?.read_only ? "A newer version of the app made this layout, so it can't be changed here." : "");
      if (!opened()) setOpened({ id, text: base()?.text ?? null });
      setReady(true);
      setSaid(note);
    } catch (error: unknown) {
      if (seq !== loads || !current()) return;
      setPlan({ tree: space(), floats: [] });
      setProblem(`This layout can't be read, so nothing will be written. ${errorText(error)}`);
      setReady(true);
    }
  };

  /** Puts a saved layout in the registry, and in use once it has something to show. */
  const adopt = (document: LayoutDocument, keepSizes = false) => {
    const id = document.spec.id;
    // The workbench lays itself out when the file changes, from the sizes this device keeps.
    if (!keepSizes) forgetDeviceSizes(id);
    const registry = state.layoutRegistry ?? { layouts: [], diagnostics: [] };
    const known = registry.layouts.some((layout) => layout.spec.id === id);
    batch(() => {
      setState("layoutRegistry", {
        ...registry,
        layouts: known
          ? registry.layouts.map((layout) => layout.spec.id === id ? document : layout)
          : [...registry.layouts, document],
      });
      if (showsSomething(document)) {
        setState("activeLayoutId", id);
        leaveOnEmpty(vaultKey, null);
      } else if (state.activeLayoutId === id) {
        setState("activeLayoutId", null);
        leaveOnEmpty(vaultKey, id);
      }
    });
  };

  const freeName = () => {
    const names = new Set(layouts().map((layout) => layout.spec.name || layout.spec.id));
    let number = layouts().length + 1;
    while (names.has(`Layout ${number}`)) number += 1;
    return `Layout ${number}`;
  };
  const freeId = (name: string) => {
    const ids = new Set(layouts().map((layout) => layout.spec.id.toLowerCase()));
    const stem = slug(name);
    let id = stem;
    for (let number = 2; ids.has(id); number += 1) id = `${stem}-${number}`;
    return id;
  };

  const create = async (raw: Record<string, unknown>) => {
    const name = freeName();
    const id = freeId(name);
    const text = `${JSON.stringify({ format: 2, id, name, ...raw }, null, 2)}\n`;
    const document = await host.layoutSaveText({ id, raw_json: text, expected_hash: null });
    // The host may write the same JSON in its own form, so the next edit starts from the file.
    const read = await host.layoutReadText(id);
    if (!current()) return;
    setBase({ text: read.text, hash: read.hash });
    setEditingId(id);
    adopt(document);
  };

  const save = async () => {
    if (editingId() === null) {
      const { root, docks } = object(fallbackLayoutRaw());
      await create({ root, docks });
      made = editingId();
    }
    const found = asFound;
    asFound = null;
    // Undo then goes back to the sizes that were on screen, not to older ones in the file.
    if (found) await write(found, false);
    await write(plan(), true);
  };

  const write = async (sent: Plan, undoable: boolean) => {
    const id = editingId();
    const from = base();
    if (id === null || !from || !current()) return;
    const { edit, places } = arrangeEdit(sent.tree, size().w, size().h, scale(), sent.floats);
    const result = await host.layoutMakerEdit({ id, edit, expected_hash: from.hash, base_json: from.text });
    if (!current() || editingId() !== id) return;
    setBase({ text: result.text, hash: result.document.hash });
    if (!result.changed) return remember();
    setPlan((now) => ({ tree: rebase(now.tree, places, sent.tree), floats: rebaseFloats(now.floats, places, sent.floats) }));
    if (undoable) {
      setUndoStack((stack) => [...stack, { before: result.previous_text, after: result.text }].slice(-HISTORY_LIMIT));
      setRedoStack([]);
    }
    remember();
    adopt(result.document);
  };

  /** Writes what is on screen. A change made while one is being written goes in the next. */
  const flush = (): Promise<void> => {
    clearTimeout(timer);
    if (running) return running;
    if (!dirty) return Promise.resolve();
    running = (async () => {
      try {
        while (dirty) {
          dirty = false;
          await save();
        }
      } catch (error: unknown) {
        if (current()) await load(errorText(error));
      } finally {
        running = null;
      }
    })();
    return running;
  };

  const rawNow = (): unknown => {
    const text = base()?.text;
    return text ? JSON.parse(text) : fallbackLayoutRaw();
  };
  const changePlan = (next: Partial<Plan>, message = "", later = false) => {
    const now = plan();
    if (!canEdit() || ((next.tree ?? now.tree) === now.tree && (next.floats ?? now.floats) === now.floats)) return;
    dirty = true;
    setPlan({
      tree: next.tree && next.tree !== now.tree ? keepAsDrawn(withoutTakenSides(next.tree, rawNow()), size().w, size().h) : now.tree,
      floats: next.floats ?? now.floats,
    });
    setSaid(message);
    setDeleted(null);
    clearTimeout(timer);
    if (later) timer = setTimeout(() => void flush(), NUDGE_DELAY);
    else void flush();
  };

  const change = (next: Tree, message = "", later = false) => changePlan({ tree: next }, message, later);

  /** Puts a whole text back as the file. True when it was written. */
  const putText = async (text: string) => {
    const id = editingId();
    const from = base();
    if (id === null || !from) return false;
    const document = await host.layoutRestoreText({ id, text, expected_hash: from.hash });
    if (!current() || editingId() !== id) return false;
    setBase({ text, hash: document.hash });
    show(text, id, false);
    adopt(document);
    return true;
  };

  const stepOnce = async (direction: "undo" | "redo") => {
    await flush();
    const stack = direction === "undo" ? undoStack() : redoStack();
    const entry = stack.at(-1);
    if (!entry || !canEdit()) return;
    try {
      if (!await putText(direction === "undo" ? entry.before : entry.after)) return;
      (direction === "undo" ? setUndoStack : setRedoStack)(stack.slice(0, -1));
      (direction === "undo" ? setRedoStack : setUndoStack)((other) => [...other, entry]);
      remember();
      setSaid(direction === "undo" ? "Undone." : "Redone.");
    } catch (error: unknown) {
      await load(errorText(error));
    }
  };

  /** One step at a time: each needs the file as the one before left it. */
  let stepping = Promise.resolve();
  const step = (direction: "undo" | "redo") => stepping = stepping.then(() => stepOnce(direction));

  const goTo = async (id: string | null, note = "") => {
    await flush();
    setUndoStack([]);
    setRedoStack([]);
    setBase(null);
    setEditingId(id);
    const document = documentOf(id);
    if (id === null || (document && showsSomething(document))) setState("activeLayoutId", id);
    leaveOnEmpty(vaultKey, state.activeLayoutId === null ? id : null);
    await load(note);
  };

  /** Runs a step on layout files, after anything still being written. */
  const files = async (work: () => Promise<void>) => {
    await flush();
    if (state.readOnly || !current()) return;
    try {
      await work();
    } catch (error: unknown) {
      setSaid(errorText(error));
    }
  };

  const add = () => files(async () => {
    await create({ root: { tabs: [] } });
    await goTo(editingId());
  });
  const duplicate = () => files(async () => {
    const source = editingId();
    if (source === null) return;
    const name = `${nameOf(source)} copy`;
    const id = freeId(name);
    adopt(await host.layoutCopy({ source_id: source, new_id: id, name }));
    await goTo(id, "Duplicated. You are now in the copy.");
  });
  /** One edit that moves nothing on the plan, with its own step to undo. */
  const editOnce = async (edit: LayoutEdit, keepSizes: boolean) => {
    const id = editingId();
    const from = base();
    if (id === null || !from) return;
    const result = await host.layoutMakerEdit({ id, edit, expected_hash: from.hash, base_json: from.text });
    setBase({ text: result.text, hash: result.document.hash });
    if (!result.changed) return;
    setUndoStack((stack) => [...stack, { before: result.previous_text, after: result.text }].slice(-HISTORY_LIMIT));
    setRedoStack([]);
    remember();
    adopt(result.document, keepSizes);
  };
  const rename = (name: string) => files(async () => {
    if (name.trim()) await editOnce({ op: "set_layout_name", name: name.trim() }, false);
  });
  /** The names a space or piece has for the person's own CSS, as its file has them (REQ-WRK-64). */
  const namesAt = (at: Path | undefined): string[] => {
    const text = base()?.text;
    if (!text || !at) return [];
    const node = at.reduce<unknown>((value, key) => (value as Record<string, unknown> | undefined)?.[key], JSON.parse(text));
    const hooks = (node as { hooks?: unknown } | undefined)?.hooks;
    return Array.isArray(hooks) ? hooks.filter((name): name is string => typeof name === "string") : [];
  };
  /** `at` is asked after what was still to be written has been, which can move the node. */
  const setNames = (at: () => Path | undefined, hooks: string[]) => files(async () => {
    const node_path = at();
    if (node_path && canEdit()) await editOnce({ op: "set_hooks", node_path, hooks }, true);
  });
  const deleteThis = async (next: string | null | undefined, said: (name: string) => string) => {
    const id = editingId();
    const from = base();
    if (id === null || !from) return;
    const name = nameOf(id);
    const { deleted_as: deletedAs } = await host.layoutDelete({ id, expected_hash: from.hash });
    dropHistory(vaultKey, id);
    const left = layouts().filter((layout) => layout.spec.id !== id);
    if (state.activeLayoutId === id) setState("activeLayoutId", null);
    if (state.layoutRegistry) setState("layoutRegistry", { ...state.layoutRegistry, layouts: left });
    await goTo(next === undefined ? left[0]?.spec.id ?? null : next, said(name));
    setDeleted({ id, name, deletedAs });
  };
  const removeLayout = () => files(() => deleteThis(undefined, (name) => `${name} deleted.`));
  const bringBack = () => files(async () => {
    const gone = deleted();
    if (!gone) return;
    adopt(await host.layoutUndelete({ id: gone.id, deleted_as: gone.deletedAs }));
    setDeleted(null);
    await goTo(gone.id, `${gone.name} is back.`);
  });

  const canPutBack = () => {
    const first = opened();
    if (!first || !canEdit() || (first.id !== null && !documentOf(first.id))) return false;
    return editingId() !== first.id || (first.text !== null && base()?.text !== first.text);
  };
  /** The window as it was when the editor opened. Undo then goes back to what it replaced. */
  const putBack = () => files(async () => {
    const first = opened();
    if (!first || !canPutBack()) return;
    const back = "Back to how it was when you opened this.";
    // The file made for the changes goes with them. "Bring it back" keeps it.
    if (first.id === null && editingId() === made) return deleteThis(null, () => back);
    if (editingId() !== first.id) await goTo(first.id, back);
    const before = base()?.text;
    if (first.text === null || before === undefined || before === first.text) return;
    if (!await putText(first.text)) return;
    setUndoStack((stack) => [...stack, { before, after: first.text! }].slice(-HISTORY_LIMIT));
    setRedoStack([]);
    remember();
    setSaid(back);
  });
  /** A layout with a file, which a look needs. The built-in one gets its copy. */
  const ensureFile = () => files(async () => {
    if (editingId() !== null) return;
    dirty = true;
    await flush();
  });

  // The first read waits until the window has been measured.
  createEffect(on(() => size().w > 0 && size().h > 0, (measured) => {
    if (measured && !ready()) void load();
  }));
  // Someone else changed the file: show it as it is now. An edit in flight is checked by the core.
  createEffect(on(() => documentOf(editingId())?.hash, (hash) => {
    const from = base();
    if (hash && from && hash !== from.hash && !running && !dirty) {
      setUndoStack([]);
      setRedoStack([]);
      void load("This layout changed somewhere else, so it was read again.");
    }
  }, { defer: true }));
  onCleanup(() => void flush());

  return {
    editingId, tree, floats: () => plan().floats, ready, said, setSaid, problem, canEdit, deleted, layouts, nameOf, scale, changePlan,
    canUndo: () => undoStack().length > 0,
    canRedo: () => redoStack().length > 0,
    canPutBack, putBack, ensureFile, change, flush, undo: () => step("undo"), redo: () => step("redo"),
    goTo, add, duplicate, rename, removeLayout, bringBack, namesAt, setNames,
  };
}
