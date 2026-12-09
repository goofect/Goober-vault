import { createEffect, createSignal, For, on, Show } from "solid-js";
import { host, type PropertyInspector as PropertyInspectorData, type PropertyPatch, type PropertyTarget } from "../../host";
import { cursorPosition } from "../editor/cursor";
import { editorSessionFor, focusEditorForNote } from "../editor/registry";
import { PropertyInspector } from "../editor/PropertyInspector";
import { paneDiagnosticCounts, type PaneDiagnostic } from "../editor/paneDiagnostics";
import { state } from "../../state/vault";

function unavailableForEdit(kind: string | undefined): boolean {
  return kind === undefined || kind === "loading" || kind === "saving" || kind === "read_only"
    || kind === "conflict" || kind === "error";
}

/** The record panel follows the note and editor session that currently have focus. */
export function RecordPanel() {
  const [diagnostics, setDiagnostics] = createSignal<PaneDiagnostic[]>([]);
  const path = () => state.current;
  const vaultKey = () => state.vaultKey;
  const session = () => {
    const vault = vaultKey();
    const notePath = path();
    return vault && notePath ? editorSessionFor(vault, notePath) : undefined;
  };

  createEffect(on(() => [vaultKey(), path()] as const, () => setDiagnostics([]), { defer: true }));

  return (
    <section class="record-panel" aria-label="Record panel">
      <header class="record-panel-header">
        <h2>Record</h2>
        <For each={paneDiagnosticCounts(diagnostics())}>{(issue) => (
          <span
            class="editor-diagnostic"
            data-severity={issue.severity}
            role="status"
            aria-label={`${issue.label} diagnostics: ${issue.count}, current scope`}
          >
            {issue.label} {issue.count}
          </span>
        )}</For>
      </header>
      <Show when={path()} fallback={<p class="record-panel-empty">Open a note to inspect its properties.</p>}>
        {(notePath) => (
          <Show when={session()} fallback={<p class="record-panel-empty" role="status">Waiting for the editor session.</p>}>
            {(current) => (
              <PropertyInspector
                path={notePath()}
                line={cursorPosition()?.line ?? null}
                indexVersion={state.indexVersion}
                onDiagnostics={setDiagnostics}
                onEditInSource={() => {
                  const vault = vaultKey();
                  if (vault) focusEditorForNote(vault, notePath());
                }}
                disabled={() => state.readOnly || unavailableForEdit(current().status().kind)}
                applyMarkdownPatch={async (
                  target: PropertyTarget,
                  key: string,
                  patch: PropertyPatch,
                  expectedRevision: PropertyInspectorData["revision"],
                ) => {
                  const vault = vaultKey();
                  const note = notePath();
                  const active = current();
                  const base = active.baseRevision;
                  if (!vault || state.readOnly || !base || base.hash !== expectedRevision.hash) return false;
                  const source = active.text;
                  const generation = active.generation;
                  const edits = await host.propertyPatchPreview(note, base, source, target, key, patch);
                  if (
                    edits === null
                    || state.readOnly
                    || state.vaultKey !== vault
                    || state.current !== note
                    || editorSessionFor(vault, note) !== active
                  ) return false;
                  return active.applySessionEditsIfCurrent(edits, "inspector", source, generation);
                }}
              />
            )}
          </Show>
        )}
      </Show>
    </section>
  );
}
