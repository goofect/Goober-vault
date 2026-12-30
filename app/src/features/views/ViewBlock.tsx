// A fenced `view` block (REQ-VUE-11). The core reads the block's body (from the open
// session's live document, or from the saved file) and runs it; this component only draws
// the rows. Live blocks use interactive view renderers; static blocks (a static mirror, a
// hover preview) show a capped, read-only rendering and say how many rows are left.
// The Markdown is never changed. A header sort lasts for the session and is never written.

import { createEffect, createSignal, For, Match, on, onCleanup, Show, Switch } from "solid-js";
import { render } from "solid-js/web";
import type {
  QueryRow, SavedViewDocument, SavedViewEdge, SavedViewField, SavedViewResult, SavedViewSort, SavedViewSpec,
  ViewBlockDiagnostic, ViewBlockResult,
} from "../../host";
import { errorText } from "../../host";
import { openNote, state as vault } from "../../state/vault";
import { QueryList } from "./QueryList";
import { rowMenu } from "./rowMenu";
import { ruleStyleTags, ruleStyleVariables } from "../rules";
import { movableField, writeCardMove } from "./boardDrag";
import { QueryBoard, mergeBoardGroups } from "./QueryBoard";
import { QueryTable } from "./QueryTable";
import { QueryTree } from "./QueryTree";
import { STATIC_VIEW_ROWS } from "./staticRows";
import { fieldKey, fieldLabel, fieldValue, fileName } from "./viewField";
import { SaveViewIcon } from "../icons";
import { IconButton } from "../icons/IconButton";

type Ready = {
  status: "ready";
  caption: string | null;
  inline: boolean;
  view: SavedViewSpec;
  rows: QueryRow[];
  groups: SavedViewResult["groups"];
  edges: SavedViewEdge[];
  total: number | null;
  nextCursor: string | null;
  loadingMore: boolean;
  diagnostics: ViewBlockDiagnostic[];
};

type BlockState =
  | { status: "loading" }
  | { status: "message"; text: string; alert: boolean }
  | Ready;

/** Whitespace-insensitive body comparison: the editor's fence text and the core's parse
 *  can differ in container indentation and line endings, never in content. */
export function sameViewBody(left: string, right: string): boolean {
  const squash = (text: string) => text.replace(/\s+/g, " ").trim();
  return squash(left) === squash(right);
}

/** Header sorts chosen in view blocks, for this app session only (D99). */
const sessionSorts = new Map<string, SavedViewSort[]>();

function sortEntry(field: SavedViewField, dir: "asc" | "desc"): SavedViewSort {
  return { field, dir };
}

function sortField(sort: SavedViewSort): SavedViewField {
  return sort.field;
}

function sortKey(path: string, body: string): string {
  return `${path}\u0000${body.replace(/\s+/g, " ").trim()}`;
}

function mergeEdges(current: readonly SavedViewEdge[], added: readonly SavedViewEdge[]): SavedViewEdge[] {
  const seen = new Set(current.map((edge) => JSON.stringify([edge.predicate, edge.source, edge.target])));
  return [...current, ...added.filter((edge) => {
    const key = JSON.stringify([edge.predicate, edge.source, edge.target]);
    if (seen.has(key)) return false;
    seen.add(key);
    return true;
  })];
}

export interface ViewBlockProps {
  /** The block body as the caller shows it. */
  body: string;
  /** The note holding the block: `"focus"` and a tree's root resolve to it. */
  path: string;
  /** `live` draws the interactive renderers; `static` a capped read-only list. */
  mode: "live" | "static";
  /** Runs the block in the core; `cursor` pages and `sort` is the session sort. */
  load: (cursor: string | null, sort: SavedViewSort[] | null) => Promise<ViewBlockResult>;
  /** Save as view, for an inline spec in a live block. */
  save?: (sort: SavedViewSort[] | null, name?: string) => Promise<SavedViewDocument>;
  onOpenEntry?: (row: QueryRow) => void;
  /** In a modal dialog the rows have no menu: it would open behind the dialog. */
  noRowMenu?: boolean;
  /** Called when the drawn height may have changed. */
  onChange?: () => void;
}

