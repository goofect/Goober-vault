import { createEffect, createMemo, createSignal, onCleanup, Show } from "solid-js";
import type { QueryRow, SavedViewEdge, SavedViewSpec } from "../../host";
import { errorText, host } from "../../host";
import { openNote, state } from "../../state/vault";
import { QueryList } from "./QueryList";
import { QueryTable } from "./QueryTable";
import { QueryTree } from "./QueryTree";

type ListOrTableView = Omit<SavedViewSpec, "kind"> & { kind: "list" | "table" };
type TreeView = Omit<SavedViewSpec, "kind" | "tree"> & {
  kind: "tree";
  tree: NonNullable<SavedViewSpec["tree"]>;
};
type RenderableView = ListOrTableView | TreeView;

type ReadyState = {
  status: "ready";
  view: RenderableView;
  rows: QueryRow[];
  edges: SavedViewEdge[];
  focusedNote: string | null;
  nextCursor: string | null;
  loadingMore: boolean;
};

type PanelState =
  | { status: "loading" }
  | { status: "message"; text: string }
  | { status: "error"; text: string }
  | ReadyState;

const PAGE_SIZE = 100;

function isRenderableView(view: SavedViewSpec): view is RenderableView {
  return view.kind === "table" || view.kind === "list" || (view.kind === "tree" && view.tree !== null);
}

function isTreeView(view: RenderableView): view is TreeView {
  return view.kind === "tree";
}

function mergeEdges(current: readonly SavedViewEdge[], added: readonly SavedViewEdge[]): SavedViewEdge[] {
  const merged = new Map<string, SavedViewEdge>();
  for (const edge of [...current, ...added]) {
    const key = JSON.stringify([edge.predicate, edge.source, edge.target]);
    const previous = merged.get(key);
    if (!previous) {
      merged.set(key, { ...edge, origins: [...edge.origins] });
    } else {
      merged.set(key, { ...previous, origins: [...new Set([...previous.origins, ...edge.origins])] });
    }
  }
  return [...merged.values()];
}

/** Displays a saved view in a declared workspace panel. The panel is read-only. */
export function SavedViewPanel(props: { source: unknown; scope: unknown }) {
  const [panelState, setPanelState] = createSignal<PanelState>({ status: "loading" });
  let requestSequence = 0;

  createEffect(() => {
    const source = props.source;
    const scope = props.scope;
    const vaultKey = state.vaultKey;
    const focusedNote = scope === "follows_focus" ? state.current : null;
    const sequence = ++requestSequence;
    onCleanup(() => {
      if (sequence === requestSequence) requestSequence += 1;
    });

    if (typeof source !== "string" || !source.trim()) {
      setPanelState({ status: "message", text: "This panel does not name a saved view." });
      return;
    }
    if (scope !== "follows_focus" && scope !== "whole_vault") {
      setPanelState({ status: "message", text: "This panel scope is not available yet." });
      return;
    }
    if (!vaultKey) {
      setPanelState({ status: "message", text: "Open a vault to show this view." });
      return;
    }

    setPanelState({ status: "loading" });
    void (async () => {
      try {
        const document = await host.savedViewRead(source);
        if (sequence !== requestSequence) return;
        const view = document.view;
        if (view.id !== source) {
          setPanelState({ status: "error", text: "The saved view response did not match the requested ID." });
          return;
        }
        if (!isRenderableView(view)) {
          setPanelState({ status: "message", text: `The ${view.kind} view renderer is not available yet.` });
          return;
        }
        if (view.kind === "tree" && (scope !== "follows_focus" || focusedNote === null)) {
          setPanelState({
            status: "message",
            text: "This tree view needs a focused note in a follows-focus panel.",
          });
          return;
        }
        const queryFocusedNote = focusedNote;

        const result = await host.savedViewRun({
          id: source,
          focused_note: queryFocusedNote,
          cursor: null,
          page_size: PAGE_SIZE,
        });
        if (sequence !== requestSequence) return;
        if (result.view_id !== source) {
          setPanelState({ status: "error", text: "The saved view result did not match the requested ID." });
          return;
        }
        setPanelState({
          status: "ready",
          view,
          rows: result.page.rows,
          edges: result.edges,
          focusedNote: queryFocusedNote,
          nextCursor: result.page.next_cursor,
          loadingMore: false,
        });
      } catch (error: unknown) {
        if (sequence === requestSequence) {
          setPanelState({ status: "error", text: `Saved view could not be loaded: ${errorText(error)}` });
        }
      }
    })();
  });

  async function loadMore(current: ReadyState) {
    const sequence = requestSequence;
    const source = props.source;
    const focusedNote = current.focusedNote;
    if (typeof source !== "string" || current.nextCursor === null || current.loadingMore) return;
    setPanelState({ ...current, loadingMore: true });
    try {
      const result = await host.savedViewRun({
        id: source,
        focused_note: focusedNote,
        cursor: current.nextCursor,
        page_size: PAGE_SIZE,
      });
      if (sequence !== requestSequence) return;
      if (result.view_id !== source) {
        setPanelState({ status: "error", text: "The saved view result did not match the requested ID." });
        return;
      }
      setPanelState({
        ...current,
        rows: [...current.rows, ...result.page.rows],
        edges: mergeEdges(current.edges, result.edges),
        nextCursor: result.page.next_cursor,
        loadingMore: false,
      });
    } catch (error: unknown) {
      if (sequence === requestSequence) {
        setPanelState({ status: "error", text: `More entries could not be loaded: ${errorText(error)}` });
      }
    }
  }

  const content = createMemo(() => {
    const current = panelState();
    if (current.status === "loading") return <p role="status">Loading view…</p>;
    if (current.status === "message") return <p role="status">{current.text}</p>;
    if (current.status === "error") return <p role="alert">{current.text}</p>;

    const renderer = current.view.kind === "table"
      ? <QueryTable
          view={current.view}
          rows={current.rows}
          onOpenEntry={(row) => void openNote(row.note)}
        />
      : current.view.kind === "list"
      ? <QueryList
          view={current.view}
          rows={current.rows}
          onOpenEntry={(row) => void openNote(row.note)}
        />
      : isTreeView(current.view) ? <QueryTree
          view={current.view}
          rows={current.rows}
          edges={current.edges}
          focusedNote={current.focusedNote}
          onOpenEntry={(row) => void openNote(row.note)}
        />
      : null;

    return (
      <section class="saved-view-panel" aria-label={current.view.name}>
        {renderer}
        <Show when={current.nextCursor !== null}>
          <button
            class="saved-view-load-more"
            type="button"
            disabled={current.loadingMore}
            onClick={() => void loadMore(current)}
          >
            {current.loadingMore ? "Loading…" : "Load more entries"}
          </button>
        </Show>
      </section>
    );
  });

  return <div class="saved-view-panel-host">{content()}</div>;
}
