import { createEffect, createMemo, createSignal, For, Show } from "solid-js";
import { errorText, host, type WorkspaceConflict } from "../../host";
import { openNote, state } from "../../state/vault";
import { conflictedEditorSessions } from "../editor/registry";
import { ThreeWayCompare } from "../editor/ThreeWayCompare";

function conflictLabel(conflict: WorkspaceConflict): string {
  switch (conflict.kind) {
    case "app_property": return `App property · ${conflict.entity} · ${conflict.key}`;
    case "schema": return `Schema · ${conflict.schema_id}`;
    case "sync_copy": return `Sync copy · ${conflict.copy}`;
  }
}

/** Vault-wide conflict review for catalog heads, schema heads, sync copies, and open editors. */
export function ConflictsPanel() {
  const [conflicts, setConflicts] = createSignal<WorkspaceConflict[]>([]);
  const [loading, setLoading] = createSignal(false);
  const [error, setError] = createSignal<string | null>(null);
  const [message, setMessage] = createSignal<string | null>(null);
  const [selectedEditor, setSelectedEditor] = createSignal<string | null>(null);
  const editors = createMemo(() => conflictedEditorSessions(state.vaultKey ?? ""));
  let requestSequence = 0;

  createEffect(() => {
    const vaultKey = state.vaultKey;
    const problemsVersion = state.problemsVersion;
    void problemsVersion;
    const request = ++requestSequence;
    if (!vaultKey) {
      setConflicts([]);
      setLoading(false);
      setError(null);
      return;
    }
    setLoading(true);
    setError(null);
    void host.workspaceConflicts().then((next) => {
      if (request === requestSequence && state.vaultKey === vaultKey) setConflicts(next);
    }).catch((cause: unknown) => {
      if (request === requestSequence && state.vaultKey === vaultKey) setError(errorText(cause));
    }).finally(() => {
      if (request === requestSequence && state.vaultKey === vaultKey) setLoading(false);
    });
  });

  createEffect(() => {
    const active = editors();
    if (!active.some((session) => session.path() === selectedEditor())) {
      setSelectedEditor(active[0]?.path() ?? null);
    }
  });

  async function keepAppValue(conflict: Extract<WorkspaceConflict, { kind: "app_property" }>) {
    setMessage(null);
    try {
      await host.resolveAppProperty(conflict.entity, conflict.key, conflict.present, conflict.value, conflict.heads);
      setConflicts((items) => items.filter((item) => item !== conflict));
      setMessage(`Kept the current state for ${conflict.key}.`);
    } catch (cause) {
      setMessage(`Could not resolve the app property: ${errorText(cause)}`);
    }
  }

  async function keepSchema(conflict: Extract<WorkspaceConflict, { kind: "schema" }>) {
    if (!conflict.working_hash) return;
    setMessage(null);
    try {
      const result = await host.schemaKeepWorking(conflict.schema_id, conflict.working_hash, conflict.heads);
      if (result.outcome === "done") {
        setConflicts((items) => items.filter((item) => item !== conflict));
        setMessage(`Kept the working schema ${conflict.schema_id}.`);
      } else {
        setMessage(`The schema ${conflict.schema_id} changed. Refresh and review it again.`);
      }
    } catch (cause) {
      setMessage(`Could not resolve the schema: ${errorText(cause)}`);
    }
  }

  const selectedSession = () => editors().find((session) => session.path() === selectedEditor());

  return (
    <section class="conflicts-panel" aria-label="Conflicts">
      <header class="conflicts-panel-header">
        <h2>Conflicts</h2>
        <span aria-live="polite">{conflicts().length + editors().length} unresolved</span>
        <button type="button" onClick={() => {
          setMessage(null);
          const vaultKey = state.vaultKey;
          if (!vaultKey) return;
          void host.workspaceConflicts().then(setConflicts).catch((cause: unknown) => setError(errorText(cause)));
        }}>Refresh</button>
      </header>
      <Show when={error()}>{(text) => <p role="alert">Could not load conflicts: {text()}</p>}</Show>
      <Show when={message()}>{(text) => <p role="status">{text()}</p>}</Show>
      <Show when={loading()}><p role="status">Loading conflicts…</p></Show>
      <Show when={!loading() && conflicts().length === 0 && editors().length === 0 && !error()}>
        <p role="status">No unresolved conflicts.</p>
      </Show>
      <Show when={conflicts().length > 0}>
        <ul class="conflicts-panel-list" aria-label="Vault conflicts">
          <For each={conflicts()}>{(conflict) => {
            if (conflict.kind === "app_property") return (
              <li>
                <div>
                  <strong>{conflictLabel(conflict)}</strong>
                  <p>Competing catalog heads: {conflict.heads.join(", ")}</p>
                  <button type="button" onClick={() => void keepAppValue(conflict)}>Keep current value</button>
                </div>
              </li>
            );
            if (conflict.kind === "schema") return (
              <li>
                <div>
                  <strong>{conflictLabel(conflict)}</strong>
                  <p>{conflict.path} · competing heads: {conflict.heads.join(", ")}</p>
                  <button type="button" disabled={!conflict.working_hash} onClick={() => void keepSchema(conflict)}>
                    Keep working schema
                  </button>
                </div>
              </li>
            );
            return (
              <li>
                <div>
                  <strong>{conflictLabel(conflict)}</strong>
                  <p>Original: {conflict.original} · Provider: {conflict.provider}</p>
                  <button type="button" onClick={() => void openNote(conflict.copy)}>Open conflict copy</button>
                </div>
              </li>
            );
          }}</For>
        </ul>
      </Show>
      <Show when={editors().length > 0}>
        <section aria-label="Open editor conflicts">
          <h3>Open editor conflicts</h3>
          <label>
            Compare note
            <select value={selectedEditor() ?? ""} onChange={(event) => setSelectedEditor(event.currentTarget.value)}>
              <For each={editors()}>{(session) => <option value={session.path()}>{session.path()}</option>}</For>
            </select>
          </label>
          <Show when={selectedSession()}>{(session) => <ThreeWayCompare session={session()} />}</Show>
        </section>
      </Show>
    </section>
  );
}
