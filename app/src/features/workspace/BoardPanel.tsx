import { createEffect, createMemo, createSignal, For, on, onCleanup, Show } from "solid-js";
import { createVirtualizer, defaultRangeExtractor } from "@tanstack/solid-virtual";
import type { QueryRow, SavedViewField, SavedViewGroup, SavedViewResult } from "../../host";
import { errorText, host } from "../../host";
import { openNote, state } from "../../state/vault";
import { ruleStyleTags, ruleStyleVariables } from "../rules";
import { claimLanding, createCardMoves, movableField, writeCardMove, type CardMoves } from "../views/boardDrag";
import { fieldLabel, fieldValue, fileName } from "../views/viewField";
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
const countFormat = new Intl.NumberFormat();
const countPlural = new Intl.PluralRules();

function groupKey(value: unknown): string {
  return JSON.stringify(value) ?? String(value);
}

function groupLabel(value: unknown): string {
  if (value === null || value === undefined) return "No value";
  if (Array.isArray(value)) return value.map(groupLabel).join(", ");
  if (typeof value === "object") return JSON.stringify(value) ?? String(value);
  return String(value);
}

// Core groups cover one page, so a count is only a lower bound while more pages remain.
function entryCountLabel(count: number, partial: boolean): string {
  const plural = countPlural.select(count);
  return `${partial ? "at least " : ""}${countFormat.format(count)} ${plural === "one" ? "entry" : "entries"}`;
}

