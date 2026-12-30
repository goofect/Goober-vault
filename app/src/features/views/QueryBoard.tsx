import { createEffect, createMemo, createSignal, For, Show } from "solid-js";
import { createVirtualizer, defaultRangeExtractor } from "@tanstack/solid-virtual";
import type { QueryRow, SavedViewField, SavedViewGroup, SavedViewSpec } from "../../host";
import { onAppearanceChange } from "../../state/appearance";
import { ruleStyleTags, ruleStyleVariables } from "../rules";
import { claimLanding, createCardMoves, type CardMoves } from "./boardDrag";
import { fieldKey, fieldLabel, fieldValue, fileName, folderName } from "./viewField";
import { PanelNotice } from "../states/PanelNotice";

type BoardView = Pick<SavedViewSpec, "name" | "fields" | "group_by" | "column_field">
  & Partial<Pick<SavedViewSpec, "id" | "on_drop">>;

export type BoardColumnData = {
  value: unknown;
  label: string;
  count: number;
  rows: QueryRow[];
};

const countFormat = new Intl.NumberFormat();
const countPlural = new Intl.PluralRules();
let nextBoardColumnId = 0;

function groupKey(value: unknown): string {
  return JSON.stringify(value) ?? String(value);
}

function groupLabel(value: unknown): string {
  if (value === null || value === undefined) return "No value";
  if (Array.isArray(value)) return value.map(groupLabel).join(", ");
  if (typeof value === "object") return JSON.stringify(value) ?? String(value);
  return String(value);
}

function entryCountLabel(count: number, partial: boolean): string {
  const plural = countPlural.select(count);
  return `${partial ? "at least " : ""}${countFormat.format(count)} ${plural === "one" ? "entry" : "entries"}`;
}

export function mergeBoardGroups(current: readonly SavedViewGroup[], added: readonly SavedViewGroup[]): SavedViewGroup[] {
  const groups = new Map<string, SavedViewGroup>();
  for (const group of [...current, ...added]) {
    const key = groupKey(group.value);
    const previous = groups.get(key);
    groups.set(key, previous
      ? { ...group, entity_ids: [...new Set([...previous.entity_ids, ...group.entity_ids])] }
      : { ...group, entity_ids: [...group.entity_ids] });
  }
  // A value first met on a later page still goes before the notes without one.
  return [...groups.values()].sort((left, right) => Number(left.value == null) - Number(right.value == null));
}

/** What a board's columns stand for. A change of it makes columns emptied before meaningless. */
export function boardGrouping(view: Partial<Pick<SavedViewSpec, "id" | "group_by" | "column_field" | "on_drop">>): string {
  return JSON.stringify([view.id, view.group_by, view.column_field, view.on_drop?.set]);
}

/** The columns a board draws: those it has, and any emptied since it was opened, each where it
 *  was, so a card can be moved back. */
export function keptColumns(columns: () => readonly BoardColumnData[], grouping: () => string) {
  const kept = createMemo<{ grouping?: string; columns: BoardColumnData[] }>((previous) => {
    const of = grouping();
    const next = [...columns()];
    if (next.length === 0 || previous.grouping !== of) return { grouping: of, columns: next };
    let after = 0;
    for (const column of previous.columns) {
      const key = groupKey(column.value);
      const found = next.findIndex((candidate) => groupKey(candidate.value) === key);
      if (found >= 0) after = found + 1;
      else next.splice(after++, 0, { ...column, count: 0, rows: [] });
    }
    return { grouping: of, columns: next };
  }, { columns: [] });
  return () => kept().columns;
}

function boardColumns(
  view: BoardView,
  groups: readonly SavedViewGroup[],
  rows: readonly QueryRow[],
): BoardColumnData[] {
  const field = view.group_by ?? view.column_field;
  if (!field) return [];
  const byId = new Map(rows.map((row) => [row.entity_id, row]));
  return groups.flatMap((group) => {
    const visibleRows = group.entity_ids.flatMap((id) => {
      const row = byId.get(id);
      return row ? [row] : [];
    });
    if (visibleRows.length === 0) return [];
    return [{
      value: group.value,
      label: `${fieldLabel(field)}: ${groupLabel(group.value)}`,
      count: visibleRows.length,
      rows: visibleRows,
    }];
  });
}

function boardAccessibleName(row: QueryRow, fields: readonly SavedViewField[]): string {
  return [fileName(row.note), row.note, ...fields
    .filter((field) => fieldKey(field) !== "file:name")
    .map((field) => `${fieldLabel(field)}: ${fieldValue(row, field)}`)]
    .join(", ");
}

