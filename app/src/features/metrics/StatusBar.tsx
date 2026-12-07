import { For, onCleanup, onMount, Show } from "solid-js";
import { cursorPosition, parkedPaths } from "../editor";
import { CatalogStatus } from "../catalog";
import { UndoIcon } from "../icons";
import { lastRename, undoRename } from "../file-tree/actions";
import { openUnsaved, refreshMetrics, state } from "../../state/vault";

const ms = (n: number) => `${n < 10 ? n.toFixed(1) : Math.round(n)} ms`;
const mb = (bytes: number) => `${(bytes / 1048576).toFixed(1)} MB`;

/** Notes on the index and cursor at the left; problems at the right. Experiment 2's
 *  numbers are in the index item's tooltip. */
function metricsText(notes: number, scanMs: number): string {
  const parts = [`${notes} notes`, `scan ${ms(scanMs)}`];
  if (state.metrics?.startup_ms != null) parts.push(`startup ${ms(state.metrics.startup_ms)}`);
  if (state.metrics) parts.push(`core ${mb(state.metrics.core_rss_bytes)}`);
  return parts.join(" · ");
}

export function StatusBar() {
  onMount(() => {
    void refreshMetrics();
    const t = setInterval(() => void refreshMetrics(), 5000);
    onCleanup(() => clearInterval(t));
  });

  return (
    <footer class="status-bar" aria-live="polite">
      <Show when={state.error}>{(e) => <span class="status-error">{e()}</span>}</Show>
      <Show when={!state.error && state.notice}>{(n) => <span>{n()}</span>}</Show>
      <Show when={lastRename()}>
        <button class="link-button" onClick={() => void undoRename()}>
          <UndoIcon aria-hidden="true" />
          Undo rename
        </button>
      </Show>
      <Show when={state.info && parkedPaths(state.info.root).length > 0}>
        <span class="status-unsaved">
          Not saved:
          <For each={parkedPaths(state.info!.root)}>
            {(path) => (
              <button class="link-button" onClick={() => openUnsaved(path)}>{path}</button>
            )}
          </For>
        </span>
      </Show>
      <CatalogStatus />
      <Show when={state.info}>
        {(i) => (
          <span title={metricsText(i().note_count, i().scan_ms)}>
            {state.opening ? "Indexing…" : "Index up to date"}
          </span>
        )}
      </Show>
      <Show when={state.current ? cursorPosition() : null}>
        {(c) => <span>Line {c().line}, column {c().column}</span>}
      </Show>
      <span class="status-spacer" />
      <Show when={state.diagnostics.length > 0}>
        <details class="status-diagnostics">
          <summary>
            {state.diagnostics.some((issue) => issue.kind === "downloading")
              ? `${state.diagnostics.filter((issue) => issue.kind === "downloading").length} downloading`
              : `${state.diagnostics.length} ${state.diagnostics.length === 1 ? "problem" : "problems"} in the vault`}
          </summary>
          <ul class="diagnostic-list">
            <For each={state.diagnostics}>
              {(issue) => (
                <li>
                  <strong>{issue.path || "Vault"}</strong>
                  <span>{issue.message}</span>
                </li>
              )}
            </For>
          </ul>
        </details>
      </Show>
    </footer>
  );
}
