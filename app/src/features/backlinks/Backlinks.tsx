import { createMemo, For, on, Show } from "solid-js";
import { host, type Backlink } from "../../host";
import { openFrom } from "../tabs/tabState";
import { openNote, state } from "../../state/vault";
import { PanelNotice } from "../states/PanelNotice";
import { createRowList, rowHeightToken } from "../views/rowList";
import { LinkLine, lineReader } from "./LinkLine";
import { linksOf } from "./linksOf";
import "./backlinks.css";

let nextTreeId = 0;

/** Notes that link here, under the note's text. Read again whenever the index changes. */
export function Backlinks(props: { path: string }) {
  const treeId = `backlink-tree-${++nextTreeId}`;
  const rowId = (path: string) => `${treeId}-row-${encodeURIComponent(path)}`;
  const { read, refetch } = linksOf(() => props.path, (path) => host.linkBacklinks(path));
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
  const list = createRowList({
    count: () => bySource().length,
    keyAt: (index) => bySource()[index]?.[0],
    // Two lines: the note, and the line in it that links.
    rowHeight: () => 2 * rowHeightToken("--row-height"),
  });
  const { virtual, scroller, activeKey: focusedSource, activeIndex: focusedIndex } = list;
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

  function openAt(index: number, event?: MouseEvent | KeyboardEvent) {
    const group = bySource()[index];
    if (!group) return;
    list.setActiveKey(group[0]);
    scroller()?.focus();
    void openFrom(event, () => openNote(group[0], group[1][0].line));
  }

  function onKeyDown(event: KeyboardEvent) {
    if (!bySource().length || list.moveByKey(event) || (event.key !== "Enter" && event.key !== " ")) return;
    openAt(Math.max(0, focusedIndex()), event);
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
        ref={list.attach}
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
