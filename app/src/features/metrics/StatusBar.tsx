import { For, onCleanup, onMount, Show } from "solid-js";
import { parkedPaths } from "../editor";
import { lastRename, undoRename } from "../file-tree/actions";
import { openUnsaved, refreshMetrics, state } from "../../state/vault";

const ms = (n: number) => `${n < 10 ? n.toFixed(1) : Math.round(n)} ms`;
const mb = (bytes: number) => `${(bytes / 1048576).toFixed(1)} MB`;

/** Experiment 2's numbers, always visible while the shell is an experiment. */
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
        <button class="link-button" onClick={() => void undoRename()}>Undo</button>
      </Show>
      <Show when={state.diagnostics.length > 0}>
        <details class="status-diagnostics">
          <summary>{state.diagnostics.length} {state.diagnostics.length === 1 ? "issue" : "issues"}</summary>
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
      <span class="status-spacer" />
      <Show when={state.info}>
        {(i) => (
          <span>
            {i().note_count} notes · scan {ms(i().scan_ms)}
          </span>
        )}
      </Show>
      <Show when={state.metrics?.startup_ms != null}>
        <span>startup {ms(state.metrics!.startup_ms!)}</span>
      </Show>
      <Show when={state.metrics}>{(m) => <span>core {mb(m().core_rss_bytes)}</span>}</Show>
    </footer>
  );
}
