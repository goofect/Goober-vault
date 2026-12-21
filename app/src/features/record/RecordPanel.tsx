import { createEffect, createSignal, For, on, Show } from "solid-js";
import { host, type PropertyInspector as PropertyInspectorData, type PropertyPatch, type PropertyTarget } from "../../host";
import { cursorPosition } from "../editor/cursor";
import { editorSessionFor, focusEditorForNote } from "../editor/registry";
import { PropertyInspector } from "../editor/PropertyInspector";
import { OverlaySections } from "./OverlaySections";
import { paneDiagnosticCounts, type PaneDiagnostic } from "../editor/paneDiagnostics";
import { openNote, state } from "../../state/vault";
import { openDefineRelation } from "../definitions/dialogState";
import "./record.css";

function unavailableForEdit(kind: string | undefined): boolean {
  return kind === undefined || kind === "loading" || kind === "saving" || kind === "read_only"
    || kind === "conflict" || kind === "error";
}

/** The record panel follows the note and editor session that currently have focus. */
export function RecordPanel(props: { path?: string; target?: PropertyTarget } = {}) {
  const [diagnostics, setDiagnostics] = createSignal<PaneDiagnostic[]>([]);
  const path = () => props.path ?? state.current;
  const vaultKey = () => state.vaultKey;
  // The last published cursor can belong to another (pinned) editor's note.
  const cursorLine = () => {
    const cursor = cursorPosition();
    return !props.path && cursor?.path === path() ? cursor?.line ?? null : null;
  };
  const session = () => {
    const vault = vaultKey();
    const notePath = path();
    return vault && notePath ? editorSessionFor(vault, notePath) : undefined;
  };

  createEffect(on(() => [vaultKey(), path()] as const, () => setDiagnostics([]), { defer: true }));

  return (
    <section class="record-panel" aria-label="Record panel" data-note-path={path() ?? undefined}>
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
      <Show when={state.treeParents}>
        {(treeParents) => (
          <section class="record-tree-parents" aria-label={`Other parents of ${treeParents().note}`}>
            <h3>Other parents of {treeParents().note}</h3>
            <ul>
              <For each={treeParents().parents}>{(parent) => (
                <li>
                  <button type="button" title={parent} onClick={() => void openNote(parent)}>{parent}</button>
                </li>
              )}</For>
            </ul>
          </section>
        )}
      </Show>
      <Show when={path()} fallback={<p class="record-panel-empty">Open a note to inspect its properties.</p>}>
        {(notePath) => (
          <PropertyInspector
                path={notePath()}
                line={cursorLine()}
                target={props.target}
                indexVersion={state.indexVersion}
                onDefineRelation={state.readOnly ? undefined : openDefineRelation}
                onDiagnostics={setDiagnostics}
                onEditInSource={() => {
                  const vault = vaultKey();
                  if (vault) focusEditorForNote(vault, notePath());
                }}
                disabled={() => {
                  const active = session();
                  return state.readOnly || !active || unavailableForEdit(active.status().kind);
                }}
                applyMarkdownPatch={async (
                  target: PropertyTarget,
                  key: string,
                  patch: PropertyPatch,
                  expectedRevision: PropertyInspectorData["revision"],
                ) => {
                  const vault = vaultKey();
                  const note = notePath();
                  const active = session();
                  const base = active?.baseRevision;
                  if (!vault || state.readOnly || !active || !base || base.hash !== expectedRevision.hash) return false;
                  const source = active.text;
                  const generation = active.generation;
                  const edits = await host.propertyPatchPreview(note, base, source, target, key, patch);
                  if (
                    edits === null
                    || state.readOnly
                    || state.vaultKey !== vault
                    || (!props.path && state.current !== note)
                    || editorSessionFor(vault, note) !== active
                  ) return false;
                  return active.applySessionEditsIfCurrent(edits, "inspector", source, generation);
                }}
                recordAppStep={(part) => {
                  const vault = vaultKey();
                  const active = session();
                  if (active && vault && editorSessionFor(vault, notePath()) === active) active.recordAppStep(part);
                }}
                moveProperty={session() ? (request) => session()!.moveProperty(request) : undefined}
              />
        )}
      </Show>
      <Show when={path()}>{(notePath) => <OverlaySections path={notePath()} />}</Show>
    </section>
  );
}
