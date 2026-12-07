import { createVirtualizer } from "@tanstack/solid-virtual";
import { createEffect, createMemo, For } from "solid-js";
import type { TreeEntry } from "../../host";
import { openNote, setExpanded, setState, state } from "../../state/vault";

/** A DOM id for a row: paths contain spaces, which ids may not. */
const rowId = (path: string) => `tree-${encodeURIComponent(path)}`;

/** Only the rows not hidden inside a collapsed folder, in display order. */
function visibleRows(): TreeEntry[] {
  const out: TreeEntry[] = [];
  let hideDeeperThan = Infinity;
  for (const e of state.entries) {
    if (e.depth > hideDeeperThan) continue;
    hideDeeperThan = Infinity;
    out.push(e);
    if (e.kind === "folder" && !state.expanded[e.path]) hideDeeperThan = e.depth;
  }
  return out;
}

export function FileTree() {
  let scroller!: HTMLDivElement;
  const rows = createMemo(visibleRows);
  const rowHeight = () =>
    parseFloat(getComputedStyle(document.documentElement).getPropertyValue("--row-height")) || 28;

  const virtual = createVirtualizer({
    get count() {
      return rows().length;
    },
    getScrollElement: () => scroller,
    estimateSize: rowHeight,
    overscan: 12,
  });

  const cursorIndex = createMemo(() => rows().findIndex((r) => r.path === state.cursor));

  // Keep the keyboard row in view when it changes (also when a note opens from search).
  createEffect(() => {
    const i = cursorIndex();
    if (i >= 0) virtual.scrollToIndex(i, { align: "auto" });
  });

  function activate(e: TreeEntry) {
    setState("cursor", e.path);
    if (e.kind === "folder") setExpanded(e.path, !state.expanded[e.path]);
    else void openNote(e.path);
  }

  function onKeyDown(ev: KeyboardEvent) {
    const list = rows();
    if (!list.length) return;
    const i = Math.max(0, cursorIndex());
    const e = list[i];
    const move = (to: number) => setState("cursor", list[Math.min(list.length - 1, Math.max(0, to))].path);
    switch (ev.key) {
      case "ArrowDown": move(cursorIndex() < 0 ? 0 : i + 1); break;
      case "ArrowUp": move(i - 1); break;
      case "Home": move(0); break;
      case "End": move(list.length - 1); break;
      case "Enter": activate(e); break;
      case "ArrowRight":
        if (e.kind === "folder" && !state.expanded[e.path]) setExpanded(e.path, true);
        else move(i + 1);
        break;
      case "ArrowLeft":
        if (e.kind === "folder" && state.expanded[e.path]) setExpanded(e.path, false);
        else if (e.parent !== null) setState("cursor", state.entries[e.parent]?.path ?? null);
        break;
      default: return;
    }
    ev.preventDefault();
  }

  return (
    <div
      class="tree"
      ref={scroller}
      role="tree"
      aria-label="Files"
      tabIndex={0}
      aria-activedescendant={state.cursor !== null ? rowId(state.cursor) : undefined}
      onKeyDown={onKeyDown}
    >
      <div class="tree-canvas" style={{ height: `${virtual.getTotalSize()}px` }}>
        <For each={virtual.getVirtualItems()}>
          {(item) => {
            const e = () => rows()[item.index];
            return (
              <div
                id={rowId(e().path)}
                class="tree-row"
                role="treeitem"
                data-kind={e().kind}
                aria-level={e().depth + 1}
                aria-expanded={e().kind === "folder" ? !!state.expanded[e().path] : undefined}
                aria-selected={state.cursor === e().path}
                aria-current={state.current === e().path ? "page" : undefined}
                style={{ transform: `translateY(${item.start}px)`, "--depth": String(e().depth) }}
                onClick={() => activate(e())}
                title={e().path}
              >
                {e().name}
              </div>
            );
          }}
        </For>
      </div>
    </div>
  );
}
