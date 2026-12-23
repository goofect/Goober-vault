import { Text } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { createEffect, createSignal, For, on, onCleanup, onMount, Show } from "solid-js";
import { host, type PropertyInspector as PropertyInspectorData, type PropertyPatch, type PropertyTarget } from "../../host";
import { cursorPosition } from "../editor/cursor";
import { readFrontMatter } from "../editor/properties";
import { editorSessionFor, focusEditorForNote } from "../editor/registry";
import { showPropertiesOf } from "../editor/shownProperties";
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

  // The note leaves its own line of properties out while this panel shows them.
  const [seen, setSeen] = createSignal(false);
  let panel!: HTMLElement;
  onMount(() => {
    if (typeof IntersectionObserver !== "function") return;
    const observer = new IntersectionObserver((entries) => setSeen(entries.at(-1)!.isIntersecting));
    observer.observe(panel);
    onCleanup(() => observer.disconnect());
  });
  showPropertiesOf(() => (seen() ? path() ?? undefined : undefined));

  const keyOrder = () => {
    const active = session();
    active?.status(); // The text is not a signal; its state changes with it.
    const text = active?.text;
    return text ? readFrontMatter(Text.of(text.split("\n")))?.properties.map((property) => property.key) ?? [] : [];
  };

  /** Puts the cursor in the YAML at the top of the note, which opens it as text. */
  function editYaml() {
    const vault = vaultKey();
    const note = path();
    if (!vault || !note) return;
    focusEditorForNote(vault, note);
    const view = document.activeElement instanceof HTMLElement ? EditorView.findFromDOM(document.activeElement) : null;
    const first = view && readFrontMatter(view.state.doc)?.properties[0];
    if (first) view.dispatch({ selection: { anchor: first.from }, scrollIntoView: true });
  }

  return (
    <section ref={panel} class="record-panel" aria-label="Properties" data-note-path={path() ?? undefined}>
      <header class="record-panel-header">
        <h2>Properties</h2>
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
        <Show when={keyOrder().length > 0}>
          <button type="button" class="record-panel-yaml" title="Edit the properties as text in the note" onClick={editYaml}>Edit YAML</button>
        </Show>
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
      <Show when={path()} fallback={<p class="record-panel-empty">Open a note to see its properties.</p>}>
        {(notePath) => (
          <PropertyInspector
                path={notePath()}
                line={cursorLine()}
                target={props.target}
                indexVersion={state.indexVersion}
                onDefineRelation={state.readOnly ? undefined : openDefineRelation}
                onDiagnostics={setDiagnostics}
                keyOrder={keyOrder}
                onEditInSource={editYaml}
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
