import { createEffect, createMemo, createSignal, For, Show } from "solid-js";
import { createVirtualizer, defaultRangeExtractor } from "@tanstack/solid-virtual";
import type { FormulaValue, QueryRow, SavedViewSpec } from "../../host";

type ReadyView = Pick<SavedViewSpec, "name" | "fields">;

let nextListId = 0;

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

/** A virtualized, keyboard-navigable list renderer for declared views. */
export function QueryList(props: {
  view: ReadyView;
  rows: readonly QueryRow[];
  onOpenEntry?: (row: QueryRow) => void;
}) {
  let scroller!: HTMLDivElement;
  const listId = `query-list-${++nextListId}`;
  const [focusedEntityId, setFocusedEntityId] = createSignal<string | null>(null);
  let lastFocusedIndex = 0;

  const focusedIndex = createMemo(() => {
    const active = focusedEntityId();
    return active ? props.rows.findIndex((row) => row.entity_id === active) : -1;
  });
  const rowHeight = () =>
    parseFloat(getComputedStyle(document.documentElement).getPropertyValue("--list-row-height")) || 64;
  const virtual = createVirtualizer({
    get count() { return props.rows.length; },
    getScrollElement: () => scroller,
    estimateSize: rowHeight,
    overscan: 12,
    getItemKey: (index) => props.rows[index]?.entity_id ?? index,
    rangeExtractor: (range) => {
      const indexes = defaultRangeExtractor(range);
      const active = focusedIndex();
      if (active < 0 || indexes.includes(active)) return indexes;
      return [...indexes, active].sort((left, right) => left - right);
    },
  });
  const virtualItems = createMemo(() => virtual.getVirtualItems());
  const activeOptionId = createMemo(() => {
    const active = focusedEntityId();
    return active ? `${listId}-option-${encodeURIComponent(active)}` : undefined;
  });

  createEffect(() => {
    const rows = props.rows;
    const active = focusedEntityId();
    if (!rows.length) {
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

  function optionId(row: QueryRow) {
    return `${listId}-option-${encodeURIComponent(row.entity_id)}`;
  }

  function moveFocus(index: number) {
    const row = props.rows[index];
    if (row) setFocusedEntityId(row.entity_id);
  }

  function onKeyDown(event: KeyboardEvent) {
    const rows = props.rows;
    if (!rows.length) return;
    const index = Math.max(0, focusedIndex());
    switch (event.key) {
      case "ArrowDown": moveFocus(Math.min(rows.length - 1, index + 1)); break;
      case "ArrowUp": moveFocus(Math.max(0, index - 1)); break;
      case "Home": moveFocus(0); break;
      case "End": moveFocus(rows.length - 1); break;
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

  function accessibleName(row: QueryRow): string {
    return [row.note, ...props.view.fields.map((field) => `${field}: ${fieldValue(row, field)}`)].join(", ");
  }

  return (
    <section class="query-list-shell" aria-label={props.view.name}>
      <Show when={props.rows.length > 0} fallback={<p class="query-list-empty" role="status">No entries.</p>}>
        <div
          ref={scroller}
          class="query-list-scroll"
          role="listbox"
          aria-label={props.view.name}
          aria-activedescendant={activeOptionId()}
          tabIndex={0}
          onKeyDown={onKeyDown}
        >
          <div class="query-list-canvas" style={{ height: `${virtual.getTotalSize()}px` }}>
            <For each={virtualItems()}>
              {(item) => {
                const row = () => props.rows[item.index];
                return (
                  <div
                    id={optionId(row())}
                    class="query-list-option"
                    role="option"
                    aria-posinset={item.index + 1}
                    aria-setsize={props.rows.length}
                    aria-selected={focusedEntityId() === row().entity_id}
                    aria-label={accessibleName(row())}
                    style={{ transform: `translateY(${item.start}px)` }}
                    onClick={() => {
                      setFocusedEntityId(row().entity_id);
                      scroller.focus();
                    }}
                  >
                    <span class="query-list-entry">{row().note}</span>
                    <span class="query-list-fields">
                      <For each={props.view.fields}>
                        {(field) => (
                          <span class="query-list-field">
                            <span class="query-list-field-name">{field}</span>
                            <span>{fieldValue(row(), field)}</span>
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
    </section>
  );
}
