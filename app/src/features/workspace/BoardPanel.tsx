import { createEffect, createMemo, createSignal, on, onCleanup, Show, untrack } from "solid-js";
import type { QueryRow, SavedViewField, SavedViewGroup, SavedViewResult } from "../../host";
import { errorText, host } from "../../host";
import { openNote, state } from "../../state/vault";
import { followedNote } from "../editor/followed";
import { BoardColumns, boardGrouping, keptColumns, mergeBoardGroups } from "../views/QueryBoard";
import { rowMenu } from "../views/rowMenu";
import { createCardMoves, movableField, writeCardMove } from "../views/boardDrag";
import { PanelNotice } from "../states/PanelNotice";

type PanelState =
  | { status: "loading" }
  | { status: "message"; text: string }
  | { status: "error"; text: string }
  | {
    status: "ready";
    fields: SavedViewField[];
    groups: SavedViewGroup[];
    rows: QueryRow[];
    focusedNote: string | null;
    nextCursor: string | null;
    loadingMore: boolean;
    viewId: string;
    /** What the columns stand for, as the view declares it. */
    grouping: string;
    /** The view declares a drop that this board's columns can give a value to. */
    movable: boolean;
  };

const PAGE_SIZE = 100;

function groupLabel(value: unknown): string {
  if (value === null || value === undefined) return "No value";
  if (Array.isArray(value)) return value.map(groupLabel).join(", ");
  if (typeof value === "object") return JSON.stringify(value) ?? String(value);
  return String(value);
}

function mergeRows(current: readonly QueryRow[], added: readonly QueryRow[]): QueryRow[] {
  const seen = new Set(current.map((row) => row.entity_id));
  const rows = [...current];
  for (const row of added) {
    if (!seen.has(row.entity_id)) {
      seen.add(row.entity_id);
      rows.push(row);
    }
  }
  return rows;
}

function withIdentityField(fields: readonly SavedViewField[]): SavedViewField[] {
  return fields.some((field) => typeof field !== "string" && field.file === "name")
    ? [...fields]
    : [{ file: "name" }, ...fields];
}

function rowsForGroup(group: SavedViewGroup, byId: ReadonlyMap<string, QueryRow>): QueryRow[] {
  return group.entity_ids.flatMap((id) => {
    const row = byId.get(id);
    return row ? [row] : [];
  });
}