export function ViewBlock(props: ViewBlockProps) {
  const [state, setState] = createSignal<BlockState>({ status: "loading" });
  const [saveStatus, setSaveStatus] = createSignal<string | null>(null);
  const [naming, setNaming] = createSignal(false);
  const [moveStatus, setMoveStatus] = createSignal<string | null>(null);
  const key = sortKey(props.path, props.body);
  let alive = true;
  let generation = 0;
  onCleanup(() => {
    alive = false;
  });
  const set = (next: BlockState) => {
    if (!alive) return;
    setState(next);
    queueMicrotask(() => props.onChange?.());
  };
  const open = (row: QueryRow) => (props.onOpenEntry ?? ((entry: QueryRow) => void openNote(entry.note)))(row);
  const sort = () => (props.mode === "live" ? sessionSorts.get(key) ?? null : null);

  function accept(result: ViewBlockResult): Ready | BlockState {
    if (result.body !== null && !sameViewBody(result.body, props.body)) {
      return { status: "message", alert: false, text: "This view block does not match the note's current parse. Edit the block to retry." };
    }
    if (result.status === "problem") return { status: "message", alert: false, text: result.diagnostic.message };
    return {
      status: "ready",
      caption: result.caption,
      inline: result.inline,
      view: { ...result.view, fields: result.result.fields },
      rows: result.result.page.rows,
      groups: result.result.groups,
      edges: result.result.edges,
      total: result.result.total ?? null,
      nextCursor: result.result.page.next_cursor,
      loadingMore: false,
      diagnostics: result.diagnostics,
    };
  }

  /** The first page, then as many more as `rows` needs. */
  async function read(rows: number): Promise<Ready | BlockState> {
    let next = accept(await props.load(null, sort()));
    while (next.status === "ready" && next.rows.length < rows && next.nextCursor !== null) {
      const page = accept(await props.load(next.nextCursor, sort()));
      if (page.status !== "ready") return page;
      next = {
        ...next,
        rows: [...next.rows, ...page.rows],
        groups: mergeBoardGroups(next.groups, page.groups),
        edges: mergeEdges(next.edges, page.edges),
        nextCursor: page.nextCursor,
      };
    }
    return next;
  }

  function load() {
    const current = ++generation;
    const drawn = state();
    void read(drawn.status === "ready" ? drawn.rows.length : 0).then(
      (next) => {
        // An unchanged result is not redrawn: that would lose the scroll position.
        if (current === generation && JSON.stringify(next) !== JSON.stringify(state())) set(next);
      },
      (error: unknown) => {
        if (current === generation) set({ status: "message", alert: true, text: `This view could not be loaded: ${errorText(error)}` });
      },
    );
  }
  load();
  // An index pass can change any row.
  createEffect(on(() => vault.indexVersion, load, { defer: true }));

  async function loadMore(current: Ready) {
    if (current.nextCursor === null || current.loadingMore) return;
    const page = generation;
    set({ ...current, loadingMore: true });
    try {
      const next = accept(await props.load(current.nextCursor, sort()));
      if (page !== generation) return;
      if (next.status !== "ready") return set(next);
      set({
        ...current,
        rows: [...current.rows, ...next.rows],
        groups: mergeBoardGroups(current.groups, next.groups),
        edges: mergeEdges(current.edges, next.edges),
        nextCursor: next.nextCursor,
        loadingMore: false,
      });
    } catch (error: unknown) {
      if (page === generation) {
        set({ status: "message", alert: true, text: `More entries could not be loaded: ${errorText(error)}` });
      }
    }
  }

  /** A header click: the same column flips direction, another sorts ascending. */
  function sortBy(field: SavedViewField) {
    const primary = (sessionSorts.get(key) ?? (state() as Ready).view?.sort ?? [])[0];
    const same = primary && fieldKey(sortField(primary)) === fieldKey(field);
    const dir = same && primary.dir === "asc" ? "desc" : "asc";
    sessionSorts.set(key, [
      sortEntry(field, dir),
      { field: { file: "name" }, dir: "asc" },
      { field: { file: "path" }, dir: "asc" },
    ]);
    load();
  }

  async function saveAsView(name?: string) {
    if (!props.save) return;
    setNaming(false);
    setSaveStatus("Saving…");
    try {
      const saved = await props.save(sort(), name);
      if (alive) setSaveStatus(`Saved as view “${saved.view.id}”.`);
    } catch (error: unknown) {
      if (alive) setSaveStatus(`The view could not be saved: ${errorText(error)}`);
    }
  }

  // Only a saved view can be written through: the core finds its `on_drop` by ID.
  const moveCard = (ready: Ready) => {
    if (ready.inline || vault.readOnly || movableField(ready.view) === null) return undefined;
    return (row: QueryRow, value: unknown) => void writeCardMove(ready.view.id, row, value).then((message) => {
      setMoveStatus(message);
      queueMicrotask(() => props.onChange?.());
    });
  };

  const info = (ready: Ready) => ready.diagnostics.filter((d) => d.severity === "info").map((d) => d.message).join(" ");
  const shownRows = (ready: Ready) => (props.mode === "static" ? ready.rows.slice(0, STATIC_VIEW_ROWS) : ready.rows);
  const remaining = (ready: Ready) => Math.max(0, (ready.total ?? ready.rows.length) - shownRows(ready).length);

  return (
    <Switch>
      <Match when={state().status === "loading"}>
        <p class="view-block-message" role="status">Loading view…</p>
      </Match>
      <Match when={state().status === "message" ? (state() as { text: string; alert: boolean }) : null}>
        {(message) => <p class="view-block-message" role={message().alert ? "alert" : "status"}>{message().text}</p>}
      </Match>
      <Match when={state().status === "ready" ? (state() as Ready) : null}>
        {(ready) => (
          <section ref={(section) => { if (!props.noRowMenu) rowMenu(section); }} class="view-block-body" aria-label={ready().caption ?? ready().view.name}>
            <Show when={ready().caption || info(ready()) || (props.save && ready().inline)}>
              <div class="view-block-header">
                <Show when={ready().caption}>
                  <span class="view-block-caption">{ready().caption}</span>
                </Show>
                <Show when={info(ready())}>
                  {/* Info diagnostics show only on hover or to assistive technology (W1). */}
                  <span class="view-block-info" role="note" title={info(ready())} aria-label={info(ready())}>ⓘ</span>
                </Show>
                <Show when={props.mode === "live" && props.save && ready().inline}>
                  <IconButton class="view-block-save" label="Save as view" icon={SaveViewIcon} press={() => {
                    // A captioned block has its name already.
                    if (ready().caption) void saveAsView();
                    else setNaming((open) => !open);
                  }} />
                </Show>
                <Show when={naming()}>
                  <form class="view-block-name" onSubmit={(event) => {
                    event.preventDefault();
                    const name = new FormData(event.currentTarget).get("name");
                    void saveAsView(String(name ?? "").trim());
                  }} onKeyDown={(event) => { if (event.key === "Escape") { event.preventDefault(); setNaming(false); } }}>
                    <input name="name" aria-label="Name of the view" placeholder="Name" autocomplete="off" required
                      ref={(input) => queueMicrotask(() => input.focus())} />
                  </form>
                </Show>
                <Show when={saveStatus()}>
                  <span class="view-block-save-status" role="status">{saveStatus()}</span>
                </Show>
              </div>
            </Show>
            <Show when={props.mode === "live"} fallback={<StaticRows ready={ready()} rows={shownRows(ready())} remaining={remaining(ready())} />}>
              <Switch fallback={<p class="view-block-message" role="status">{ready().view.kind === "graph" ? "Open this view in a canvas panel." : `The ${ready().view.kind} view renderer is not available yet.`}</p>}>
                <Match when={ready().view.kind === "table"}>
                  <QueryTable view={ready().view} rows={ready().rows} onOpenEntry={open} sort={sessionSorts.get(key) ?? ready().view.sort} onSort={sortBy} />
                </Match>
                <Match when={ready().view.kind === "list"}>
                  <QueryList view={ready().view} rows={ready().rows} onOpenEntry={open} />
                </Match>
                <Match when={ready().view.kind === "board"}>
                  <QueryBoard
                    view={ready().view}
                    rows={ready().rows}
                    groups={ready().groups}
                    partial={ready().nextCursor !== null}
                    onOpenEntry={open}
                    boardKey={key}
                    onMove={moveCard(ready())}
                  />
                  <Show when={moveStatus()}>
                    <p class="view-block-message" role="status">{moveStatus()}</p>
                  </Show>
                </Match>
                <Match when={ready().view.kind === "tree" && ready().view.tree ? ready().view.tree : null}>
                  {(tree) => (
                    <QueryTree
                      view={{ ...ready().view, tree: tree() }}
                      rows={ready().rows}
                      edges={ready().edges}
                      focusedNote={props.path}
                      wholeWhenUnrelated
                      onOpenEntry={open}
                    />
                  )}
                </Match>
              </Switch>
              <Show when={ready().nextCursor !== null}>
                <button
                  class="saved-view-load-more"
                  type="button"
                  disabled={ready().loadingMore}
                  onClick={() => void loadMore(ready())}
                >
                  {ready().loadingMore ? "Loading…" : "Load more entries"}
                </button>
              </Show>
            </Show>
          </section>
        )}
      </Match>
    </Switch>
  );
}

