import { createEffect, createMemo, For, on, Show } from "solid-js";
import type { QueryRow, SavedViewSpec } from "../../host";
import { onAppearanceChange } from "../../state/appearance";
import { ruleStyleTags, ruleStyleVariables } from "../rules";
import { createRowList, rowHeightToken } from "./rowList";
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
  const listId = `query-list-${++nextListId}`;
  const rowHeight = () => rowHeightToken("--list-row-height");
  const list = createRowList({
    count: () => props.rows.length,
    keyAt: (index) => props.rows[index]?.entity_id,
    rowHeight,
    // Rows grow to hold their fields; an element with no layout yet counts as one row.
    measureElement: (element, entry) => Math.round(entry?.borderBoxSize?.[0]?.blockSize ?? (element as HTMLElement).offsetHeight) || rowHeight(),
  });
  const { virtual, scroller } = list;
  onAppearanceChange(() => {
    // A row whose size stays the same is not reported again, so each is asked here.
    scroller()?.querySelectorAll(".query-list-option").forEach((element) => virtual.measureElement(element));
  });
  const virtualItems = createMemo(() => virtual.getVirtualItems());
  const activeOptionId = createMemo(() => {
    const active = list.activeKey();
    return active ? `${listId}-option-${encodeURIComponent(active)}` : undefined;
  });

  function optionId(row: QueryRow) {
    return `${listId}-option-${encodeURIComponent(row.entity_id)}`;
  }

  function onKeyDown(event: KeyboardEvent) {
    if (!props.rows.length || list.moveByKey(event) || event.key !== "Enter") return;
    const row = props.rows[Math.max(0, list.activeIndex())];
    if (row) props.onOpenEntry?.(row, event);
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
          ref={list.attach}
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
                      aria-selected={list.activeKey() === row().entity_id}
                      aria-label={accessibleName(row())}
                      data-note={row().note}
                      data-style={ruleStyleTags(row().rules, "row")}
                      style={{ transform: `translateY(${item.start}px)`, ...ruleStyleVariables(row().rules, "row") }}
                      onClick={(event) => {
                        list.setActiveKey(row().entity_id);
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
