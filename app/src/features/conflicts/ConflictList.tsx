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
export function ConflictList() {
  const [conflicts, setConflicts] = createSignal<WorkspaceConflict[]>([]);
  /** The vault whose first reply, good or not, has arrived. */
  const [answered, setAnswered] = createSignal<string | null>(null);
  // Only the first read is announced: a later one keeps what is on screen.
  const loading = () => Boolean(state.vaultKey) && answered() !== state.vaultKey;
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
      setAnswered(null);
      setError(null);
      return;
    }
    void host.workspaceConflicts().then((next) => {
      if (request !== requestSequence || state.vaultKey !== vaultKey) return;
      setConflicts(next);
      setError(null);
      setAnswered(vaultKey);
    }).catch((cause: unknown) => {
      if (request !== requestSequence || state.vaultKey !== vaultKey) return;
      setError(errorText(cause));
      setAnswered(vaultKey);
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
    <section class="problems-panel-section" aria-label="Conflicts">
      <h3>Conflicts</h3>
      <span aria-live="polite">{conflicts().length + editors().length} unresolved</span>
      <button type="button" onClick={() => {
        setMessage(null);
        const vaultKey = state.vaultKey;
        if (!vaultKey) return;
        void host.workspaceConflicts().then((next) => {
          setConflicts(next);
          setError(null);
        }).catch((cause: unknown) => setError(errorText(cause)));
      }}>Refresh conflicts</button>
      <Show when={!loading() && error()}>{(text) => <p role="alert">Could not load conflicts: {text()}</p>}</Show>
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
          <h4>Open editor conflicts</h4>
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
