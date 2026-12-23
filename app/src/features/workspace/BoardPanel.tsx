import { createEffect, createMemo, createSignal, on, onCleanup, Show } from "solid-js";
import type { QueryRow, SavedViewField, SavedViewGroup, SavedViewResult } from "../../host";
import { errorText, host } from "../../host";
import { openNote, state } from "../../state/vault";
import { BoardColumns, mergeBoardGroups } from "../views/QueryBoard";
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
    indexVersion: number;
    viewId: string;
    /** The view declares a drop that this board's columns can give a value to. */
    movable: boolean;
  };

const PAGE_SIZE = 100;

function groupKey(value: unknown): string {
  return JSON.stringify(value) ?? String(value);
}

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

  createEffect(() => {
    const layoutId = props.layoutId;
    const panelId = props.panelId;
    const vaultKey = state.vaultKey;
    const focusedNote = props.followFocus ? state.current : null;
    const indexVersion = state.indexVersion;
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
    void host.layoutPanelViewRun({
      layout_id: layoutId,
      panel_id: panelId,
      focused_note: focusedNote,
      cursor: null,
      page_size: PAGE_SIZE,
    }).then(async (result: SavedViewResult) => {
      // The result names the view but not its drop; an unreadable view moves nothing.
      const movable = await host.savedViewRead(result.view_id).then((document) => movableField(document.view) !== null, () => false);
      if (sequence !== requestSequence) return;
      setPanel({
        status: "ready",
        fields: withIdentityField(result.fields),
        groups: result.groups,
        rows: result.page.rows,
        focusedNote,
        nextCursor: result.page.next_cursor,
        loadingMore: false,
        indexVersion,
        viewId: result.view_id,
        movable,
      });
    }).catch((error: unknown) => {
      if (sequence === requestSequence) {
        setPanel({ status: "error", text: `Board could not be loaded: ${errorText(error)}` });
      }
    });
  });

  const columns = createMemo(() => {
    const current = panel();
    if (current.status !== "ready") return [];
    const byId = new Map(current.rows.map((row) => [row.entity_id, row]));
    return current.groups.map((group) => ({
      key: groupKey(group.value),
      value: group.value,
      label: groupLabel(group.value),
      count: group.entity_ids.length,
      rows: rowsForGroup(group, byId),
    }));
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
      if (state.indexVersion !== current.indexVersion) return;
      setPanel({
        ...current,
        fields: result.fields.length ? withIdentityField(result.fields) : current.fields,
        groups: mergeBoardGroups(current.groups, result.groups),
        rows: mergeRows(current.rows, result.page.rows),
        nextCursor: result.page.next_cursor,
        loadingMore: false,
      });
    } catch (error: unknown) {
      if (sequence === requestSequence) {
        setPanel({ status: "error", text: `More entries could not be loaded: ${errorText(error)}` });
      }
    }
  }

  return (
    <section class="workspace-board-shell" aria-label={props.name}>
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