function mergeGroups(current: readonly SavedViewGroup[], added: readonly SavedViewGroup[]): SavedViewGroup[] {
  const groups = new Map<string, SavedViewGroup>();
  for (const group of [...current, ...added]) {
    const key = groupKey(group.value);
    const previous = groups.get(key);
    groups.set(key, previous
      ? { ...group, entity_ids: [...new Set([...previous.entity_ids, ...group.entity_ids])] }
      : { ...group, entity_ids: [...group.entity_ids] });
  }
  return [...groups.values()];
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

let nextBoardColumnId = 0;

function boardAccessibleName(row: QueryRow, fields: readonly SavedViewField[]): string {
  return [fileName(row.note), row.note, ...fields.map((field) => `${fieldLabel(field)}: ${fieldValue(row, field)}`)].join(", ");
}

function BoardColumn(props: {
  label: string;
  value: unknown;
  count: number;
  partial: boolean;
  fields: SavedViewField[];
  rows: QueryRow[];
  board: string;
  moves: CardMoves;
}) {
  let scroller!: HTMLDivElement;
  const listId = `workspace-board-${++nextBoardColumnId}`;
  const [focusedEntityId, setFocusedEntityId] = createSignal<string | null>(null);
  let lastFocusedIndex = 0;
  const focusedIndex = createMemo(() => {
    const focused = focusedEntityId();
    return focused ? props.rows.findIndex((row) => row.entity_id === focused) : -1;
  });
  const activeOptionId = createMemo(() => {
    const row = props.rows[focusedIndex()];
    return row ? optionId(row.entity_id) : undefined;
  });
  const virtual = createVirtualizer({
    get count() { return props.rows.length; },
    getScrollElement: () => scroller,
    estimateSize: () => {
      return Number.parseFloat(getComputedStyle(document.documentElement).getPropertyValue("--row-height")) * 4;
    },
    overscan: 8,
    getItemKey: (index) => props.rows[index]?.entity_id ?? index,
    rangeExtractor: (range) => {
      const indexes = defaultRangeExtractor(range);
      const active = focusedIndex();
      return active < 0 || indexes.includes(active)
        ? indexes
        : [...indexes, active].sort((left, right) => left - right);
    },
  });
  const virtualItems = createMemo(() => virtual.getVirtualItems());

  createEffect(() => {
    const rows = props.rows;
    const active = focusedEntityId();
    if (rows.length === 0) {
      if (active !== null) setFocusedEntityId(null);
      lastFocusedIndex = 0;
      return;
    }
    const index = active ? rows.findIndex((row) => row.entity_id === active) : -1;
    if (index < 0) {
      const nextIndex = Math.min(lastFocusedIndex, rows.length - 1);
      setFocusedEntityId(rows[nextIndex].entity_id);
      lastFocusedIndex = nextIndex;
      return;
    }
    lastFocusedIndex = index;
    virtual.scrollToIndex(index, { align: "auto" });
  });

  createEffect(() => {
    const landed = claimLanding(props.board, props);
    if (!landed) return;
    setFocusedEntityId(landed);
    queueMicrotask(() => scroller.focus());
  });

  function optionId(entityId: string): string {
    return `${listId}-option-${encodeURIComponent(entityId)}`;
  }

  function moveFocus(index: number) {
    const row = props.rows[index];
    if (row) setFocusedEntityId(row.entity_id);
  }

  function onKeyDown(event: KeyboardEvent) {
    const rows = props.rows;
    if (!rows.length) return;
    const index = Math.max(0, focusedIndex());
    if (props.moves.keyDown(event, rows[index], props)) return;
    switch (event.key) {
      case "ArrowDown": moveFocus(Math.min(rows.length - 1, index + 1)); break;
      case "ArrowUp": moveFocus(Math.max(0, index - 1)); break;
      case "Home": moveFocus(0); break;
      case "End": moveFocus(rows.length - 1); break;
      case "Enter": {
        const row = rows[index];
        if (row) void openNote(row.note);
        event.preventDefault();
        return;
      }
      default: return;
    }
    event.preventDefault();
  }

  return (
    <div class="workspace-board-cards">
      <Show when={props.rows.length > 0} fallback={
        <p class="workspace-board-status" role="status">
          {props.count > 0 ? "Load more entries to show cards." : "No entries."}
        </p>
      }>
        <div
          class="workspace-board-list"
          ref={scroller}
          role="listbox"
          aria-label={`${props.label} entries`}
          aria-activedescendant={activeOptionId()}
          tabIndex={0}
          onKeyDown={onKeyDown}
        >
          <div class="workspace-board-canvas" style={{ height: `${virtual.getTotalSize()}px` }}>
            <For each={virtualItems()}>
              {(item) => {
                const row = () => props.rows[item.index];
                return (
                  <div
                    id={optionId(row().entity_id)}
                    class="workspace-board-card"
                    role="option"
                    aria-posinset={item.index + 1}
                    aria-setsize={props.partial ? -1 : props.count}
                    aria-selected={focusedEntityId() === row().entity_id}
                    aria-keyshortcuts={props.moves.enabled() ? "Alt+ArrowLeft Alt+ArrowRight" : undefined}
                    draggable={props.moves.enabled()}
                    onDragStart={(event) => props.moves.dragStart(event, row())}
                    onDragEnd={() => props.moves.dragEnd()}
                    aria-label={boardAccessibleName(row(), props.fields)}
                    title={row().note}
                    data-style={ruleStyleTags(row().rules, "card")}
                    style={{ transform: `translateY(${item.start}px)`, ...ruleStyleVariables(row().rules, "card") }}
                    onClick={() => {
                      setFocusedEntityId(row().entity_id);
                      scroller.focus();
                      void openNote(row().note);
                    }}
                  >
                    <span class="workspace-board-entry">{fileName(row().note)}</span>
                    <span class="workspace-board-path">{row().note}</span>
                    <span class="workspace-board-fields">
                      <For each={props.fields}>
                        {(field) => (
                          <span class="workspace-board-field">
                            <span class="workspace-board-field-name" title={fieldLabel(field)}>{fieldLabel(field)}</span>
                            <span title={fieldValue(row(), field)}>{fieldValue(row(), field)}</span>
                          </span>
                        )}
                      </For>
                    </span>
                  </div>
                );
              }}
            </For>
          </div>
        </div>
      </Show>
    </div>
  );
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
        groups: mergeGroups(current.groups, result.groups),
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
            <Show when={columns().length > 0} fallback={<p class="workspace-board-status" role="status">No entries.</p>}>
              <div class="workspace-board-scroll">
                <div class="workspace-board-columns" role="group" aria-label={`${props.name} groups`}>
                  <For each={columns()}>
                    {(column) => (
                      <section
                        class="workspace-board-column"
                        role="group"
                        aria-label={`${column.label} group, ${entryCountLabel(column.count, current().nextCursor !== null)}`}
                        onDragOver={(event) => moves.dragOver(event, column)}
                        onDrop={(event) => moves.drop(event, column)}
                      >
                        <h3 class="workspace-board-heading">
                          <span class="workspace-board-group-label">{column.label}</span>
                          <span class="workspace-board-count">{countFormat.format(column.count)}{current().nextCursor !== null ? "+" : ""}</span>
                        </h3>
                        <BoardColumn
                          label={column.label}
                          value={column.value}
                          board={board()}
                          moves={moves}
                          count={column.count}
                          partial={current().nextCursor !== null}
                          fields={current().fields}
                          rows={column.rows}
                        />
                      </section>
                    )}
                  </For>
                </div>
              </div>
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
