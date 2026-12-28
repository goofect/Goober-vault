import { createEffect, createMemo, createSignal, For, on, Show, onMount } from "solid-js";
import { createVirtualizer, defaultRangeExtractor } from "@tanstack/solid-virtual";
import type { QueryRow, SavedViewSpec } from "../../host";
import { onAppearanceChange } from "../../state/appearance";
import { ruleStyleTags, ruleStyleVariables } from "../rules";
import { besideName, fieldLabel, fieldValue, fileName, folderName } from "./viewField";
import { PanelNotice } from "../states/PanelNotice";

type ReadyView = Pick<SavedViewSpec, "name" | "fields">;

let nextListId = 0;

/** A virtualized, keyboard-navigable list renderer for declared views. */
export function QueryList(props: {
  view: ReadyView;
  rows: readonly QueryRow[];
  onOpenEntry?: (row: QueryRow, event?: MouseEvent | KeyboardEvent) => void;
}) {
  // A signal, so the virtualizer moves to each new scroller: it comes and goes with the rows.
  // Set once mounted: before that the element belongs to no window and cannot be observed.
  const [scroller, setScroller] = createSignal<HTMLDivElement>();
  const listId = `query-list-${++nextListId}`;
  const [focusedEntityId, setFocusedEntityId] = createSignal<string | null>(null);
  let lastFocusedIndex = 0;

  const focusedIndex = createMemo(() => {
    const active = focusedEntityId();
    return active ? props.rows.findIndex((row) => row.entity_id === active) : -1;
  });
  const rowHeight = () => Number.parseFloat(getComputedStyle(document.documentElement).getPropertyValue("--list-row-height"));
  const virtual = createVirtualizer({
    get count() { return props.rows.length; },
    getScrollElement: () => scroller() ?? null,
    estimateSize: rowHeight,
    // Rows grow to hold their fields; an element with no layout yet counts as one row.
    measureElement: (element, entry) => Math.round(entry?.borderBoxSize?.[0]?.blockSize ?? (element as HTMLElement).offsetHeight) || rowHeight(),
    overscan: 12,
    getItemKey: (index) => props.rows[index]?.entity_id ?? index,
    rangeExtractor: (range) => {
      const indexes = defaultRangeExtractor(range);
      const active = focusedIndex();
      if (active < 0 || indexes.includes(active)) return indexes;
      return [...indexes, active].sort((left, right) => left - right);
    },
  });
  onAppearanceChange(() => {
    virtual.measure();
    // A row whose size stays the same is not reported again, so each is asked here.
    scroller()?.querySelectorAll(".query-list-option").forEach((element) => virtual.measureElement(element));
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
  });

  function optionId(row: QueryRow) {
    return `${listId}-option-${encodeURIComponent(row.entity_id)}`;
  }

  function moveFocus(index: number) {
    const row = props.rows[index];
    if (!row) return;
    setFocusedEntityId(row.entity_id);
    // Only a move by the person scrolls: rows read again leave the view where it is.
    virtual.scrollToIndex(index, { align: "auto" });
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
        if (row) props.onOpenEntry?.(row, event);
        event.preventDefault();
        return;
      }
      default: return;
    }
    event.preventDefault();
  }

  function accessibleName(row: QueryRow): string {
    return [
      fileName(row.note),
      row.note,
      ...props.view.fields.map((field) => `${fieldLabel(field)}: ${fieldValue(row, field)}`),
    ].join(", ");
  }

  return (
    <section class="query-list-shell" aria-label={props.view.name}>
      <Show when={props.rows.length > 0} fallback={<PanelNotice kind="empty" class="query-list-empty" text="No entries." />}>
        <div
          ref={(element) => onMount(() => setScroller(element))}
          class="query-list-scroll"
          role="listbox"
          aria-label={props.view.name}
          aria-activedescendant={activeOptionId()}
          tabIndex={0}
          onKeyDown={onKeyDown}
        >
          <div class="query-list-canvas" style={{ height: `${virtual.getTotalSize()}px` }}>
            <For each={virtualItems()}>
              {(item) => (
                // rows can shrink before the virtualizer drops the item: no row, no element.
                <Show when={props.rows[item.index]}>
                  {(row) => (
                    <div
                      // Measured again when the element comes to show other rows or fields.
                      ref={(element) => createEffect(on(() => [row(), props.view.fields], () => virtual.measureElement(element)))}
                      data-index={item.index}
                      id={optionId(row())}
                      class="query-list-option"
                      role="option"
                      aria-posinset={item.index + 1}
                      aria-setsize={props.rows.length}
                      aria-selected={focusedEntityId() === row().entity_id}
                      aria-label={accessibleName(row())}
                      data-note={row().note}
                      data-style={ruleStyleTags(row().rules, "row")}
                      style={{ transform: `translateY(${item.start}px)`, ...ruleStyleVariables(row().rules, "row") }}
                      onClick={(event) => {
                        setFocusedEntityId(row().entity_id);
                        scroller()?.focus();
                        props.onOpenEntry?.(row(), event);
                      }}
                    >
                      <span class="query-list-entry-cell">
                        <span class="query-list-entry">{fileName(row().note)}</span>
                        <Show when={folderName(row().note)}>{(folder) => <span class="query-list-path">{folder()}</span>}</Show>
                      </span>
                      <span class="query-list-fields">
                        <For each={besideName(props.view.fields)}>
                          {(field) => (
                            <span class="query-list-field">
                              <span class="query-list-field-name">{fieldLabel(field)}</span>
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
    </section>
  );
}
