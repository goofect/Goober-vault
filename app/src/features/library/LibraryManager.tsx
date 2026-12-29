// The library manager (W8 L1): add folders and EPUB files after seeing what indexing
// them would take, watch indexing, and choose which works this vault uses.

import { createSignal, For, onCleanup, onMount, Show } from "solid-js";
import { libraryApi } from "../../host/api/library";
import { errorText, host } from "../../host";
import type { SourceEstimate, WorkInfo, WorkStatus } from "../../host";
import { state } from "../../state/vault";

const STATUS_LABELS: Record<WorkStatus, string> = {
  queued: "Waiting to index",
  indexing: "Indexing",
  paused: "Paused",
  ready: "Ready",
  failed: "Indexing failed",
  unavailable: "Source not found",
};

const PASS_LABELS = ["", "Titles", "Leads", "Full text", "Links"];

export function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  const units = ["KB", "MB", "GB", "TB"];
  let value = bytes / 1024;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return `${value.toFixed(value < 10 ? 1 : 0)} ${units[unit]}`;
}

interface Progress {
  pass: number;
  done: number;
  total: number;
}

export function LibraryManager() {
  const [works, setWorks] = createSignal<WorkInfo[]>([]);
  const [progress, setProgress] = createSignal<Record<string, Progress>>({});
  const [estimate, setEstimate] = createSignal<SourceEstimate | null>(null);
  const [converting, setConverting] = createSignal(false);
  const [converted, setConverted] = createSignal<string | null>(null);
  const [error, setError] = createSignal<string | null>(null);
  const [budget, setBudget] = createSignal("");

  async function refresh() {
    try {
      setWorks(await libraryApi.libraryList());
    } catch (e) {
      setError(errorText(e));
    }
  }

  onMount(() => {
    void refresh();
    let stop: (() => void) | undefined;
    let closed = false;
    void libraryApi.onLibraryEvent((event) => {
      if (event.type === "progress") {
        setProgress({ ...progress(), [event.work_id]: { pass: event.pass, done: event.done, total: event.total } });
      } else {
        void refresh();
      }
    }).then((unlisten) => {
      if (closed) unlisten();
      else stop = unlisten;
    });
    onCleanup(() => {
      closed = true;
      stop?.();
    });
  });

  async function act(action: () => Promise<unknown>) {
    try {
      await action();
      setError(null);
    } catch (e) {
      setError(errorText(e));
    }
    await refresh();
  }

  /** Writes a ZIM file beside the picked PDF, then offers it like any other work. */
  async function convert() {
    try {
      const pdf = await host.pickFile("Convert a PDF file", ["pdf"]);
      if (!pdf) return;
      setEstimate(null);
      setError(null);
      setConverting(true);
      const zim = await libraryApi.libraryConvertPdf(pdf);
      setConverted(zim);
      offer(await libraryApi.libraryInspect(zim));
    } catch (e) {
      setError(errorText(e));
    } finally {
      setConverting(false);
    }
  }

  function offer(found: SourceEstimate) {
    setEstimate(found);
    if (found.disk_budget_bytes !== null) setBudget(String(Math.round(found.disk_budget_bytes / 1024 / 1024)));
    setError(null);
  }

  async function pick(kind: "folder" | "epub" | "zim") {
    try {
      const path = kind === "folder"
        ? await host.pickFolder("Add a folder of articles")
        : kind === "epub"
          ? await host.pickFile("Add an EPUB file", ["epub"])
          : await host.pickFile("Add a ZIM file", ["zim"]);
      if (!path) return;
      setConverted(null);
      offer(await libraryApi.libraryInspect(path));
    } catch (e) {
      setError(errorText(e));
    }
  }

  async function add(light: boolean) {
    const found = estimate();
    if (!found) return;
    setEstimate(null);
    await act(() => libraryApi.libraryAddWork(found.source_path, light));
  }

  async function remove(work: WorkInfo) {
    const yes = await host.askYesNo(
      `Remove “${work.name}” from the library? Its index is deleted; the source files stay where they are.`,
      "Remove work",
    );
    if (yes) await act(() => libraryApi.libraryRemoveWork(work.id));
  }

  function saveBudget() {
    const text = budget().trim();
    const megabytes = text ? Number(text) : null;
    if (megabytes !== null && (!Number.isFinite(megabytes) || megabytes < 0)) {
      setError("The disk budget is a number of megabytes, or empty for no limit.");
      return;
    }
    void act(() => libraryApi.librarySetDiskBudget(megabytes === null ? null : megabytes * 1024 * 1024));
  }

  function progressText(work: WorkInfo): string {
    const step = progress()[work.id];
    if (work.status !== "indexing" || !step) return STATUS_LABELS[work.status];
    const percent = step.total ? Math.floor((step.done / step.total) * 100) : 0;
    return `${STATUS_LABELS.indexing}: ${PASS_LABELS[step.pass] ?? `pass ${step.pass}`} ${percent}%`;
  }

  return (
    <section class="library-manager" aria-label="Library">
      <div class="library-toolbar">
        <button type="button" onClick={() => void pick("folder")}>Add folder…</button>
        <button type="button" onClick={() => void pick("epub")}>Add EPUB…</button>
        <button type="button" onClick={() => void pick("zim")}>Add ZIM…</button>
        <button type="button" disabled={converting()} onClick={() => void convert()}>Convert PDF…</button>
      </div>
      <Show when={converting()}><p role="status">Converting the PDF…</p></Show>
      <Show when={converted()}>{(path) => <p role="status">Saved as {path()}</p>}</Show>
      <Show when={error()}>{(message) => <p class="library-error" role="alert">{message()}</p>}</Show>
      <Show when={estimate()}>
        {(found) => (
          <div class="library-estimate" role="group" aria-label="Before adding">
            <div class="library-group-title">{found().name}</div>
            <Show
              when={!found().already_added}
              fallback={<p>This source is already in the library.</p>}
            >
              <p>
                {found().entries.toLocaleString()} entries, {formatBytes(found().source_bytes)}. The index will take about{" "}
                {formatBytes(found().estimated_index_bytes)}, or {formatBytes(found().estimated_light_bytes)} without body text.
              </p>
              <Show when={found().over_budget}>
                <p class="library-note">That is more than the disk budget. Light indexing keeps titles, aliases and leads only.</p>
              </Show>
              <p>License: {found().license ?? "not declared by the work"}.</p>
            </Show>
            <div class="library-actions">
              <Show when={!found().already_added}>
                <button type="button" onClick={() => void add(false)}>Add and index</button>
                <button type="button" onClick={() => void add(true)}>Add light</button>
              </Show>
              <button type="button" onClick={() => setEstimate(null)}>Cancel</button>
            </div>
          </div>
        )}
      </Show>
      <Show when={works().length > 0} fallback={<p class="library-empty">No works yet. Add a folder of Markdown or HTML articles, or an EPUB file.</p>}>
        <ul class="library-works">
          <For each={works()}>
            {(work) => (
              <li class="library-work-row" data-status={work.status}>
                <div class="library-group-title">{work.name}</div>
                <div class="library-work-meta">
                  <span>{progressText(work)}</span>
                  <span>{work.article_count.toLocaleString()} articles</span>
                  <span>{formatBytes(work.index_bytes)} index</span>
                  <Show when={work.light}><span>Light</span></Show>
                  <Show when={work.skipped_entries > 0}><span>{work.skipped_entries} skipped</span></Show>
                </div>
                <Show when={work.error}>{(message) => <p class="library-error">{message()}</p>}</Show>
                <p class="library-license">License: {work.license ?? "not declared by the work"}</p>
                <div class="library-actions">
                  <label title={state.vaultKey ? undefined : "Open a vault to choose its works"}>
                    <input
                      type="checkbox"
                      checked={work.enabled}
                      disabled={!state.vaultKey}
                      onChange={(event) => void act(() => libraryApi.librarySetEnabled(work.id, event.currentTarget.checked))}
                    />{" "}
                    Use in this vault
                  </label>
                  <label>
                    Priority{" "}
                    <input
                      type="number"
                      class="library-priority"
                      min={-10}
                      max={10}
                      value={work.priority}
                      onChange={(event) => void act(() => libraryApi.librarySetPriority(work.id, Number(event.currentTarget.value) || 0))}
                    />
                  </label>
                  <label>
                    <input
                      type="checkbox"
                      checked={work.light}
                      onChange={(event) => void act(() => libraryApi.librarySetLight(work.id, event.currentTarget.checked))}
                    />{" "}
                    Light
                  </label>
                  <Show
                    when={work.status === "indexing" || work.status === "queued"}
                    fallback={<button type="button" onClick={() => void act(() => libraryApi.libraryResume(work.id))}>{work.status === "paused" ? "Resume" : "Check for changes"}</button>}
                  >
                    <button type="button" onClick={() => void act(() => libraryApi.libraryPause(work.id))}>Pause</button>
                  </Show>
                  <button type="button" onClick={() => void remove(work)}>Remove</button>
                </div>
              </li>
            )}
          </For>
        </ul>
      </Show>
      <div class="library-toolbar">
        <label>
          <span class="library-label">Disk budget (MB)</span>
          <input type="text" inputMode="numeric" placeholder="No limit" value={budget()} onInput={(event) => setBudget(event.currentTarget.value)} />
        </label>
        <button type="button" onClick={saveBudget}>Save</button>
      </div>
    </section>
  );
}
