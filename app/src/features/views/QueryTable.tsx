import { createEffect, createMemo, createSignal, For, Show } from "solid-js";
import { createVirtualizer, defaultRangeExtractor } from "@tanstack/solid-virtual";
import type { FormulaValue, QueryRow, SavedViewSpec } from "../../host";

type Column = { kind: "entry" } | { kind: "field"; key: string };
type Focus = { entityId: string; column: Column };

let nextGridId = 0;

function sameColumn(left: Column, right: Column): boolean {
  return left.kind === right.kind && (left.kind === "entry" || (right.kind === "field" && left.key === right.key));
}

function displayValue(value: unknown): string {
  if (value === null || value === undefined) return "—";
  if (Array.isArray(value)) return value.map(displayValue).join(", ");
  if (typeof value === "object") return JSON.stringify(value) ?? String(value);
  return String(value);
}

function displayFormula(value: FormulaValue): string {
  switch (value.type) {
    case "null": return "—";
    case "list": return value.value.map(displayFormula).join(", ");
    default: return String(value.value);
  }
}

function fieldValue(row: QueryRow, key: string): string {
  const formula = row.formulas[key];
  if (formula) return displayFormula(formula.value);
  const property = row.properties.find((candidate) => candidate.key === key);
  if (!property) return "—";
  return property.conflicted ? "Conflict" : displayValue(property.value);
}

/** A bounded, keyboard-navigable renderer for a declared table view. */
export function QueryTable(props: {
  view: Pick<SavedViewSpec, "name" | "fields">;
  rows: readonly QueryRow[];
  onOpenEntry?: (row: QueryRow) => void;
  onEditCell?: (row: QueryRow, field: string) => void;
}) {
  let scroller!: HTMLDivElement;
  const gridId = `query-table-${++nextGridId}`;
  const columns = createMemo<Column[]>(() => [
    { kind: "entry" },
    ...props.view.fields.map((key) => ({ kind: "field" as const, key })),
  ]);
  const [focus, setFocus] = createSignal<Focus | null>(null);
  let lastFocusedIndex = 0;

  const focusedRowIndex = createMemo(() => {
    const active = focus();
    return active ? props.rows.findIndex((row) => row.entity_id === active.entityId) : -1;
  });
  const focusedColumnIndex = createMemo(() => {
    const active = focus();
    if (!active) return -1;
    return columns().findIndex((column) => sameColumn(column, active.column));
  });
  const rowHeight = () =>
    parseFloat(getComputedStyle(document.documentElement).getPropertyValue("--row-height")) || 32;
  const virtual = createVirtualizer({
    get count() { return props.rows.length; },
    getScrollElement: () => scroller,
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
  const virtualItems = createMemo(() => virtual.getVirtualItems());
  const activeCellId = createMemo(() => {
    const active = focus();
    return active ? `${gridId}-cell-${encodeURIComponent(active.entityId)}-${active.column.kind}-${encodeURIComponent(active.column.kind === "field" ? active.column.key : "")}` : undefined;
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
    virtual.scrollToIndex(rowIndex, { align: "auto" });
  });

  function cellId(row: QueryRow, column: Column): string {
    return `${gridId}-cell-${encodeURIComponent(row.entity_id)}-${column.kind}-${encodeURIComponent(column.kind === "field" ? column.key : "")}`;
  }

  function moveFocus(rowIndex: number, columnIndex: number) {
    const row = props.rows[rowIndex];
    const column = columns()[columnIndex];
    if (!row || !column) return;
    setFocus({ entityId: row.entity_id, column });
  }

  function onKeyDown(event: KeyboardEvent) {
    const rows = props.rows;
    const availableColumns = columns();
    if (!rows.length || !availableColumns.length) return;
    const rowIndex = Math.max(0, focusedRowIndex());
    const columnIndex = Math.max(0, focusedColumnIndex());
    let nextRow = rowIndex;
    let nextColumn = columnIndex;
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
        if (row && active.column.kind === "entry") props.onOpenEntry?.(row);
        else if (row && active?.column.kind === "field") props.onEditCell?.(row, active.column.key);
        event.preventDefault();
        return;
      }
      default: return;
    }
    moveFocus(nextRow, nextColumn);
    event.preventDefault();
  }

  function cellText(row: QueryRow, column: Column): string {
    return column.kind === "entry" ? row.note : fieldValue(row, column.key);
  }

  function cellAccessibleName(row: QueryRow | undefined, column: Column | undefined): string | undefined {
    if (!row || !column) return undefined;
    return column.kind === "field" ? `${row.note}, ${column.key}: ${cellText(row, column)}` : `${row.note}, Item`;
  }

  return (
    <section class="query-table-shell" aria-label={props.view.name}>
      <Show when={props.rows.length > 0} fallback={<p class="query-table-empty" role="status">No entries.</p>}>
        <div
          ref={scroller}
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
            style={{ "grid-template-columns": `minmax(14rem, 22rem) repeat(${props.view.fields.length}, minmax(12rem, 1fr))` }}
          >
            <For each={columns()}>
              {(column, index) => (
                <div
                  class={`query-table-header-cell${column.kind === "entry" ? " query-table-pinned" : ""}`}
                  role="columnheader"
                  aria-colindex={index() + 1}
                >
                  {column.kind === "entry" ? "Item" : column.key}
                </div>
              )}
            </For>
          </div>
          <div class="query-table-canvas" style={{ height: `${virtual.getTotalSize()}px` }}>
            <For each={virtualItems()}>
              {(item) => {
                const row = () => props.rows[item.index];
                return (
                  <div
                    class="query-table-row"
                    role="row"
                    aria-rowindex={item.index + 2}
                    style={{
                      transform: `translateY(${item.start}px)`,
                      "grid-template-columns": `minmax(14rem, 22rem) repeat(${props.view.fields.length}, minmax(12rem, 1fr))`,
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
                          title={cellText(row(), column)}
                          onClick={() => {
                            setFocus({ entityId: row().entity_id, column });
                            scroller.focus();
                          }}
                        >
                          {cellText(row(), column)}
                        </div>
                      )}
                    </For>
                  </div>
                );
              }}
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
