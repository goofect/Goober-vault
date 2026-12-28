import { createEffect, createMemo, createSignal, For, on, onCleanup, Show, untrack } from "solid-js";
import type {
  PanelViewState, QueryRow, SavedViewEdge, SavedViewField, SavedViewKind, SavedViewRequest, SavedViewSort, SavedViewSpec, SavedViewSource, SavedViewTree,
} from "../../host";
import { errorText, host } from "../../host";
import { openNote, state } from "../../state/vault";
import { followedNote } from "../editor/followed";
import { openFrom } from "../tabs/tabState";
import { QueryList } from "./QueryList";
import { rowMenu } from "./rowMenu";
import { QueryTable } from "./QueryTable";
import { QueryTree } from "./QueryTree";
import { fieldKey, fieldLabel } from "./viewField";
import { viewMenu } from "./viewMenu";
import { PanelNotice } from "../states/PanelNotice";
import { ColumnsIcon, FilterIcon, ListViewIcon, ResetIcon, SaveViewIcon, SortIcon, TableViewIcon } from "../icons";
import { IconButton } from "../icons/IconButton";

type ListOrTableView = Omit<SavedViewSpec, "kind"> & { kind: "list" | "table" };
type TreeView = Omit<SavedViewSpec, "kind" | "tree"> & {
  kind: "tree";
  tree: NonNullable<SavedViewSpec["tree"]>;
};
type RenderableView = ListOrTableView | TreeView;

type ReadyState = {
  status: "ready";
  view: RenderableView;
  rows: QueryRow[];
  edges: SavedViewEdge[];
  unchecked?: string[];
  availableFields: string[];
  defaultFields: SavedViewField[];
  defaultSort: SavedViewSort[];
  focusedNote: string | null;
  queryId: string;
  layoutId: string;
  panelId: string;
  loadKey: string;
  isInline: boolean;
  request: ViewRequest;
  nextCursor: string | null;
  loadingMore: boolean;
  updating: boolean;
  /** The typed text these rows were read with. */
  filter: string;
};

type PanelState =
  | { status: "loading" }
  | { status: "message"; text: string; viewKind?: SavedViewKind }
  | { status: "error"; text: string }
  | ReadyState;

const PAGE_SIZE = 100;
/** How long typing rests before the rows are read again. */
const FILTER_DELAY_MS = 150;

type PanelKind = "list" | "table" | "board" | "tree";
type PanelPreferences = Pick<PanelViewState, "fields" | "sort">;
/** Only device-local column and sort changes travel with a layout panel query. */
type ViewRequest = Pick<SavedViewRequest, "overrides">;

/** As many rows as are loaded now, up to the core's page limit. */
function loadedPageSize(rows: readonly QueryRow[]): number {
  return Math.min(1000, Math.max(PAGE_SIZE, rows.length));
}

function viewRequest(view: RenderableView): ViewRequest {
  return { overrides: { fields: view.fields, sort: view.sort } };
}

function panelViewId(source: unknown): string | null {
  if (!source || typeof source !== "object" || Array.isArray(source)) return null;
  const entries = Object.entries(source);
  return entries.length === 1 && entries[0][0] === "view" && typeof entries[0][1] === "string"
    ? entries[0][1]
    : null;
}

function inlineSource(source: unknown): SavedViewSource | null {
  if (source === "focus") return "focus";
  if (!source || typeof source !== "object" || Array.isArray(source)) return null;
  const entries = Object.entries(source);
  if (entries.length !== 1) return null;
  const [key, value] = entries[0];
  if (key === "focus" && value === true) return "focus";
  if (typeof value !== "string" || !value.trim()) return null;
  if (key === "folder") return { scope: "notes", schema: null, folder: value, tag: null, links_to: null, links_from: null, where: null };
  if (key === "tag") return { scope: "notes", schema: null, folder: null, tag: value, links_to: null, links_from: null, where: null };
  if (key === "schema") return { scope: "notes", schema: value, folder: null, tag: null, links_to: null, links_from: null, where: null };
  if (key === "expression") return { scope: "notes", schema: null, folder: null, tag: null, links_to: null, links_from: null, where: value };
  return null;
}

function sourceNeedsReference(source: SavedViewSource): boolean {
  if (source === "focus") return true;
  if (typeof source !== "object" || source === null) return false;
  return source.links_to !== null || source.links_from !== null;
}

function targetNoteId(target: unknown): string | null {
  if (target === null || typeof target !== "object" || Array.isArray(target)) return null;
  const note = (target as Record<string, unknown>).note;
  return typeof note === "string" && note.trim() ? note : null;
}