/** A read-only drawing of the first rows: a table for table views, a list otherwise. */
function StaticRows(props: { ready: Ready; rows: QueryRow[]; remaining: number }) {
  const fields = () => props.ready.view.fields.filter((field) => typeof field === "string" || field.file !== "name");
  return (
    <>
      <Switch fallback={
        <Show when={props.rows.length > 0} fallback={<p class="view-block-message" role="status">No entries.</p>}>
          <ul class="view-block-static-list">
            <For each={props.rows}>{(row) => <li data-style={ruleStyleTags(row.rules, "row")} style={ruleStyleVariables(row.rules, "row")}>{fileName(row.note)}</li>}</For>
          </ul>
        </Show>
      }>
        <Match when={props.ready.view.kind === "board"}>
          <QueryBoard
            view={props.ready.view}
            rows={props.rows}
            groups={props.ready.groups}
            partial={props.remaining > 0}
            readOnly
          />
        </Match>
        <Match when={props.ready.view.kind === "table"}>
          <Show when={props.rows.length > 0} fallback={<p class="view-block-message" role="status">No entries.</p>}>
            {/* A wide table scrolls here: the block around it keeps the note's width. */}
            <div class="view-block-static-scroll">
              <table class="view-block-static-table">
                <thead>
                  <tr>
                    <th scope="col">Name</th>
                    <For each={fields()}>{(field) => <th scope="col">{fieldLabel(field)}</th>}</For>
                  </tr>
                </thead>
                <tbody>
                  <For each={props.rows}>
                    {(row) => (
                      <tr data-style={ruleStyleTags(row.rules, "row")} style={ruleStyleVariables(row.rules, "row")}>
                        <td>{fileName(row.note)}</td>
                        <For each={fields()}>{(field) => <td>{fieldValue(row, field)}</td>}</For>
                      </tr>
                    )}
                  </For>
                </tbody>
              </table>
            </div>
          </Show>
        </Match>
      </Switch>
      <Show when={props.remaining > 0}>
        <p class="view-block-more" role="status">{props.remaining === 1 ? "1 more entry" : `${props.remaining} more entries`}</p>
      </Show>
    </>
  );
}

/** Mounts a view block into a widget or preview; returns its disposer. */
export function mountViewBlock(container: HTMLElement, props: ViewBlockProps): () => void {
  return render(() => <ViewBlock {...props} />, container);
}
