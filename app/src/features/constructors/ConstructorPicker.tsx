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
  const [title, setTitle] = createSignal("");
  const [activeIndex, setActiveIndex] = createSignal(0);
  const [loading, setLoading] = createSignal(false);
  const [creating, setCreating] = createSignal(false);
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
    setTitle(current.title);
    setError(null);
    setLoading(true);
    if (!dialog.open) {
      opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
      dialog.showModal();
    }

    void host.constructorSelection(current.schemaHints).then((result) => {
      if (version !== loadVersion) return;
      const schemaIds = current.schemaId
        ? result.schema_ids.filter((schemaId) => schemaId === current.schemaId)
        : result.schema_ids;
      const selectedSchemaId = current.schemaId
        ? schemaIds[0] ?? null
        : result.selected_schema_id && schemaIds.includes(result.selected_schema_id)
          ? result.selected_schema_id
          : schemaIds.length === 1 ? schemaIds[0]! : null;
      if (current.schemaId && !schemaIds.length) {
        setError(`No constructor is declared for “${current.schemaId}”.`);
      }
      setSelection({ schema_ids: schemaIds, selected_schema_id: selectedSchemaId });
      setSelectedSchemaId(selectedSchemaId);
      const selectedIndex = selectedSchemaId ? schemaIds.indexOf(selectedSchemaId) : -1;
      setActiveIndex(Math.max(0, selectedIndex));
      setLoading(false);
      queueMicrotask(() => {
        if (version !== loadVersion || !dialog.open) return;
        if (result.schema_ids.length > 0) {
          virtual.scrollToIndex(Math.max(0, selectedIndex), { align: "auto" });
          const titleInput = dialog.querySelector<HTMLInputElement>("input");
          if (selectedSchemaId && titleInput) titleInput.focus();
          else scroller.focus();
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
    if (creating()) return;
    loadVersion += 1;
    if (dialog.open) dialog.close();
    else setRequest(null);
  };

  const choose = async (event: SubmitEvent) => {
    event.preventDefault();
    const schemaId = selectedSchemaId();
    const current = request();
    if (!schemaId || !selection()?.schema_ids.includes(schemaId) || !current?.onCreate || !title().trim()) return;
    setCreating(true);
    setError(null);
    try {
      await current.onCreate(schemaId, title().trim());
      if (request() === current) {
        loadVersion += 1;
        if (dialog.open) dialog.close();
        else setRequest(null);
      }
    } catch (cause) {
      if (request() === current) setError(`The note could not be created: ${errorText(cause)}`);
    } finally {
      setCreating(false);
    }
  };

  const createPlainNote = async () => {
    const current = request();
    if (!current?.onCreatePlainNote) return;
    setCreating(true);
    setError(null);
    try {
      await current.onCreatePlainNote();
      if (request() === current) {
        loadVersion += 1;
        if (dialog.open) dialog.close();
        else setRequest(null);
      }
    } catch (cause) {
      if (request() === current) setError(`The note could not be created: ${errorText(cause)}`);
    } finally {
      setCreating(false);
    }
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
      data-layer="overlay"
      data-dialog="constructor"
      aria-labelledby="constructor-picker-title"
      onCancel={(event) => { if (creating()) event.preventDefault(); }}
      onClose={() => {
        const activeElement = document.activeElement;
        const previous = opener;
        opener = null;
        loadVersion += 1;
        setRequest(null);
        setSelection(null);
        setSelectedSchemaId(null);
        setTitle("");
        setLoading(false);
        if (previous?.isConnected && (activeElement === dialog || dialog.contains(activeElement))) {
          previous.focus();
        }
      }}
      ref={dialog}
    >
      <h2 id="constructor-picker-title">Create a note</h2>
      <form onSubmit={choose} aria-busy={creating()}>
        <Show when={loading()}><p role="status">Loading constructors…</p></Show>
        <Show when={creating()}><p role="status">Creating note…</p></Show>
        <Show when={error()}>{(message) => <p class="constructor-picker-error" role="alert">{message()}</p>}</Show>
        <Show when={!loading() && !error() && selection()?.schema_ids.length === 0}>
          <p role="status">
            No constructor schemas are declared.
            {/* A link to a missing note: say what will be made before it is. */}
            <Show when={request()?.onCreatePlainNote && title().trim()}> “{title().trim()}” will be a plain note.</Show>
          </p>
        </Show>
        <Show when={!loading() && !error() && !!schemaIds().length}>
          <label id={`${pickerId}-title-label`} class="constructor-picker-label" for={`${pickerId}-title`}>Title</label>
          <input
            id={`${pickerId}-title`}
            class="constructor-picker-title"
            data-constructor-title
            value={title()}
            required
            disabled={creating()}
            autocomplete="off"
            onInput={(event) => setTitle(event.currentTarget.value)}
          />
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
          <button type="button" onClick={close} disabled={creating()}>Cancel</button>
          <Show when={!loading() && !error() && !!schemaIds().length}>
            <button
              type="submit"
              data-constructor-create
              disabled={creating() || !selectedSchemaId() || !title().trim() || !request()?.onCreate}
            >
              Create note
            </button>
          </Show>
          <Show when={!loading() && !error() && !schemaIds().length && request()?.onCreatePlainNote}>
            <button type="button" data-create-plain-note disabled={creating()} onClick={() => void createPlainNote()}>
              Create plain note
            </button>
          </Show>
        </div>
      </form>
    </dialog>
  );
}