function BoardColumn(props: {
  column: BoardColumnData;
  fields: readonly SavedViewField[];
  partial: boolean;
  readOnly: boolean;
  onOpenEntry?: (row: QueryRow, event?: MouseEvent | KeyboardEvent) => void;
  board: string;
  moves: CardMoves;
}) {
  let scroller!: HTMLDivElement;
  const listId = `view-board-${++nextBoardColumnId}`;
  const [focusedEntityId, setFocusedEntityId] = createSignal<string | null>(null);
  let lastFocusedIndex = 0;
  const focusedIndex = createMemo(() => {
    const focused = focusedEntityId();
    return focused ? props.column.rows.findIndex((row) => row.entity_id === focused) : -1;
  });
  const activeOptionId = createMemo(() => {
    const row = props.column.rows[focusedIndex()];
    return row ? optionId(row.entity_id) : undefined;
  });
  const virtual = createVirtualizer({
    get count() { return props.column.rows.length; },
    getScrollElement: () => scroller,
    estimateSize: () => (Number.parseFloat(getComputedStyle(document.documentElement).getPropertyValue("--row-height")) || 28) * 4,
    overscan: 8,
    getItemKey: (index) => props.column.rows[index]?.entity_id ?? index,
    rangeExtractor: (range) => {
      const indexes = defaultRangeExtractor(range);
      const active = focusedIndex();
      return active < 0 || indexes.includes(active)
        ? indexes
        : [...indexes, active].sort((left, right) => left - right);
    },
  });
  onAppearanceChange(() => virtual.measure());
  const virtualItems = createMemo(() => virtual.getVirtualItems());

  createEffect(() => {
    const rows = props.column.rows;
    const active = focusedEntityId();
    if (props.readOnly || rows.length === 0) {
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
  });

  createEffect(() => {
    const landed = claimLanding(props.board, props.column);
    if (!landed) return;
    focusCard(props.column.rows.findIndex((row) => row.entity_id === landed));
    queueMicrotask(() => scroller.focus());
  });

  /** A move by the person, which scrolls to the card: rows read again do not. */
  function focusCard(index: number) {
    const row = props.column.rows[index];
    if (!row) return;
    setFocusedEntityId(row.entity_id);
    virtual.scrollToIndex(index, { align: "auto" });
  }

  function optionId(entityId: string): string {
    return `${listId}-option-${encodeURIComponent(entityId)}`;
  }

  function onKeyDown(event: KeyboardEvent) {
    const rows = props.column.rows;
    if (props.readOnly || rows.length === 0) return;
    const index = Math.max(0, focusedIndex());
    if (props.moves.keyDown(event, rows[index], props.column)) return;
    switch (event.key) {
      case "ArrowDown": focusCard(Math.min(rows.length - 1, index + 1)); break;
      case "ArrowUp": focusCard(Math.max(0, index - 1)); break;
      case "Home": focusCard(0); break;
      case "End": focusCard(rows.length - 1); break;
      case "Enter": {
        const row = rows[index];
        if (row) props.onOpenEntry?.(row, event);
        event.preventDefault();
        return;
      }
      default: return;
    }
    event.preventDefault();
  }

  return (
    <div class="workspace-board-cards">
      <Show when={props.column.rows.length > 0} fallback={
        <p class="workspace-board-status" role="status">
          {props.column.count > 0 ? "Load more entries to show cards." : "No entries."}
        </p>
      }>
        <div
          class={`workspace-board-list${props.readOnly ? " view-block-static-board" : ""}`}
          ref={scroller}
          role={props.readOnly ? "list" : "listbox"}
          aria-label={`${props.column.label} entries`}
          aria-activedescendant={props.readOnly ? undefined : activeOptionId()}
          tabIndex={props.readOnly ? undefined : 0}
          onKeyDown={onKeyDown}
        >
          <div class="workspace-board-canvas" style={{ height: `${virtual.getTotalSize()}px` }}>
            <For each={virtualItems()}>
              {(item) => (
                // rows can shrink before the virtualizer drops the item: no row, no element.
                <Show when={props.column.rows[item.index]}>
                  {(row) => (
                    <div
                      id={optionId(row().entity_id)}
                      class={`workspace-board-card${props.readOnly ? " view-block-static-board-card" : ""}`}
                      role={props.readOnly ? "listitem" : "option"}
                      aria-posinset={item.index + 1}
                      aria-setsize={props.partial ? -1 : props.column.count}
                      aria-selected={props.readOnly ? undefined : focusedEntityId() === row().entity_id}
                      aria-keyshortcuts={props.moves.enabled() ? "Alt+ArrowLeft Alt+ArrowRight" : undefined}
                      draggable={props.moves.enabled()}
                      onDragStart={(event) => props.moves.dragStart(event, row())}
                      onDragEnd={() => props.moves.dragEnd()}
                      aria-label={boardAccessibleName(row(), props.fields)}
                      title={row().note}
                      data-note={row().note}
                      data-style={ruleStyleTags(row().rules, "card")}
                      style={{ transform: `translateY(${item.start}px)`, ...ruleStyleVariables(row().rules, "card") }}
                      onClick={props.readOnly ? undefined : (event) => {
                        setFocusedEntityId(row().entity_id);
                        scroller.focus();
                        props.onOpenEntry?.(row(), event);
                      }}
                    >
                      <span class="workspace-board-entry">{fileName(row().note)}</span>
                      <Show when={folderName(row().note)}>{(folder) => <span class="workspace-board-path">{folder()}</span>}</Show>
                      <span class="workspace-board-fields">
                        <For each={props.fields.filter((field) => fieldKey(field) !== "file:name")}>
                          {(field) => (
                            <span class="workspace-board-field">
                              <span class="workspace-board-field-name" title={fieldLabel(field)}>{fieldLabel(field)}</span>
                              <span title={fieldValue(row(), field)}>{fieldValue(row(), field)}</span>
                            </span>
                          )}
                        </For>
                      </span>
                    </div>
                  )}
                </Show>
              )}
            </For>
          </div>
        </div>
      </Show>
    </div>
  );
}

/** The columns of a board, for an embedded board and a board panel alike. */
export function BoardColumns(props: {
  name: string;
  columns: BoardColumnData[];
  fields: readonly SavedViewField[];
  /** More pages remain, so every count is a lower bound. */
  partial: boolean;
  readOnly?: boolean;
  onOpenEntry?: (row: QueryRow, event?: MouseEvent | KeyboardEvent) => void;
  board: string;
  moves: CardMoves;
}) {
  const byValue = createMemo(() => new Map(props.columns.map((column) => [groupKey(column.value), column])));
  let row!: HTMLDivElement;
  // The order of the columns follows the rows, so a move can change it. A column that the page
  // moves loses its scroll position, which is put back here.
  const order = createMemo(() => {
    const places = [...(row?.querySelectorAll(".workspace-board-list") ?? [])].map((list) => [list, list.scrollTop] as const);
    queueMicrotask(() => {
      for (const [list, top] of places) if (list.scrollTop === 0 && top > 0) list.scrollTop = top;
    });
    return [...byValue().keys()];
  });
  return (
    <div class="workspace-board-scroll">
      <div ref={row} class="workspace-board-columns" role="group" aria-label={`${props.name} groups`}>
        {/* By value: a board read again fills the same columns, so each keeps its scroll position. */}
        <For each={order()}>
          {(key) => {
            const column = createMemo<BoardColumnData>((previous) => byValue().get(key) ?? previous, byValue().get(key)!);
            return (
              <section
                class="workspace-board-column"
                role="group"
                aria-label={`${column().label} group, ${entryCountLabel(column().count, props.partial)}`}
                onDragOver={(event) => props.moves.dragOver(event, column())}
                onDrop={(event) => props.moves.drop(event, column())}
              >
                <h3 class="workspace-board-heading">
                  <span class="workspace-board-group-label">{column().label}</span>
                  <span class="workspace-board-count">{countFormat.format(column().count)}{props.partial ? "+" : ""}</span>
                </h3>
                <BoardColumn
                  column={column()}
                  fields={props.fields}
                  partial={props.partial}
                  readOnly={props.readOnly ?? false}
                  onOpenEntry={props.onOpenEntry}
                  board={props.board}
                  moves={props.moves}
                />
              </section>
            );
          }}
        </For>
      </div>
    </div>
  );
}

/** Draws the core's page-local groups and counts loaded rows as lower bounds while paging. */
export function QueryBoard(props: {
  view: BoardView;
  groups: readonly SavedViewGroup[];
  rows: readonly QueryRow[];
  partial: boolean;
  readOnly?: boolean;
  onOpenEntry?: (row: QueryRow, event?: MouseEvent | KeyboardEvent) => void;
  /** Tells one board from another when focus follows a moved card. */
  boardKey?: string;
  /** Present when cards can be moved to another column. */
  onMove?: (row: QueryRow, value: unknown) => void;
}) {
  const columns = keptColumns(createMemo(() => boardColumns(props.view, props.groups, props.rows)), () => boardGrouping(props.view));
  const fields = () => props.view.fields;
  const readOnly = () => props.readOnly ?? false;
  const board = () => props.boardKey ?? "";
  const moves = createCardMoves(board, columns, () => (readOnly() ? undefined : props.onMove));

  return (
    <section
      class={`workspace-board-shell${readOnly() ? " view-block-static-board" : ""}`}
      aria-label={props.view.name}
    >
      <Show when={columns().length > 0} fallback={<PanelNotice kind="empty" class="workspace-board-status" text="No entries." />}>
        <BoardColumns
          name={props.view.name}
          columns={columns()}
          fields={fields()}
          partial={props.partial}
          readOnly={readOnly()}
          onOpenEntry={props.onOpenEntry}
          board={board()}
          moves={moves}
        />
      </Show>
    </section>
  );
}