/** Renders a declared board view. The core owns grouping and returns page-safe entity rows. */
export function BoardPanel(props: {
  layoutId: string;
  panelId: string;
  name: string;
  followFocus: boolean;
}) {
  const [panel, setPanel] = createSignal<PanelState>({ status: "loading" });
  let requestSequence = 0;
  const [moveStatus, setMoveStatus] = createSignal<string | null>(null);
  createEffect(on(() => state.vaultKey, () => setMoveStatus(null), { defer: true }));
  /** Bumped to read the board again after it could not be read. */
  const [reload, setReload] = createSignal(0);

  /** The last index pass that the drawn rows were read after. */
  let readVersion = 0;
  let refreshSequence = 0;

  async function read(layoutId: string, panelId: string, focusedNote: string | null, pageSize: number) {
    const result: SavedViewResult = await host.layoutPanelViewRun({
      layout_id: layoutId,
      panel_id: panelId,
      focused_note: focusedNote,
      cursor: null,
      page_size: pageSize,
    });
    // The result names the view but not its grouping or drop; an unreadable view moves nothing.
    const view = await host.savedViewRead(result.view_id).then((document) => document.view, () => null);
    return {
      status: "ready" as const,
      fields: withIdentityField(result.fields),
      groups: result.groups,
      rows: result.page.rows,
      focusedNote,
      nextCursor: result.page.next_cursor,
      loadingMore: false,
      viewId: result.view_id,
      grouping: view ? boardGrouping(view) : result.view_id,
      movable: view !== null && movableField(view) !== null,
    };
  }

  createEffect(() => {
    const layoutId = props.layoutId;
    const panelId = props.panelId;
    const vaultKey = state.vaultKey;
    const focusedNote = props.followFocus ? followedNote() : null;
    reload();
    const sequence = ++requestSequence;
    onCleanup(() => {
      if (sequence === requestSequence) requestSequence += 1;
    });

    if (!vaultKey) {
      setPanel({ status: "message", text: "Open a vault to show this board." });
      return;
    }
    if (!layoutId || !panelId) {
      setPanel({ status: "message", text: "This board panel is unavailable." });
      return;
    }

    setPanel({ status: "loading" });
    const version = untrack(() => state.indexVersion);
    void read(layoutId, panelId, focusedNote, PAGE_SIZE).then((next) => {
      if (sequence !== requestSequence) return;
      readVersion = version;
      setPanel(next);
      // A pass that landed during the load may have changed what was read.
      if (state.indexVersion !== readVersion) void refresh();
    }).catch((error: unknown) => {
      if (sequence === requestSequence) {
        setPanel({ status: "error", text: `Board could not be loaded: ${errorText(error)}` });
      }
    });
  });

  createEffect(on(() => state.indexVersion, () => void refresh(), { defer: true }));

  /** Reads the loaded rows again with the board left on screen, so it keeps its place. */
  async function refresh() {
    const current = panel();
    // A load or page under way reads again when it ends.
    if (current.status === "loading" || (current.status === "ready" && current.loadingMore)) return;
    if (current.status !== "ready") return void setReload((count) => count + 1);
    const version = state.indexVersion;
    const sequence = requestSequence;
    const mine = ++refreshSequence;
    const stale = () => sequence !== requestSequence || mine !== refreshSequence || panel() !== current;
    try {
      // As many rows as are loaded now, up to the core's page limit.
      const next = await read(props.layoutId, props.panelId, current.focusedNote, Math.min(1000, Math.max(PAGE_SIZE, current.rows.length)));
      if (stale()) return;
      readVersion = version;
      setPanel(next);
    } catch (error: unknown) {
      if (!stale()) setPanel({ status: "error", text: `Board could not be loaded: ${errorText(error)}` });
    }
  }

  const columns = keptColumns(createMemo(() => {
    const current = panel();
    if (current.status !== "ready") return [];
    const byId = new Map(current.rows.map((row) => [row.entity_id, row]));
    return current.groups.map((group) => ({
      value: group.value,
      label: groupLabel(group.value),
      count: group.entity_ids.length,
      rows: rowsForGroup(group, byId),
    }));
  }), () => {
    const current = panel();
    return current.status === "ready" ? current.grouping : "";
  });
  const ready = createMemo(() => {
    const current = panel();
    return current.status === "ready" ? current : undefined;
  });
  const message = createMemo(() => {
    const current = panel();
    return current.status === "message" ? current.text : undefined;
  });
  const error = createMemo(() => {
    const current = panel();
    return current.status === "error" ? current.text : undefined;
  });

  const board = () => `${props.layoutId}/${props.panelId}`;
  const moves = createCardMoves(board, columns, () => {
    const current = ready();
    if (!current?.movable || state.readOnly) return undefined;
    return (row, value) => void writeCardMove(current.viewId, row, value).then(setMoveStatus);
  });

  async function loadMore(current: Extract<PanelState, { status: "ready" }>) {
    if (current.loadingMore || current.nextCursor === null) return;
    const sequence = requestSequence;
    setPanel({ ...current, loadingMore: true });
    // A pass that lands during this page is not drawn until the page is in.
    const changed = () => state.indexVersion !== readVersion;
    try {
      const result = await host.layoutPanelViewRun({
        layout_id: props.layoutId,
        panel_id: props.panelId,
        focused_note: current.focusedNote,
        cursor: current.nextCursor,
        page_size: PAGE_SIZE,
      });
      if (sequence !== requestSequence) return;
      if (result.view_id !== current.viewId) {
        setPanel({ status: "error", text: "The board result did not match the requested view." });
        return;
      }
      setPanel({
        ...current,
        fields: result.fields.length ? withIdentityField(result.fields) : current.fields,
        groups: mergeBoardGroups(current.groups, result.groups),
        rows: mergeRows(current.rows, result.page.rows),
        nextCursor: result.page.next_cursor,
        loadingMore: false,
      });
      if (changed()) void refresh();
    } catch (error: unknown) {
      if (sequence !== requestSequence) return;
      // A page cut from rows that have since changed is asked for again, not reported.
      if (changed()) {
        setPanel({ ...current, loadingMore: false });
        void refresh();
      } else {
        setPanel({ status: "error", text: `More entries could not be loaded: ${errorText(error)}` });
      }
    }
  }

  return (
    <section ref={rowMenu} class="workspace-board-shell" aria-label={props.name}>
      <Show when={panel().status === "loading"}>
        <PanelNotice kind="loading" class="workspace-board-status" text="Loading board…" />
      </Show>
      <Show when={message()}>
        {(text) => <PanelNotice kind="empty" class="workspace-board-status" text={text()} />}
      </Show>
      <Show when={error()}>
        {(text) => <PanelNotice kind="error" class="workspace-board-status" text={text()} retry={() => setReload((count) => count + 1)} />}
      </Show>
      <Show when={moveStatus()}>
        {(text) => <p class="workspace-board-status" role="status">{text()}</p>}
      </Show>
      <Show when={ready()}>
        {(current) => (
          <>
            <Show when={columns().length > 0} fallback={<PanelNotice kind="empty" class="workspace-board-status" text="No entries." />}>
              <BoardColumns
                name={props.name}
                columns={columns()}
                fields={current().fields}
                partial={current().nextCursor !== null}
                onOpenEntry={(row) => void openNote(row.note)}
                board={board()}
                moves={moves}
              />
            </Show>
            <Show when={current().nextCursor !== null}>
              <button
                class="workspace-board-load-more"
                type="button"
                disabled={current().loadingMore}
                onClick={() => void loadMore(current())}
              >{current().loadingMore ? "Loading…" : "Load more entries"}</button>
            </Show>
          </>
        )}
      </Show>
    </section>
  );
}
