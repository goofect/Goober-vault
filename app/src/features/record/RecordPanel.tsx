import { Text } from "@codemirror/state";
import { createEffect, createMemo, createSignal, For, on, onCleanup, onMount, Show } from "solid-js";
import { host, type PropertyInspector as PropertyInspectorData, type PropertyPatch, type PropertyTarget } from "../../host";
import { cursorPosition } from "../editor/cursor";
import { readFrontMatter } from "../editor/properties";
import { followedNote } from "../editor/followed";
import { editorSessionFor, focusEditorForNote, holdEditorSession } from "../editor/registry";
import { viewAt } from "../editor/viewAt";
import { showPropertiesOf, type ShownPlace } from "../editor/shownProperties";
import type { Props as InspectorProps } from "../editor/inspector/types";
import { PropertyInspector } from "../editor/PropertyInspector";
import { OverlaySections } from "./OverlaySections";
import { paneDiagnosticCounts, type PaneDiagnostic } from "../editor/paneDiagnostics";
import { composing } from "../../ime";
import { openNote, state } from "../../state/vault";
import { openDefineRelation } from "../definitions/dialogState";
import { CloseIcon, CodeIcon, PlusIcon } from "../icons";
import "./record.css";

function unavailableForEdit(kind: string | undefined): boolean {
  return kind === undefined || kind === "loading" || kind === "read_only"
    || kind === "conflict" || kind === "error";
}

/** The properties of a note. As a panel they follow the last focused editor's
 *  note. With a `place` they are part of a note, always that note's own: the card that a button
 *  opens, boxes above or below its text, or a strip along its bottom. */
export function RecordPanel(props: { path?: string; target?: PropertyTarget; place?: ShownPlace; onClose?: () => void;
  /** One property and nothing else, as a piece of the layout. */
  only?: InspectorProps["only"] } = {}) {
  const inNote = () => props.place !== undefined;
  const [diagnostics, setDiagnostics] = createSignal<PaneDiagnostic[]>([]);
  const path = () => props.path ?? followedNote();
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
    if (inNote() || props.only || typeof IntersectionObserver !== "function") return;
    const observer = new IntersectionObserver((entries) => setSeen(entries.at(-1)!.isIntersecting));
    observer.observe(panel);
    onCleanup(() => observer.disconnect());
  });
  showPropertiesOf(() => (seen() ? path() ?? undefined : undefined));

  const written = createMemo(() => {
    const active = session();
    active?.status(); // The text is not a signal; its state changes with it.
    const text = active?.text;
    return text ? readFrontMatter(Text.of(text.split("\n")))?.properties ?? [] : [];
  });
  const keyOrder = () => written().map((property) => property.key);

  /** The form for a new property is the inspector's; in a note its button is one of the tools. */
  const [adding, setAdding] = createSignal(false);
  const addForm = () => panel.querySelector<HTMLDetailsElement>(".property-inspector-new");
  onMount(() => {
    if (inNote()) panel.addEventListener("toggle", () => setAdding(addForm()?.open ?? false), true);
  });
  createEffect(on(path, () => setAdding(false), { defer: true }));
  function toggleAdding() {
    const form = addForm();
    if (form) form.open = !form.open;
  }

  /** Puts the cursor in the YAML at the top of the note, which opens it as text. */
  function editYaml() {
    const vault = vaultKey();
    const note = path();
    if (!vault || !note) return;
    focusEditorForNote(vault, note);
    const view = viewAt(document.activeElement);
    const first = view && readFrontMatter(view.state.doc)?.properties[0];
    if (first) view.dispatch({ selection: { anchor: first.from }, scrollIntoView: true });
  }

  return (
    <section
      ref={panel}
      class={props.only ? "record-field" : inNote() ? "note-properties" : "record-panel"}
      data-place={props.place}
      aria-label={props.only?.key ?? "Properties"}
      data-form={props.only?.form}
      data-note-path={path() ?? undefined}
      onKeyDown={(event) => {
        if (props.place !== "card" || event.key !== "Escape" || event.defaultPrevented || composing(event)) return;
        event.preventDefault();
        props.onClose?.();
      }}
    >
      <Show when={inNote()}>
        <div class="note-properties-tools">
          <button type="button" aria-label="Add a property" title="Add a property" aria-expanded={adding()} onClick={toggleAdding}><PlusIcon aria-hidden="true" /></button>
          <Show when={keyOrder().length > 0}>
            <button type="button" aria-label="Edit YAML" title="Edit the properties as text" onClick={editYaml}><CodeIcon aria-hidden="true" /></button>
          </Show>
          <Show when={props.place === "card"}>
            <button type="button" aria-label="Close properties" title="Close" onClick={() => props.onClose?.()}><CloseIcon aria-hidden="true" /></button>
          </Show>
        </div>
      </Show>
      <Show when={!inNote() && !props.only}>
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
      </Show>
      <Show when={!props.only && path() === state.current && state.treeParents}>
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
      <Show when={path()} fallback={<p class="record-panel-empty">{props.only ? "No note open." : "Open a note to see its properties."}</p>}>
        {(notePath) => (
          <PropertyInspector
                path={notePath()}
                only={props.only}
                line={props.only || inNote() ? null : cursorLine()}
                compact={inNote()}
                scrolls={props.place === "strip"}
                target={props.target}
                indexVersion={state.indexVersion}
                onDefineRelation={props.only || state.readOnly ? undefined : openDefineRelation}
                onDiagnostics={setDiagnostics}
                keyOrder={keyOrder}
                onEditInSource={editYaml}
                disabled={() => {
                  const active = session();
                  return state.readOnly || !active || unavailableForEdit(active.status().kind);
                }}
                saving={() => session()?.status().kind === "saving"}
                behind={(shown) => {
                  const active = session();
                  active?.status(); // The revision is not a signal; the state changes with it.
                  return !!active?.baseRevision && active.baseRevision.hash !== shown.hash;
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
                  // A box saves as it is left, and clicking another note is one way to leave it.
                  // The edit still belongs to this note, so its session is kept until it is in.
                  const release = holdEditorSession(vault, note);
                  try {
                    const edits = await host.propertyPatchPreview(note, base, source, target, key, patch);
                    if (
                      edits === null
                      || state.readOnly
                      || state.vaultKey !== vault
                      || editorSessionFor(vault, note) !== active
                    ) return false;
                    return active.applySessionEditsIfCurrent(edits, "inspector", source, generation);
                  } finally {
                    release();
                  }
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
      <Show when={!props.only && path()}>{(notePath) => <OverlaySections path={notePath()} scrolls={props.place === "strip"} />}</Show>
    </section>
  );
}