function isRenderableView(view: SavedViewSpec): view is RenderableView {
  return view.kind === "table" || view.kind === "list" || (view.kind === "tree" && view.tree !== null);
}

function isTreeView(view: RenderableView): view is TreeView {
  return view.kind === "tree";
}

function intrinsicName(): SavedViewField {
  return { file: "name" };
}

function withIdentityField(fields: readonly SavedViewField[]): SavedViewField[] {
  return fields.some((field) => typeof field !== "string" && field.file === "name")
    ? [...fields]
    : [intrinsicName(), ...fields];
}

function displayColumns(current: ReadyState): SavedViewField[] {
  const options: SavedViewField[] = [
    intrinsicName(),
    { file: "path" },
    { file: "modified" },
    ...current.availableFields,
    ...current.view.fields,
  ];
  const seen = new Set<string>();
  return options.filter((field) => {
    const key = fieldKey(field);
    if (seen.has(key)) return false;
    seen.add(key);
    return true;
  });
}

function fieldFromKey(fields: readonly SavedViewField[], key: string): SavedViewField | undefined {
  return fields.find((field) => fieldKey(field) === key);
}

function defaultPanelSort(): SavedViewSort[] {
  return [
    { field: { file: "name" }, dir: "asc" },
    { field: { file: "path" }, dir: "asc" },
  ];
}

function sortEntry(field: SavedViewField, dir: "asc" | "desc"): SavedViewSort {
  return { field, dir };
}

function sortField(sort: SavedViewSort): SavedViewField {
  return sort.field;
}

function safeViewId(name: string): string {
  const id = name.toLowerCase().replace(/[^a-z0-9_-]+/g, "-").replace(/^-+|-+$/g, "").slice(0, 128);
  return id || "view";
}

function mergeEdges(current: readonly SavedViewEdge[], added: readonly SavedViewEdge[]): SavedViewEdge[] {
  const merged = new Map<string, SavedViewEdge>();
  for (const edge of [...current, ...added]) {
    const key = JSON.stringify([edge.predicate, edge.source, edge.target]);
    const previous = merged.get(key);
    if (!previous) {
      merged.set(key, { ...edge, origins: [...edge.origins] });
    } else {
      merged.set(key, { ...previous, origins: [...new Set([...previous.origins, ...edge.origins])] });
    }
  }
  return [...merged.values()];
}

/** An open menu ends inside its panel, which would otherwise cut it off. */
function fitMenu(menu: HTMLDetailsElement) {
  const content = menu.querySelector<HTMLElement>(".saved-view-menu-content");
  const panel = menu.closest(".saved-view-panel");
  if (!content || !panel || !menu.open) return;
  const room = panel.getBoundingClientRect().bottom - content.getBoundingClientRect().top - 8;
  if (room > 0) content.style.maxHeight = `min(18rem, ${Math.max(96, room)}px)`;
}

