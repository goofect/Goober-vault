import { createEffect, createMemo, createSignal, For, Show } from "solid-js";
import { createVirtualizer, defaultRangeExtractor } from "@tanstack/solid-virtual";
import type { QueryRow, SavedViewField, SavedViewGroup, SavedViewSpec } from "../../host";
import { onAppearanceChange } from "../../state/appearance";
import { ruleStyleTags, ruleStyleVariables } from "../rules";
import { fieldKey, fieldLabel, fieldValue, fileName } from "./viewField";

type BoardView = Pick<SavedViewSpec, "name" | "fields" | "group_by" | "column_field">;

type BoardColumnData = {
  /** The group's value: what a drop onto this column writes. */
  value: unknown;
  /** A column with no value, or a list of values, cannot be the target of a drop. */
  droppable: boolean;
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
  return [...groups.values()];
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
      droppable: group.value !== null && group.value !== undefined && !Array.isArray(group.value),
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
  fields: SavedViewField[];
  partial: boolean;
  readOnly: boolean;
  onOpenEntry?: (row: QueryRow) => void;
  /** Present when the view declares `on_drop`: cards can be dragged, or moved with Alt+Arrow keys. */
  onDragEntry?: (row: QueryRow | null) => void;
  onMoveEntry?: (row: QueryRow, offset: -1 | 1) => void;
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
    estimateSize: () => Number.parseFloat(getComputedStyle(document.documentElement).getPropertyValue("--row-height")) * 4,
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
    virtual.scrollToIndex(index, { align: "auto" });
  });

  function optionId(entityId: string): string {
    return `${listId}-option-${encodeURIComponent(entityId)}`;
  }

  function onKeyDown(event: KeyboardEvent) {
    const rows = props.column.rows;
    if (props.readOnly || rows.length === 0) return;
    const index = Math.max(0, focusedIndex());
    if (event.altKey && (event.key === "ArrowLeft" || event.key === "ArrowRight") && props.onMoveEntry) {
      const row = rows[index];
      if (row) props.onMoveEntry(row, event.key === "ArrowLeft" ? -1 : 1);
      event.preventDefault();
      return;
    }
    switch (event.key) {
      case "ArrowDown": setFocusedEntityId(rows[Math.min(rows.length - 1, index + 1)].entity_id); break;
      case "ArrowUp": setFocusedEntityId(rows[Math.max(0, index - 1)].entity_id); break;
      case "Home": setFocusedEntityId(rows[0].entity_id); break;
      case "End": setFocusedEntityId(rows[rows.length - 1].entity_id); break;
      case "Enter": {
        const row = rows[index];
        if (row) props.onOpenEntry?.(row);
        event.preventDefault();
        return;
      }
      default: return;
    }
    event.preventDefault();
  }

  return (
    <div class="workspace-board-cards">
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
            {(item) => {
              const row = () => props.column.rows[item.index];
              return (
                <div
                  id={optionId(row().entity_id)}
                  class={`workspace-board-card${props.readOnly ? " view-block-static-board-card" : ""}`}
                  role={props.readOnly ? "listitem" : "option"}
                  aria-posinset={item.index + 1}
                  aria-setsize={props.partial ? -1 : props.column.count}
                  aria-selected={props.readOnly ? undefined : focusedEntityId() === row().entity_id}
                  aria-label={boardAccessibleName(row(), props.fields)}
                  title={row().note}
                  draggable={props.onDragEntry ? true : undefined}
                  onDragStart={props.onDragEntry ? (event) => {
                    event.dataTransfer?.setData("text/plain", row().note);
                    if (event.dataTransfer) event.dataTransfer.effectAllowed = "move";
                    props.onDragEntry?.(row());
                  } : undefined}
                  onDragEnd={props.onDragEntry ? () => props.onDragEntry?.(null) : undefined}
                  data-style={ruleStyleTags(row().rules, "card")}
                  style={{ transform: `translateY(${item.start}px)`, ...ruleStyleVariables(row().rules, "card") }}
                  onClick={props.readOnly ? undefined : () => {
                    setFocusedEntityId(row().entity_id);
                    scroller.focus();
                    props.onOpenEntry?.(row());
                  }}
                >
                  <span class="workspace-board-entry">{fileName(row().note)}</span>
                  <span class="workspace-board-path">{row().note}</span>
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
              );
            }}
          </For>
        </div>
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
  onOpenEntry?: (row: QueryRow) => void;
  /** Writes the column's value to the entry (D30). Only given for a saved view with `on_drop`. */
  onDropEntry?: (row: QueryRow, value: unknown) => void;
}) {
  const columns = createMemo(() => boardColumns(props.view, props.groups, props.rows));
  const fields = () => props.view.fields;
  const readOnly = () => props.readOnly ?? false;
  const writable = () => !readOnly() && props.onDropEntry !== undefined;
  const [dragged, setDragged] = createSignal<QueryRow | null>(null);
  const [dropColumn, setDropColumn] = createSignal<number | null>(null);
  const [moveStatus, setMoveStatus] = createSignal("");

  function columnOf(row: QueryRow): number {
    return columns().findIndex((column) => column.rows.some((item) => item.entity_id === row.entity_id));
  }

  function dropInto(row: QueryRow, index: number) {
    const column = columns()[index];
    if (!column?.droppable || columnOf(row) === index) return;
    props.onDropEntry?.(row, column.value);
  }

  function moveEntry(row: QueryRow, offset: -1 | 1) {
    const from = columnOf(row);
    let index = from + offset;
    while (index >= 0 && index < columns().length && !columns()[index].droppable) index += offset;
    const column = columns()[index];
    if (!column) {
      setMoveStatus("There is no column to move this entry to.");
      return;
    }
    setMoveStatus("");
    dropInto(row, index);
  }

  return (
    <section
      class={`workspace-board-shell${readOnly() ? " view-block-static-board" : ""}`}
      aria-label={props.view.name}
    >
      <Show when={moveStatus()}>
        <p class="workspace-board-status" role="status">{moveStatus()}</p>
      </Show>
      <Show when={columns().length > 0} fallback={<p class="workspace-board-status" role="status">No entries.</p>}>
        <div class="workspace-board-scroll">
          <div class="workspace-board-columns" role="group" aria-label={`${props.view.name} groups`}>
            <For each={columns()}>
              {(column, columnIndex) => (
                <section
                  class="workspace-board-column"
                  classList={{ "workspace-board-column-drop": dropColumn() === columnIndex() }}
                  onDragOver={writable() ? (event) => {
                    const row = dragged();
                    if (!row || !column.droppable || columnOf(row) === columnIndex()) return;
                    event.preventDefault();
                    if (event.dataTransfer) event.dataTransfer.dropEffect = "move";
                    setDropColumn(columnIndex());
                  } : undefined}
                  onDragLeave={writable() ? () => setDropColumn(null) : undefined}
                  onDrop={writable() ? (event) => {
                    const row = dragged();
                    setDropColumn(null);
                    if (!row) return;
                    event.preventDefault();
                    dropInto(row, columnIndex());
                  } : undefined}
                  role="group"
                  aria-label={`${column.label} group, ${entryCountLabel(column.count, props.partial)}`}
                >
                  <h3 class="workspace-board-heading">
                    <span class="workspace-board-group-label">{column.label}</span>
                    <span class="workspace-board-count">{countFormat.format(column.count)}{props.partial ? "+" : ""}</span>
                  </h3>
                  <BoardColumn
                    column={column}
                    fields={fields()}
                    partial={props.partial}
                    readOnly={readOnly()}
                    onOpenEntry={props.onOpenEntry}
                    onDragEntry={writable() ? setDragged : undefined}
                    onMoveEntry={writable() ? moveEntry : undefined}
                  />
                </section>
              )}
            </For>
          </div>
        </div>
      </Show>
    </section>
  );
}
