import { createEffect, createMemo, createSignal, For, Show, onMount } from "solid-js";
import { createVirtualizer, defaultRangeExtractor } from "@tanstack/solid-virtual";
import type { QueryRow, SavedViewField, SavedViewSort, SavedViewSpec } from "../../host";
import { ruleStyleTags, ruleStyleVariables } from "../rules";
import { onAppearanceChange } from "../../state/appearance";
import { fieldKey, fieldLabel, fieldValue, fileName } from "./viewField";
import { PanelNotice } from "../states/PanelNotice";

type Column = { kind: "entry" } | { kind: "field"; field: SavedViewField };
type Focus = { entityId: string; column: Column };

let nextGridId = 0;

function sameColumn(left: Column, right: Column): boolean {
  return left.kind === right.kind && (left.kind === "entry"
    || (right.kind === "field" && fieldKey(left.field) === fieldKey(right.field)));
}

/** The field a column sorts by: the entry column is the file name. */
function columnField(column: Column): SavedViewField {
  return column.kind === "entry" ? { file: "name" } : column.field;
}

function sortField(sort: SavedViewSort): SavedViewField {
  return sort.field;
}

/** A bounded, keyboard-navigable renderer for a declared table view. With `onSort`, the
 *  header row joins the grid: a click, or Enter or Space on a header cell reached with
 *  ArrowUp from the first row, asks to sort by that column. */