/** Displays a saved or in-memory view in a declared workspace panel. */
export function SavedViewPanel(props: {
  layoutId: string;
  panelId: string;
  source: unknown;
  followFocus: boolean;
  kind?: PanelKind;
  name?: string;
  target?: unknown;
  tree?: SavedViewTree;
  getPanelPreferences?: () => PanelPreferences | null;
  onPanelPreferencesChange?: (value: PanelPreferences | null) => void;
}) {
  const [panelState, setPanelState] = createSignal<PanelState>({ status: "loading" });
  const [saveFormOpen, setSaveFormOpen] = createSignal(false);
  const [saveName, setSaveName] = createSignal("");
  const [saveId, setSaveId] = createSignal("");
  const [saving, setSaving] = createSignal(false);
  const [saveStatus, setSaveStatus] = createSignal<string | null>(null);
  const [controlError, setControlError] = createSignal<string | null>(null);
  /** A list drawn as a table, or a table as a list, without writing anything. */
  const [lookAs, setLookAs] = createSignal<"list" | "table" | null>(null);
  const [filterOpen, setFilterOpen] = createSignal(false);
  /** Narrows a list or table while the panel shows it. It is never saved. */
  const [filter, setFilter] = createSignal("");
  const asked = () => filter() ? { filter: filter() } : {};
  let typing: ReturnType<typeof setTimeout> | undefined;
  onCleanup(() => clearTimeout(typing));
  function typeFilter(value: string) {
    clearTimeout(typing);
    typing = setTimeout(() => setFilter(value.trim()), FILTER_DELAY_MS);
  }
  function closeFilter() {
    clearTimeout(typing);
    setFilterOpen(false);
    setFilter("");
  }
  // Another view or panel starts from its own kind; reading the same one again does not.
  createEffect(on(
    () => JSON.stringify([props.layoutId, props.panelId, props.source]),
    () => {
      setLookAs(null);
      closeFilter();
    },
    { defer: true },
  ));
  const panelViewKind = createMemo(() => {
    const current = panelState();
    if (current.status === "ready") return lookAs() ?? current.view.kind;
    if (current.status === "message") return current.viewKind;
    return undefined;
  });
  const hasPanelPreferences = createMemo(() => {
    const preferences = props.getPanelPreferences?.();
    return preferences !== undefined && preferences !== null;
  });
  let requestSequence = 0;
  let refreshSequence = 0;
  /** The index version the drawn rows were read at. */
  let readVersion = 0;
  /** Reads again when an index pass landed while something else was being read. */
  const catchUp = () => { if (state.indexVersion !== readVersion) void refresh(); };
  /** Bumped to start over when an index pass arrives and there are no rows to refresh. */
  const [reload, setReload] = createSignal(0);

  createEffect(() => {
    const layoutId = props.layoutId;
    const panelId = props.panelId;
    const source = props.source;
    const followFocus = props.followFocus;
    const panelTree = props.tree;
    const kind = props.kind ?? "list";
    const name = props.name ?? "View";
    const panelPreferences = props.getPanelPreferences?.() ?? null;
    const vaultKey = state.vaultKey;
    const focusedNote = followFocus ? followedNote() : null;
    const target = props.target;
    const pinnedNoteId = kind === "tree" && !followFocus ? targetNoteId(target) : null;
    const identityVersion = pinnedNoteId ? state.noteIdentityVersion : null;
    const loadKey = JSON.stringify([
      vaultKey, layoutId, panelId, kind, source, followFocus, focusedNote, target, identityVersion, panelTree, reload(),
    ]);
    const existing = untrack(panelState);
    if (existing.status === "ready" && existing.loadKey === loadKey) {
      const wantedFields = panelPreferences?.fields ?? existing.defaultFields;
      const wantedSort = panelPreferences?.sort ?? existing.defaultSort;
      if (JSON.stringify(existing.view.fields) === JSON.stringify(withIdentityField(wantedFields))
        && JSON.stringify(existing.view.sort) === JSON.stringify(wantedSort)) return;
    }
    const sequence = ++requestSequence;
    onCleanup(() => {
      if (sequence === requestSequence) requestSequence += 1;
    });

    if (!vaultKey) {
      setPanelState({ status: "message", text: "Open a vault to show this view." });
      return;
    }
    if (!layoutId || !panelId) {
      setPanelState({ status: "message", text: "This layout panel is unavailable." });
      return;
    }

    setPanelState({ status: "loading" });
    setSaveFormOpen(false);
    setSaveStatus(null);
    setControlError(null);
    void (async () => {
      try {
        let referenceNote = focusedNote;
        if (kind === "tree" && !followFocus && target !== undefined) {
          if (!pinnedNoteId) {
            setPanelState({ status: "message", text: "This tree target is invalid." });
            return;
          }
          try {
            referenceNote = await host.noteIdentityPath(pinnedNoteId);
          } catch {
            referenceNote = null;
          }
          if (sequence !== requestSequence
            || state.vaultKey !== vaultKey
            || state.noteIdentityVersion !== identityVersion) return;
          if (!referenceNote) {
            setPanelState({ status: "message", text: "Pinned note unavailable. Relink this panel in the layout." });
            return;
          }
        }
        const needsReference = source === "focus"
          || (source && typeof source === "object" && !Array.isArray(source) && Object.hasOwn(source, "focus"));
        if (!followFocus && needsReference && !referenceNote) {
          setPanelState({ status: "message", text: "This source needs a reference note." });
          return;
        }
        if (needsReference && !referenceNote) {
          setPanelState({ status: "message", text: "Open a note to show this panel." });
          return;
        }

        const savedId = panelViewId(source);
        let view: SavedViewSpec;
        const isInline = savedId === null;
        if (savedId) {
          const document = await host.savedViewRead(savedId);
          if (sequence !== requestSequence) return;
          view = document.view;
          if (view.id !== savedId) {
            setPanelState({ status: "error", text: "The saved view response did not match the requested ID." });
            return;
          }
        } else {
          const viewSource = inlineSource(source);
          if (!viewSource) {
            setPanelState({ status: "message", text: "This panel source is invalid." });
            return;
          }
          view = {
            id: panelId,
            name,
            kind: kind as SavedViewKind,
            source: viewSource,
            fields: [],
            sort: [],
            group_by: null,
            column_field: null,
            tree: kind === "tree" ? panelTree ?? null : null,
            edge_predicates: [],
            rules: [],
            on_drop: null,
            on_connect: null,
          };
        }
        if (!isRenderableView(view)) {
          setPanelState({ status: "message", text: view.kind === "graph" ? "Open this view in a canvas panel." : `The ${view.kind} view renderer is not available yet.`, viewKind: view.kind });
          return;
        }
        if (sourceNeedsReference(view.source)) {
          if (!referenceNote && !followFocus) {
            setPanelState({ status: "message", text: "This saved view needs a reference note. Enable follow focus for this panel." });
            return;
          }
          if (!referenceNote) {
            setPanelState({ status: "message", text: "Open a note to show this saved view." });
            return;
          }
        }
        if (view.kind === "tree" && referenceNote === null) {
          setPanelState({
            status: "message",
            text: "This tree view needs a reference note.",
          });
          return;
        }
        const queryFocusedNote = referenceNote;
        const defaultSort = isInline && (view.kind === "list" || view.kind === "table")
          ? defaultPanelSort()
          : [...view.sort];
        const defaultsForRequest: PanelPreferences = {
          fields: view.fields.length ? [...view.fields] : [],
          sort: defaultSort,
        };
        const requestedPreferences = panelPreferences ?? defaultsForRequest;
        const request: ViewRequest = panelPreferences
          ? { overrides: { fields: [...panelPreferences.fields], sort: [...panelPreferences.sort] } }
          : {};
        // Past an `await`, so typing does not start the whole load over.
        const narrowed = filter();
        const version = untrack(() => state.indexVersion);
        const result = await host.layoutPanelViewRun({
          layout_id: layoutId,
          panel_id: panelId,
          focused_note: queryFocusedNote,
          cursor: null,
          page_size: PAGE_SIZE,
          ...request,
          ...(narrowed ? { filter: narrowed } : {}),
        });
        if (sequence !== requestSequence) return;
        if (result.view_id !== view.id) {
          setPanelState({ status: "error", text: "The saved view result did not match the requested ID." });
          return;
        }
        const effectiveView = {
          ...view,
          fields: withIdentityField(result.fields),
          sort: requestedPreferences.sort,
        } as RenderableView;
        setPanelState({
          status: "ready",
          view: effectiveView,
          rows: result.page.rows,
          edges: result.edges,
          unchecked: result.unchecked,
          availableFields: result.available_fields,
          defaultFields: withIdentityField(result.default_fields),
          defaultSort,
          focusedNote: queryFocusedNote,
          queryId: view.id,
          layoutId,
          panelId,
          loadKey,
          isInline,
          request,
          nextCursor: result.page.next_cursor,
          loadingMore: false,
          updating: false,
          filter: narrowed,
        });
        readVersion = version;
        catchUp();
      } catch (error: unknown) {
        if (sequence === requestSequence) {
          setPanelState({ status: "error", text: `View could not be loaded: ${errorText(error)}` });
        }
      }
    })();
  });

  createEffect(on(() => state.indexVersion, () => void refresh(), { defer: true }));

  /** Runs the drawn request again, with no loading state in between. */
  async function refresh() {
    const current = panelState();
    if (current.status !== "ready") return void setReload((count) => count + 1);
    // A change or page under way reads again when it ends.
    if (current.updating || current.loadingMore) return;
    const version = state.indexVersion;
    const sequence = requestSequence;
    const mine = ++refreshSequence;
    const stale = () => sequence !== requestSequence || mine !== refreshSequence || panelState() !== current;
    try {
      const result = await host.layoutPanelViewRun({
        layout_id: current.layoutId,
        panel_id: current.panelId,
        focused_note: current.focusedNote,
        cursor: null,
        page_size: loadedPageSize(current.rows),
        ...current.request,
        ...(current.filter ? { filter: current.filter } : {}),
      });
      if (stale()) return;
      readVersion = version;
      const next = {
        rows: result.page.rows,
        edges: result.edges,
        unchecked: result.unchecked,
        availableFields: result.available_fields,
        nextCursor: result.page.next_cursor,
      };
      const drawn = {
        rows: current.rows,
        edges: current.edges,
        unchecked: current.unchecked,
        availableFields: current.availableFields,
        nextCursor: current.nextCursor,
      };
      // Only a change is drawn.
      if (JSON.stringify(next) !== JSON.stringify(drawn)) setPanelState({ ...current, ...next });
    } catch (error: unknown) {
      if (!stale()) setPanelState({ status: "error", text: `View could not be loaded: ${errorText(error)}` });
    }
  }

  async function loadMore(current: ReadyState) {
    const sequence = requestSequence;
    const focusedNote = current.focusedNote;
    if (current.nextCursor === null || current.loadingMore || current.updating) return;
    setPanelState({ ...current, loadingMore: true });
    try {
      const result = await host.layoutPanelViewRun({
        layout_id: current.layoutId,
        panel_id: current.panelId,
        focused_note: focusedNote,
        cursor: current.nextCursor,
        page_size: PAGE_SIZE,
        ...current.request,
        ...(current.filter ? { filter: current.filter } : {}),
      });
      if (sequence !== requestSequence) return;
      if (result.view_id !== current.queryId) {
        setPanelState({ status: "error", text: "The saved view result did not match the requested ID." });
        return;
      }
      setPanelState({
        ...current,
        rows: [...current.rows, ...result.page.rows],
        edges: mergeEdges(current.edges, result.edges),
        unchecked: result.unchecked,
        availableFields: [...new Set([...current.availableFields, ...result.available_fields])],
        nextCursor: result.page.next_cursor,
        loadingMore: false,
      });
      catchUp();
    } catch (error: unknown) {
      if (sequence !== requestSequence) return;
      // A page cut from rows that have since changed is asked for again, not reported.
      if (state.indexVersion !== readVersion) {
        setPanelState({ ...current, loadingMore: false });
        void refresh();
      } else {
        setPanelState({ status: "error", text: `More entries could not be loaded: ${errorText(error)}` });
      }
    }
  }

  async function updateView(
    current: ReadyState,
    update: Partial<Pick<SavedViewSpec, "fields" | "sort">>,
  ) {
    if (current.updating) return;
    const view = { ...current.view, ...update } as RenderableView;
    const sequence = ++requestSequence;
    setControlError(null);
    const request = viewRequest(view);
    const narrowed = filter();
    setPanelState({ ...current, view, request, updating: true, loadingMore: false });
    const version = state.indexVersion;
    try {
      const result = await host.layoutPanelViewRun({
        layout_id: current.layoutId,
        panel_id: current.panelId,
        focused_note: current.focusedNote,
        cursor: null,
        page_size: loadedPageSize(current.rows),
        ...request,
        ...asked(),
      });
      if (sequence !== requestSequence) return;
      if (result.view_id !== current.queryId) {
        throw new Error("The saved view result did not match the requested ID.");
      }
      setPanelState({
        ...current,
        view: { ...view, fields: withIdentityField(result.fields) } as RenderableView,
        rows: result.page.rows,
        edges: result.edges,
        unchecked: result.unchecked,
        availableFields: result.available_fields,
        request,
        nextCursor: result.page.next_cursor,
        loadingMore: false,
        updating: false,
        filter: narrowed,
      });
      readVersion = version;
      catchUp();
      props.onPanelPreferencesChange?.({ fields: [...view.fields], sort: [...view.sort] });
    } catch (error: unknown) {
      if (sequence === requestSequence) {
        setPanelState({ ...current, updating: false });
        setControlError(`View settings could not be applied: ${errorText(error)}`);
        catchUp();
      }
    }
  }

  async function saveAsView(current: ReadyState) {
    const name = saveName().trim();
    const id = saveId().trim();
    if (!name || !id || state.readOnly || saving()) return;
    setSaving(true);
    setSaveStatus(null);
    setControlError(null);
    try {
      const saved = await host.layoutPanelViewSave({
        layout_id: current.layoutId,
        panel_id: current.panelId,
        id,
        name,
        fields: withIdentityField(current.view.fields),
        sort: current.view.sort.length || !current.isInline ? current.view.sort : defaultPanelSort(),
        ...(lookAs() && lookAs() !== current.view.kind ? { kind: lookAs()! } : {}),
      });
      setSaveStatus(`Saved ${saved.view.id}.json`);
      setSaveFormOpen(false);
    } catch (error: unknown) {
      setControlError(`View could not be saved: ${errorText(error)}`);
    } finally {
      setSaving(false);
    }
  }

  function toggleColumn(current: ReadyState, field: SavedViewField, enabled: boolean) {
    if (typeof field !== "string" && field.file === "name") return;
    const key = fieldKey(field);
    const fields = enabled
      ? [...current.view.fields.filter((candidate) => fieldKey(candidate) !== key), field]
      : current.view.fields.filter((candidate) => fieldKey(candidate) !== key);
    void updateView(current, { fields: withIdentityField(fields) });
  }

  function moveColumn(current: ReadyState, index: number, step: -1 | 1) {
    const fields = [...current.view.fields];
    const target = index + step;
    const identityIndex = fields.findIndex((field) => typeof field !== "string" && field.file === "name");
    if (index < 0 || target < 0 || target >= fields.length || target === identityIndex) return;
    if (identityIndex >= 0 && index === identityIndex) return;
    [fields[index], fields[target]] = [fields[target], fields[index]];
    void updateView(current, { fields });
  }

  function updateSort(current: ReadyState, key: string) {
    const options = displayColumns(current);
    const field = fieldFromKey(options, key);
    const direction = current.view.sort[0]?.dir ?? "asc";
    const sort = field
      ? [
          sortEntry(field, direction),
          ...(typeof field !== "string" && field.file === "name"
            ? [{ field: { file: "path" as const }, dir: "asc" as const }]
            : []),
        ]
      : current.isInline ? defaultPanelSort() : [];
    void updateView(current, { sort });
  }

  function updateSortDirection(current: ReadyState, direction: "asc" | "desc") {
    const sort = current.view.sort.length ? [...current.view.sort] : defaultPanelSort();
    sort[0] = { ...sort[0], dir: direction };
    void updateView(current, { sort });
  }

  function resetPanelPreferences(current: ReadyState) {
    if (current.updating) return;
    if (JSON.stringify(current.view.fields) === JSON.stringify(withIdentityField(current.defaultFields))
      && JSON.stringify(current.view.sort) === JSON.stringify(current.defaultSort)) {
      props.onPanelPreferencesChange?.(null);
      return;
    }
    const view = { ...current.view, fields: [...current.defaultFields], sort: [...current.defaultSort] } as RenderableView;
    const sequence = ++requestSequence;
    setControlError(null);
    // With no overrides, the core reads the saved view or layout panel defaults from disk.
    const request: ViewRequest = {};
    const narrowed = filter();
    setPanelState({ ...current, view, request, updating: true, loadingMore: false });
    const version = state.indexVersion;
    void host.layoutPanelViewRun({
      layout_id: current.layoutId,
      panel_id: current.panelId,
      focused_note: current.focusedNote,
      cursor: null,
      page_size: loadedPageSize(current.rows),
      ...request,
      ...asked(),
    }).then((result) => {
      if (sequence !== requestSequence) return;
      if (result.view_id !== current.queryId) throw new Error("The saved view result did not match the requested ID.");
      setPanelState({
        ...current,
        view: { ...view, fields: withIdentityField(result.fields) } as RenderableView,
        rows: result.page.rows,
        edges: result.edges,
        unchecked: result.unchecked,
        availableFields: result.available_fields,
        request,
        nextCursor: result.page.next_cursor,
        loadingMore: false,
        updating: false,
        filter: narrowed,
      });
      readVersion = version;
      catchUp();
      props.onPanelPreferencesChange?.(null);
    }).catch((error: unknown) => {
      if (sequence === requestSequence) {
        setPanelState({ ...current, updating: false });
        setControlError(`View settings could not be applied: ${errorText(error)}`);
        catchUp();
      }
    });
  }

  // Reads the rows again when the typed text differs from the text they were read with. Another
  // request in flight finishes first, then this runs.
  createEffect(() => {
    const wanted = filter();
    const current = panelState();
    if (current.status !== "ready" || current.updating || current.loadingMore || current.filter === wanted) return;
    untrack(() => void narrow(current, wanted));
  });

  async function narrow(current: ReadyState, wanted: string) {
    const sequence = ++requestSequence;
    setControlError(null);
    const version = state.indexVersion;
    try {
      const result = await host.layoutPanelViewRun({
        layout_id: current.layoutId,
        panel_id: current.panelId,
        focused_note: current.focusedNote,
        cursor: null,
        page_size: PAGE_SIZE,
        ...current.request,
        ...(wanted ? { filter: wanted } : {}),
      });
      if (sequence !== requestSequence || panelState() !== current) return;
      setPanelState({
        ...current,
        rows: result.page.rows,
        edges: result.edges,
        unchecked: result.unchecked,
        nextCursor: result.page.next_cursor,
        filter: wanted,
      });
      readVersion = version;
      catchUp();
    } catch (error: unknown) {
      if (sequence === requestSequence) setControlError(`Entries could not be filtered: ${errorText(error)}`);
    }
  }

  /** The ready view. It is built once for a load, then changed in place, so that new rows,
   *  pages and columns keep the scroll position and open menus. */
  function readyView() {
    const current = createMemo<ReadyState>((previous) => {
      const next = panelState();
      return next.status === "ready" ? next : previous;
    }, panelState() as ReadyState);
    const view = createMemo(() => current().view);
    /** The view as a list or table, or nothing for a tree. */
    const flat = createMemo(() => {
      const drawn = view();
      return drawn.kind === "list" || drawn.kind === "table"
        ? { ...drawn, kind: lookAs() ?? drawn.kind } as ListOrTableView
        : null;
    });
    const options = createMemo(() => displayColumns(current()));
    const optionKeys = createMemo(() => options().map(fieldKey));
    const renderer = () => {
      if (flat()?.kind === "table") {
        return <QueryTable view={flat()!} rows={current().rows} onOpenEntry={(row, event) => void openFrom(event, () => openNote(row.note))} />;
      }
      if (flat()) {
        return <QueryList view={flat()!} rows={current().rows} onOpenEntry={(row, event) => void openFrom(event, () => openNote(row.note))} />;
      }
      const tree = view();
      return isTreeView(tree) ? <QueryTree
        view={view() as TreeView}
        rows={current().rows}
        edges={current().edges}
        focusedNote={current().focusedNote}
        onOpenEntry={(row, event) => void openFrom(event, () => openNote(row.note))}
      /> : null;
    };

    return (
      <section class="saved-view-panel" aria-label={view().name}>
        <Show when={current().unchecked?.length}>
          <p class="saved-view-unchecked" role="status">
            Not shown, because the filter could not judge them: {current().unchecked!.join(", ")}
          </p>
        </Show>
        <Show when={flat()}>
          <header class="saved-view-toolbar" aria-label="View controls">
            <details ref={viewMenu} class="saved-view-menu" onToggle={(event) => fitMenu(event.currentTarget)}>
              <summary class="icon-button" aria-label="Columns" data-tip="Columns"><ColumnsIcon aria-hidden="true" /></summary>
              <div class="saved-view-menu-content">
                <fieldset>
                  <legend>Visible columns</legend>
                  {/* By key, so that a box stays itself, with its focus, when the view is read again. */}
                  <For each={optionKeys()}>{(key) => {
                    const field = fieldFromKey(options(), key)!;
                    const identity = key === "file:name";
                    return (
                      <label>
                        <input
                          type="checkbox"
                          checked={identity || view().fields.some((selected) => fieldKey(selected) === key)}
                          disabled={identity || current().updating}
                          onChange={(event) => toggleColumn(current(), field, event.currentTarget.checked)}
                        />
                        {fieldLabel(field)}
                      </label>
                    );
                  }}</For>
                </fieldset>
                <fieldset>
                  <legend>Column order</legend>
                  <For each={view().fields.map(fieldKey)}>{(key, index) => {
                    const field = fieldFromKey(view().fields, key)!;
                    const identity = key === "file:name";
                    return (
                      <div class="saved-view-column-order">
                        <span>{fieldLabel(field)}</span>
                        <button
                          type="button"
                          aria-label={`Move ${fieldLabel(field)} earlier`}
                          disabled={identity || current().updating || index() <= 1}
                          onClick={() => moveColumn(current(), index(), -1)}
                        >↑</button>
                        <button
                          type="button"
                          aria-label={`Move ${fieldLabel(field)} later`}
                          disabled={identity || current().updating || index() >= view().fields.length - 1}
                          onClick={() => moveColumn(current(), index(), 1)}
                        >↓</button>
                      </div>
                    );
                  }}</For>
                </fieldset>
              </div>
            </details>
            <details ref={viewMenu} class="saved-view-menu" onToggle={(event) => fitMenu(event.currentTarget)}>
              <summary class="icon-button" aria-label="Sort" data-tip="Sort"><SortIcon aria-hidden="true" /></summary>
              <div class="saved-view-menu-content">
                <label>
                  Sort rows by
                  <select
                    aria-label="Sort rows by"
                    value={view().sort[0] ? fieldKey(sortField(view().sort[0])) : current().isInline ? "file:name" : ""}
                    disabled={current().updating}
                    onChange={(event) => updateSort(current(), event.currentTarget.value)}
                  >
                    <option value="">Default order</option>
                    <For each={optionKeys()}>{(key) => (
                      <option value={key}>{fieldLabel(fieldFromKey(options(), key)!)}</option>
                    )}</For>
                  </select>
                </label>
                <label>
                  Direction
                  <select
                    aria-label="Sort direction"
                    value={view().sort[0]?.dir ?? "asc"}
                    disabled={current().updating}
                    onChange={(event) => updateSortDirection(current(), event.currentTarget.value as "asc" | "desc")}
                  >
                    <option value="asc">Ascending</option>
                    <option value="desc">Descending</option>
                  </select>
                </label>
              </div>
            </details>
            <IconButton
              label="Filter"
              icon={FilterIcon}
              pressed={filterOpen()}
              press={() => (filterOpen() ? closeFilter() : setFilterOpen(true))}
            />
            <IconButton
              label={flat()?.kind === "list" ? "Show as table" : "Show as list"}
              icon={flat()?.kind === "list" ? TableViewIcon : ListViewIcon}
              press={() => setLookAs(flat()?.kind === "list" ? "table" : "list")}
            />
            <IconButton
              label="Reset columns"
              icon={ResetIcon}
              disabled={current().updating
                || (!hasPanelPreferences()
                  && JSON.stringify(view().fields) === JSON.stringify(withIdentityField(current().defaultFields))
                  && JSON.stringify(view().sort) === JSON.stringify(current().defaultSort))}
              press={() => resetPanelPreferences(current())}
            />
            <IconButton
              class="saved-view-save-button"
              label="Save as view"
              icon={SaveViewIcon}
              disabled={state.readOnly || current().updating}
              press={() => {
                setSaveName(view().name);
                setSaveId(safeViewId(view().name));
                setSaveStatus(null);
                setControlError(null);
                setSaveFormOpen(true);
              }}
            />
            <Show when={saveStatus()}>{(status) => <span role="status">{status()}</span>}</Show>
            <Show when={controlError()}>{(message) => <span role="alert">{message()}</span>}</Show>
          </header>
          <Show when={saveFormOpen()}>
            <form class="saved-view-save-form" onSubmit={(event) => { event.preventDefault(); void saveAsView(current()); }}>
              <label>
                View name
                <input aria-label="View name" value={saveName()} onInput={(event) => setSaveName(event.currentTarget.value)} />
              </label>
              <label>
                View ID
                <input aria-label="View ID" value={saveId()} onInput={(event) => setSaveId(event.currentTarget.value)} />
              </label>
              <button type="submit" disabled={saving() || state.readOnly || !saveName().trim() || !saveId().trim()}>
                {saving() ? "Saving…" : "Save view"}
              </button>
              <button type="button" disabled={saving()} onClick={() => setSaveFormOpen(false)}>Cancel</button>
            </form>
          </Show>
        </Show>
        {/* A newly typed filter is a new search, which starts at the top. */}
        <Show when={JSON.stringify([flat()?.kind ?? "tree", current().filter])} keyed>
          {(_drawn) => renderer()}
        </Show>
        <Show when={current().nextCursor !== null}>
          <button
            class="saved-view-load-more"
            type="button"
            disabled={current().loadingMore || current().updating}
            onClick={() => void loadMore(current())}
          >
            {current().loadingMore ? "Loading…" : "Load more entries"}
          </button>
        </Show>
      </section>
    );
  }

  /** A load for the ready view, or the state to say something about. Only a change rebuilds. */
  const stage = createMemo(() => {
    const current = panelState();
    return current.status === "ready" ? current.loadKey : current;
  });
  const content = createMemo(() => {
    const current = stage();
    if (typeof current === "string") return untrack(readyView);
    if (current.status === "loading") return <PanelNotice kind="loading" text="Loading view…" />;
    if (current.status === "message") return <PanelNotice kind="empty" text={current.text} />;
    return <PanelNotice kind="error" text={current.text} retry={() => setReload((count) => count + 1)} />;
  });

  return (
    <div
      ref={rowMenu}
      class="saved-view-panel-host"
      data-view-kind={panelViewKind()}
    >
      {/* Outside the drawn view, which another load replaces. */}
      <Show when={filterOpen() && (panelViewKind() === "list" || panelViewKind() === "table")}>
        <div class="saved-view-save-form" role="search">
          <input
            type="search"
            aria-label="Filter entries"
            maxLength={256}
            value={untrack(filter)}
            ref={(input) => queueMicrotask(() => input.focus())}
            onInput={(event) => typeFilter(event.currentTarget.value)}
            onKeyDown={(event) => { if (event.key === "Escape") closeFilter(); }}
          />
        </div>
      </Show>
      {content()}
    </div>
  );
}
