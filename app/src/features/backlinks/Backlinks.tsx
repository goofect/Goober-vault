import { createMemo, createResource, createSignal, createEffect, For, on, Show } from "solid-js";
import { createVirtualizer, defaultRangeExtractor } from "@tanstack/solid-virtual";
import { errorText, host, type Backlink } from "../../host";
import { openFrom } from "../tabs/tabState";
import { openNote, state } from "../../state/vault";
import { onAppearanceChange } from "../../state/appearance";
import { PanelNotice } from "../states/PanelNotice";
import { LinkLine, lineReader } from "./LinkLine";
import "./backlinks.css";

let nextTreeId = 0;

/** Notes that link here, under the note's text. Read again whenever the index changes. */
export function Backlinks(props: { path: string }) {
  let scroller!: HTMLDivElement;
  const treeId = `backlink-tree-${++nextTreeId}`;
  const rowId = (path: string) => `${treeId}-row-${encodeURIComponent(path)}`;
  const [focusedSource, setFocusedSource] = createSignal<string | null>(null);
  type Read = { path: string; found: Backlink[]; problem: string | null };
  const [links, { refetch }] = createResource(
    () => [props.path, state.indexVersion] as const,
    async ([path]): Promise<Read> => {
      try {
        return { path, found: await host.linkBacklinks(path), problem: null };
      } catch (error) {
        return { path, found: [], problem: `Could not read the links: ${errorText(error)}` };
      }
    },
    { initialValue: null as Read | null },
  );
  // `.latest` never suspends, so the workspace stays on the page while the links are read.
  const read = () => (links.latest?.path === props.path ? links.latest : undefined);
  const shown = () => read()?.found;
  const bySource = createMemo(() => {
    const groups = new Map<string, Backlink[]>();
    for (const link of shown() ?? []) {
      if (link.source_path === props.path) continue;
      const list = groups.get(link.source_path);
      if (list) list.push(link);
      else groups.set(link.source_path, [link]);
    }
    return [...groups.entries()];
  });
  // A new reader after every index change, so an edited line is read again.
  const lines = createMemo(on(() => [props.path, state.indexVersion], () => lineReader()));
  const focusedIndex = createMemo(() => bySource().findIndex(([source]) => source === focusedSource()));
  // Two lines: the note, and the line in it that links.
  const rowHeight = () =>
    2 * (parseFloat(getComputedStyle(document.documentElement).getPropertyValue("--row-height")) || 28);
  const virtual = createVirtualizer({
    get count() {
      return bySource().length;
    },
    getScrollElement: () => scroller,
    estimateSize: rowHeight,
    overscan: 12,
    getItemKey: (index) => bySource()[index]?.[0] ?? index,
    rangeExtractor: (range) => {
      const indexes = defaultRangeExtractor(range);
      const active = focusedIndex();
      if (active < 0 || indexes.includes(active)) return indexes;
      return [...indexes, active].sort((left, right) => left - right);
    },
  });
  onAppearanceChange(() => virtual.measure());
  const virtualItems = createMemo(() => virtual.getVirtualItems());
  const focusedGroup = createMemo(() => bySource()[focusedIndex()] ?? null);
  const focusedOutsideWindow = createMemo(() => {
    const index = focusedIndex();
    return index >= 0 && !virtualItems().some((item) => item.index === index);
  });
  const focusedAccessibleName = () => {
    const group = focusedGroup();
    if (!group) return "";
    const lines = group[1].map((link) => link.line);
    const summary = lines.length === 1
      ? `line ${lines[0]}`
      : lines.length > 4
        ? `lines ${lines.slice(0, 3).join(", ")}… (${lines.length})`
        : `lines ${lines.join(", ")}`;
    return `${group[0].replace(/\.md$/i, "")}, ${summary}`;
  };

  createEffect(() => {
    const groups = bySource();
    const index = groups.findIndex(([source]) => source === focusedSource());
    if (!groups.length) {
      if (focusedSource() !== null) setFocusedSource(null);
      return;
    }
    if (index < 0) setFocusedSource(groups[0][0]);
    virtual.scrollToIndex(index < 0 ? 0 : index, { align: "auto" });
  });

  function openAt(index: number, event?: MouseEvent | KeyboardEvent) {
    const group = bySource()[index];
    if (!group) return;
    setFocusedSource(group[0]);
    scroller.focus();
    void openFrom(event, () => openNote(group[0], group[1][0].line));
  }

  function onKeyDown(event: KeyboardEvent) {
    const groups = bySource();
    if (!groups.length) return;
    const index = Math.max(0, focusedIndex());
    let next = index;
    switch (event.key) {
      case "ArrowDown": next = Math.min(groups.length - 1, index + 1); break;
      case "ArrowUp": next = Math.max(0, index - 1); break;
      case "Home": next = 0; break;
      case "End": next = groups.length - 1; break;
      case "Enter":
      case " ": openAt(index, event); break;
      default: return;
    }
    if (event.key !== "Enter" && event.key !== " ") setFocusedSource(groups[next][0]);
    event.preventDefault();
  }

  return (
    <section class="backlinks" aria-label="Linked from">
      <h2 class="backlinks-title">
        <Show when={bySource().length} fallback={read()?.problem ? "Links" : shown() ? "No notes link here" : "Loading links…"}>
          Linked from {bySource().length} {bySource().length === 1 ? "note" : "notes"}
        </Show>
      </h2>
      <Show when={read()?.problem}>
        {(problem) => <PanelNotice kind="error" text={problem()} retry={() => void refetch()} />}
      </Show>
      <div
        class="backlinks-scroll"
        hidden={!!shown() && !bySource().length}
        ref={scroller}
        role="tree"
        aria-label="Backlink sources"
        aria-activedescendant={focusedIndex() >= 0 ? rowId(focusedSource()!) : undefined}
        tabIndex={0}
        onKeyDown={onKeyDown}
      >
        <div class="backlinks-canvas" style={{ height: `${virtual.getTotalSize()}px` }}>
          <For each={virtualItems()}>
            {(item) => {
              const group = () => bySource()[item.index];
              const source = () => group()?.[0] ?? "";
              const refs = () => group()?.[1] ?? [];
              const numbers = () => {
                const values = [...new Set(refs().map((link) => link.line))];
                if (values.length === 1) return `line ${values[0]}`;
                if (values.length > 4) return `lines ${values.slice(0, 3).join(", ")}… (${values.length})`;
                return `lines ${values.join(", ")}`;
              };
              return (
                <div
                  id={rowId(source())}
                  class="backlink"
                  role="treeitem"
                  aria-level={1}
                  aria-posinset={item.index + 1}
                  aria-setsize={bySource().length}
                  aria-selected={focusedSource() === source()}
                  style={{ transform: `translateY(${item.start}px)` }}
                  onClick={(event) => openAt(item.index, event)}
                  onAuxClick={(event) => { if (event.button === 1) openAt(item.index, event); }}
                >
                  <span class="backlink-head">
                    <span class="backlink-path" title={source()}>{source().replace(/\.md$/i, "")}</span>
                    <span class="backlink-lines">{numbers()}</span>
                  </span>
                  <Show when={refs()[0]}>
                    {(first) => <LinkLine read={lines()} source={source()} line={first().line} target={first().target} />}
                  </Show>
                </div>
              );
            }}
          </For>
        </div>
        <Show when={focusedOutsideWindow()}>
          <div
            id={rowId(focusedSource()!)}
            class="backlink-active-proxy"
            role="treeitem"
            aria-label={focusedAccessibleName()}
            aria-level={1}
            aria-posinset={focusedIndex() + 1}
            aria-setsize={bySource().length}
            aria-selected="true"
          />
        </Show>
      </div>
    </section>
  );
}
