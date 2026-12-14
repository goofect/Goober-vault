import { createEffect, createMemo, createSignal, For, onCleanup, Show } from "solid-js";
import { createVirtualizer, defaultRangeExtractor } from "@tanstack/solid-virtual";
import { errorText, host, type ConstructorSelection } from "../../host";
import { request, setRequest } from "./pickerState";
import "./constructors.css";

let nextPickerId = 0;

export function ConstructorPicker() {
  let dialog!: HTMLDialogElement;
  let scroller!: HTMLDivElement;
  let opener: HTMLElement | null = null;
  let loadVersion = 0;
  const pickerId = `constructor-picker-${++nextPickerId}`;
  const [selection, setSelection] = createSignal<ConstructorSelection | null>(null);
  const [selectedSchemaId, setSelectedSchemaId] = createSignal<string | null>(null);
  const [activeIndex, setActiveIndex] = createSignal(0);
  const [loading, setLoading] = createSignal(false);
  const [error, setError] = createSignal<string | null>(null);
  const virtual = createVirtualizer({
    get count() { return selection()?.schema_ids.length ?? 0; },
    getScrollElement: () => scroller,
    estimateSize: () => parseFloat(getComputedStyle(document.documentElement).getPropertyValue("--row-height")) || 28,
    overscan: 8,
    getItemKey: (index) => selection()?.schema_ids[index] ?? index,
    rangeExtractor: (range) => {
      const indexes = defaultRangeExtractor(range);
      const active = activeIndex();
      if (active < 0 || active >= (selection()?.schema_ids.length ?? 0) || indexes.includes(active)) return indexes;
      return [...indexes, active].sort((left, right) => left - right);
    },
  });
  const virtualItems = createMemo(() => virtual.getVirtualItems());
  const schemaIds = createMemo(() => selection()?.schema_ids ?? []);
  const activeOptionId = createMemo(() => {
    const schemaId = schemaIds()[activeIndex()];
    return schemaId === undefined ? undefined : optionId(schemaId);
  });
  const listHeight = createMemo(() => {
    const rowHeight = parseFloat(getComputedStyle(document.documentElement).getPropertyValue("--row-height")) || 28;
    return `${Math.min(schemaIds().length, 8) * rowHeight}px`;
  });

  onCleanup(() => {
    loadVersion += 1;
    if (dialog.open) dialog.close();
    setRequest(null);
  });

  function optionId(schemaId: string) {
    return `${pickerId}-option-${encodeURIComponent(schemaId)}`;
  }

  createEffect(() => {
    const current = request();
    if (!current) return;

    const version = ++loadVersion;
    setSelection(null);
    setSelectedSchemaId(null);
    setError(null);
    setLoading(true);
    if (!dialog.open) {
      opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
      dialog.showModal();
    }

    void host.constructorSelection(current.schemaHints).then((result) => {
      if (version !== loadVersion) return;
      setSelection(result);
      setSelectedSchemaId(
        result.selected_schema_id && result.schema_ids.includes(result.selected_schema_id)
          ? result.selected_schema_id
          : null,
      );
      const selectedIndex = result.selected_schema_id
        ? result.schema_ids.indexOf(result.selected_schema_id)
        : -1;
      setActiveIndex(Math.max(0, selectedIndex));
      setLoading(false);
      queueMicrotask(() => {
        if (version !== loadVersion || !dialog.open) return;
        if (result.schema_ids.length > 0) {
          virtual.scrollToIndex(Math.max(0, selectedIndex), { align: "auto" });
          scroller.focus();
        } else {
          dialog.querySelector<HTMLButtonElement>("button")?.focus();
        }
      });
    }).catch((cause: unknown) => {
      if (version !== loadVersion) return;
      setError(`Constructors could not be loaded: ${errorText(cause)}`);
      setLoading(false);
    });
  });

  const close = () => {
    loadVersion += 1;
    if (dialog.open) dialog.close();
    else setRequest(null);
  };

  const choose = (event: SubmitEvent) => {
    event.preventDefault();
    const schemaId = selectedSchemaId();
    if (!schemaId || !selection()?.schema_ids.includes(schemaId)) return;
    const onChoose = request()?.onChoose;
    close();
    onChoose?.(schemaId);
  };

  const onListKeyDown = (event: KeyboardEvent) => {
    const ids = schemaIds();
    if (!ids.length) return;
    const index = Math.max(0, Math.min(activeIndex(), ids.length - 1));
    let next = index;
    switch (event.key) {
      case "ArrowDown": next = Math.min(ids.length - 1, index + 1); break;
      case "ArrowUp": next = Math.max(0, index - 1); break;
      case "Home": next = 0; break;
      case "End": next = ids.length - 1; break;
      case "Enter":
      case " ":
        setSelectedSchemaId(ids[index]);
        event.preventDefault();
        return;
      default: return;
    }
    setActiveIndex(next);
    virtual.scrollToIndex(next, { align: "auto" });
    event.preventDefault();
  };

  return (
    <dialog
      class="command-palette constructor-picker"
      aria-labelledby="constructor-picker-title"
      onClose={() => {
        const activeElement = document.activeElement;
        const previous = opener;
        opener = null;
        loadVersion += 1;
        setRequest(null);
        setSelection(null);
        setSelectedSchemaId(null);
        setLoading(false);
        if (previous?.isConnected && (activeElement === dialog || dialog.contains(activeElement))) {
          previous.focus();
        }
      }}
      ref={dialog}
    >
      <h2 id="constructor-picker-title">Choose a constructor</h2>
      <form onSubmit={choose}>
        <Show when={loading()}><p role="status">Loading constructors…</p></Show>
        <Show when={error()}>{(message) => <p class="constructor-picker-error" role="alert">{message()}</p>}</Show>
        <Show when={!loading() && !error() && selection()?.schema_ids.length === 0}>
          <p role="status">No constructor schemas are declared.</p>
        </Show>
        <p id={`${pickerId}-label`} class="constructor-picker-label" hidden={!schemaIds().length}>Schema</p>
        <div
          class="constructor-picker-options"
          ref={scroller}
          role="listbox"
          aria-labelledby={`${pickerId}-label`}
          aria-activedescendant={activeOptionId()}
          tabIndex={0}
          hidden={loading() || !!error() || !schemaIds().length}
          style={{ height: listHeight() }}
          onKeyDown={onListKeyDown}
        >
          <div class="constructor-picker-canvas" style={{ height: `${virtual.getTotalSize()}px` }}>
            <For each={virtualItems()}>
              {(item) => {
                const schemaId = () => schemaIds()[item.index];
                return (
                  <div
                    id={optionId(schemaId())}
                    class="constructor-picker-option"
                    role="option"
                    aria-posinset={item.index + 1}
                    aria-setsize={schemaIds().length}
                    aria-selected={selectedSchemaId() === schemaId()}
                    data-active={activeIndex() === item.index}
                    title={schemaId()}
                    style={{ transform: `translateY(${item.start}px)` }}
                    onClick={() => {
                      setActiveIndex(item.index);
                      setSelectedSchemaId(schemaId());
                      scroller.focus();
                    }}
                  >
                    <span>{schemaId()}</span>
                  </div>
                );
              }}
            </For>
          </div>
        </div>
        <div class="constructor-picker-actions">
          <button type="button" onClick={close}>Cancel</button>
          <button
            type="submit"
            data-constructor-use
            disabled={loading() || !!error() || !selectedSchemaId()}
          >
            Use constructor
          </button>
        </div>
      </form>
    </dialog>
  );
}