export function QueryTable(props: {
  view: Pick<SavedViewSpec, "name" | "fields">;
  rows: readonly QueryRow[];
  onOpenEntry?: (row: QueryRow, event?: MouseEvent | KeyboardEvent) => void;
  onEditCell?: (row: QueryRow, field: string) => void;
  sort?: readonly SavedViewSort[];
  onSort?: (field: SavedViewField) => void;
}) {
  // A signal, so the virtualizer moves to each new scroller: it comes and goes with the rows.
  // Set once mounted: before that the element belongs to no window and cannot be observed.
  const [scroller, setScroller] = createSignal<HTMLDivElement>();
  const gridId = `query-table-${++nextGridId}`;
  const columns = createMemo<Column[]>(() => [
    { kind: "entry" },
    ...props.view.fields
      .filter((field) => typeof field === "string" || field.file !== "name")
      .map((field) => ({ kind: "field" as const, field })),
  ]);
  const [focus, setFocus] = createSignal<Focus | null>(null);
  const [onHeader, setOnHeader] = createSignal(false);
  let lastFocusedIndex = 0;
  const columnTemplate = () =>
    `minmax(var(--table-entry-column-min), var(--table-entry-column-max)) repeat(${columns().length - 1}, minmax(var(--table-field-column-min), 1fr))`;

  const focusedRowIndex = createMemo(() => {
    const active = focus();
    return active ? props.rows.findIndex((row) => row.entity_id === active.entityId) : -1;
  });
  const focusedColumnIndex = createMemo(() => {
    const active = focus();
    if (!active) return -1;
    return columns().findIndex((column) => sameColumn(column, active.column));
  });
  const rowHeight = () => {
    const height = parseFloat(getComputedStyle(document.documentElement).getPropertyValue("--row-height"));
    return Number.isFinite(height) && height > 0 ? height : 28;
  };
  const virtual = createVirtualizer({
    get count() { return props.rows.length; },
    getScrollElement: () => scroller() ?? null,
    estimateSize: rowHeight,
    overscan: 12,
    getItemKey: (index) => props.rows[index]?.entity_id ?? index,
    rangeExtractor: (range) => {
      const indexes = defaultRangeExtractor(range);
      const active = focusedRowIndex();
      if (active < 0 || indexes.includes(active)) return indexes;
      return [...indexes, active].sort((left, right) => left - right);
    },
  });
  onAppearanceChange(() => virtual.measure());
  const virtualItems = createMemo(() => virtual.getVirtualItems());
  const activeCellId = createMemo(() => {
    const active = focus();
    if (active && onHeader() && props.onSort) return headerCellId(active.column);
    return active ? `${gridId}-cell-${encodeURIComponent(active.entityId)}-${active.column.kind}-${encodeURIComponent(active.column.kind === "field" ? fieldKey(active.column.field) : "")}` : undefined;
  });
  const focusedOutsideWindow = createMemo(() => {
    const index = focusedRowIndex();
    return index >= 0 && !virtualItems().some((item) => item.index === index);
  });

  createEffect(() => {
    const rows = props.rows;
    const visibleColumns = columns();
    const active = focus();
    if (!rows.length || !visibleColumns.length) {
      if (active !== null) setFocus(null);
      lastFocusedIndex = 0;
      return;
    }

    const rowIndex = active ? rows.findIndex((row) => row.entity_id === active.entityId) : -1;
    const columnIndex = active ? visibleColumns.findIndex((column) => sameColumn(column, active.column)) : -1;
    if (rowIndex < 0 || columnIndex < 0) {
      const nextIndex = Math.min(lastFocusedIndex, rows.length - 1);
      const nextColumn = columnIndex < 0 ? visibleColumns[0] : active!.column;
      setFocus({ entityId: rows[nextIndex].entity_id, column: nextColumn });
      lastFocusedIndex = nextIndex;
      return;
    }

    lastFocusedIndex = rowIndex;
  });

  function headerCellId(column: Column): string {
    return `${gridId}-header-${column.kind}-${encodeURIComponent(column.kind === "field" ? fieldKey(column.field) : "")}`;
  }

  function sortState(column: Column): "ascending" | "descending" | "none" {
    const primary = props.sort?.[0];
    if (!primary || fieldKey(sortField(primary)) !== fieldKey(columnField(column))) return "none";
    return primary.dir === "asc" ? "ascending" : "descending";
  }

  function cellId(row: QueryRow, column: Column): string {
    return `${gridId}-cell-${encodeURIComponent(row.entity_id)}-${column.kind}-${encodeURIComponent(column.kind === "field" ? fieldKey(column.field) : "")}`;
  }

  function moveFocus(rowIndex: number, columnIndex: number) {
    const row = props.rows[rowIndex];
    const column = columns()[columnIndex];
    if (!row || !column) return;
    setFocus({ entityId: row.entity_id, column });
    // Only a move by the person scrolls: rows read again leave the view where it is.
    virtual.scrollToIndex(rowIndex, { align: "auto" });
    revealColumn(column);
  }

  /** Scrolls sideways until the column is in sight, clear of the pinned one. The header cell
   *  stands for it, since the row may not be drawn yet. */
  function revealColumn(column: Column) {
    const view = scroller();
    const cell = document.getElementById(headerCellId(column));
    const pinned = document.getElementById(headerCellId({ kind: "entry" }));
    if (!view || !cell || !pinned || cell === pinned) return;
    const start = cell.offsetLeft - pinned.offsetWidth;
    const end = cell.offsetLeft + cell.offsetWidth - view.clientWidth;
    // A column wider than the room left shows from its start.
    if (view.scrollLeft > start) view.scrollLeft = start;
    else if (view.scrollLeft < end) view.scrollLeft = Math.min(end, start);
  }

  function onKeyDown(event: KeyboardEvent) {
    const rows = props.rows;
    const availableColumns = columns();
    if (!rows.length || !availableColumns.length) return;
    const rowIndex = Math.max(0, focusedRowIndex());
    const columnIndex = Math.max(0, focusedColumnIndex());
    let nextRow = rowIndex;
    let nextColumn = columnIndex;
    if (props.onSort && onHeader()) {
      if (event.key === "ArrowDown") setOnHeader(false);
      else if (event.key === "Enter" || event.key === " ") {
        const column = focus()?.column;
        if (column) props.onSort(columnField(column));
      } else if (event.key !== "ArrowUp" && !["ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key)) return;
      if (["ArrowDown", "ArrowUp", "Enter", " "].includes(event.key)) {
        event.preventDefault();
        return;
      }
    } else if (props.onSort && event.key === "ArrowUp" && rowIndex === 0) {
      setOnHeader(true);
      event.preventDefault();
      return;
    }
    switch (event.key) {
      case "ArrowDown": nextRow = Math.min(rows.length - 1, rowIndex + 1); break;
      case "ArrowUp": nextRow = Math.max(0, rowIndex - 1); break;
      case "ArrowRight": nextColumn = Math.min(availableColumns.length - 1, columnIndex + 1); break;
      case "ArrowLeft": nextColumn = Math.max(0, columnIndex - 1); break;
      case "Home":
        if (event.ctrlKey || event.metaKey) nextRow = 0;
        nextColumn = 0;
        break;
      case "End":
        if (event.ctrlKey || event.metaKey) nextRow = rows.length - 1;
        nextColumn = availableColumns.length - 1;
        break;
      case "Enter": {
        const active = focus();
        const row = active && rows.find((candidate) => candidate.entity_id === active.entityId);
        if (row && active.column.kind === "entry") props.onOpenEntry?.(row, event);
        else if (row && active?.column.kind === "field" && typeof active.column.field === "string") {
          props.onEditCell?.(row, active.column.field);
        }
        event.preventDefault();
        return;
      }
      default: return;
    }
    moveFocus(nextRow, nextColumn);
    event.preventDefault();
  }

  function cellText(row: QueryRow, column: Column): string {
    return column.kind === "entry" ? fileName(row.note) : fieldValue(row, column.field);
  }

  function cellAccessibleName(row: QueryRow | undefined, column: Column | undefined): string | undefined {
    if (!row || !column) return undefined;
    return column.kind === "field"
      ? `${row.note}, ${fieldLabel(column.field)}: ${cellText(row, column)}`
      : `${row.note}, name: ${fileName(row.note)}`;
  }

  return (
    <section class="query-table-shell" aria-label={props.view.name}>
      <Show when={props.rows.length > 0} fallback={<PanelNotice kind="empty" class="query-table-empty" text="No entries." />}>
        <div
          ref={(element) => onMount(() => setScroller(element))}
          class="query-table-scroll"
          role="grid"
          aria-label={props.view.name}
          aria-rowcount={props.rows.length + 1}
          aria-colcount={columns().length}
          aria-activedescendant={activeCellId()}
          tabIndex={0}
          onKeyDown={onKeyDown}
        >
          <div
            class="query-table-header"
            role="row"
            aria-rowindex={1}
            style={{ "grid-template-columns": columnTemplate() }}
          >
            <For each={columns()}>
              {(column, index) => (
                <div
                  id={headerCellId(column)}
                  class={`query-table-header-cell${column.kind === "entry" ? " query-table-pinned" : ""}${props.onSort ? " query-table-sortable" : ""}`}
                  role="columnheader"
                  aria-colindex={index() + 1}
                  aria-sort={props.onSort ? sortState(column) : undefined}
                  aria-selected={props.onSort ? onHeader() && sameColumn(focus()?.column ?? { kind: "entry" }, column) : undefined}
                  onClick={props.onSort ? () => {
                    setFocus((active) => active ? { ...active, column } : active);
                    setOnHeader(true);
                    props.onSort!(columnField(column));
                    scroller()?.focus();
                  } : undefined}
                >
                  <span class="query-table-text" title={column.kind === "entry" ? "Name" : fieldLabel(column.field)}>
                    {column.kind === "entry" ? "Name" : fieldLabel(column.field)}
                  </span>
                  <Show when={props.onSort && sortState(column) !== "none"}>
                    <span class="query-table-sort-mark" aria-hidden="true">{sortState(column) === "ascending" ? " ↑" : " ↓"}</span>
                  </Show>
                </div>
              )}
            </For>
          </div>
          <div class="query-table-canvas" style={{ height: `${virtual.getTotalSize()}px` }}>
            <For each={virtualItems()}>
              {(item) => (
                // rows can shrink before the virtualizer drops the item: no row, no element.
                <Show when={props.rows[item.index]}>
                  {(row) => (
                    <div
                      class="query-table-row"
                      role="row"
                      aria-rowindex={item.index + 2}
                      data-note={row().note}
                      data-style={ruleStyleTags(row().rules, "row")}
                      style={{
                        transform: `translateY(${item.start}px)`,
                        "grid-template-columns": columnTemplate(),
                        ...ruleStyleVariables(row().rules, "row"),
                      }}
                    >
                      <For each={columns()}>
                        {(column, index) => (
                          <div
                            id={cellId(row(), column)}
                            class={`query-table-cell${column.kind === "entry" ? " query-table-pinned" : ""}`}
                            role="gridcell"
                            aria-colindex={index() + 1}
                            aria-selected={focus()?.entityId === row().entity_id && sameColumn(focus()!.column, column)}
                            aria-label={cellAccessibleName(row(), column)}
                            title={column.kind === "entry" ? row().note : cellText(row(), column)}
                            onClick={(event) => {
                              setFocus({ entityId: row().entity_id, column });
                              setOnHeader(false);
                              scroller()?.focus();
                              if (column.kind === "entry") props.onOpenEntry?.(row(), event);
                            }}
                          >
                            <span class="query-table-text">{cellText(row(), column)}</span>
                          </div>
                        )}
                      </For>
                    </div>
                  )}
                </Show>
              )}
            </For>
          </div>
          <Show when={focusedOutsideWindow()}>
            {(() => {
              const row = () => props.rows[focusedRowIndex()];
              const column = () => columns()[focusedColumnIndex()];
              return (
                <div class="query-table-active-proxy" role="row" aria-rowindex={focusedRowIndex() + 2}>
                  <div
                    id={row() && column() ? cellId(row(), column()) : undefined}
                    role="gridcell"
                    aria-colindex={focusedColumnIndex() + 1}
                    aria-selected="true"
                    aria-label={cellAccessibleName(row(), column())}
                  />
                </div>
              );
            })()}
          </Show>
        </div>
      </Show>
    </section>
  );
}
