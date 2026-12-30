import { createEffect, createSignal, For, on, Show } from "solid-js";
import { host, type NoteOverlay, type OverlayEntityRef, type OverlayInferredEdge, type OverlayRedirect } from "../../host";
import { openNote, state } from "../../state/vault";

/** Rows a note's overlay can add to the record panel. Empty for a vault that declares
 *  nothing, so the panel then looks exactly like a plain notes panel. */
export function overlayHasContent(overlay: NoteOverlay | null): overlay is NoteOverlay {
  return !!overlay && (
    overlay.status !== "active"
    || overlay.labels.some((label) => label.origin !== "frontmatter")
    || overlay.redirects_out.length > 0
    || overlay.redirects_in.length > 0
    || overlay.inferred.length > 0
    || overlay.assertions.length > 0
  );
}

function EntityLink(props: { entity: OverlayEntityRef }) {
  return (
    <Show when={props.entity.path} fallback={<span title={props.entity.entity_id}>{props.entity.title}</span>}>
      {(path) => <button type="button" class="overlay-link" title={path()} onClick={() => void openNote(path())}>{props.entity.title}</button>}
    </Show>
  );
}

function redirectText(kind: string, outgoing: boolean): string {
  const words = kind.replaceAll("_", " ");
  return outgoing ? words : `${words} (from)`;
}

function Redirects(props: { rows: OverlayRedirect[]; outgoing: boolean }) {
  return (
    <For each={props.rows}>{(row) => (
      <li data-kind={row.kind}>
        <span class="overlay-kind">{redirectText(row.kind, props.outgoing)}</span>
        <EntityLink entity={row.other} />
        <Show when={row.effective_year !== null}><span class="overlay-muted"> {String(row.effective_year)}</span></Show>
      </li>
    )}</For>
  );
}

function InferredRow(props: { edge: OverlayInferredEdge }) {
  return (
    <li data-rule={props.edge.rule_kind} data-direction={props.edge.direction}>
      {/* Always reads source, then target, so the heading's word applies left to right. */}
      <Show when={props.edge.direction === "out"} fallback={
        <><EntityLink entity={props.edge.other} /><span class="overlay-arrow" aria-label="to">{"\u2192"}</span><span class="overlay-muted">this note</span></>
      }>
        <span class="overlay-muted">this note</span><span class="overlay-arrow" aria-label="to">{"\u2192"}</span><EntityLink entity={props.edge.other} />
      </Show>
      <span class="overlay-badge">{props.edge.rule_kind}{props.edge.depth > 1 ? ` \u00b7 ${props.edge.depth} steps` : ""}</span>
      <Show when={props.edge.trace.length > 0}>
        <details class="overlay-trace">
          <summary>Why</summary>
          <ol>
            <For each={props.edge.trace}>{(step) => (
              <li>
                <EntityLink entity={step.source} /> <span class="overlay-muted">{step.predicate}</span> <EntityLink entity={step.target} />
              </li>
            )}</For>
          </ol>
        </details>
      </Show>
    </li>
  );
}

function groupByPredicate(edges: OverlayInferredEdge[]): [string, OverlayInferredEdge[]][] {
  const groups = new Map<string, OverlayInferredEdge[]>();
  for (const edge of edges) groups.set(edge.predicate, [...(groups.get(edge.predicate) ?? []), edge]);
  return [...groups];
}

/** Labels, redirects, inferred relations and qualifiers of one note, inside the record
 *  panel. Read-only: every declaration is edited in its own file. With `scrolls` it is a box
 *  that scrolls by itself, so the keyboard can stop on it even where it holds only words. */
export function OverlaySections(props: { path: string; scrolls?: boolean }) {
  const [overlay, setOverlay] = createSignal<NoteOverlay | null>(null);
  let request = 0;

  createEffect(on(() => [props.path, state.vaultKey, state.indexVersion] as const, ([path]) => {
    const mine = ++request;
    void (async () => {
      try {
        const answer = await host.noteOverlay(path);
        if (mine === request) setOverlay(answer);
      } catch {
        // The overlay is an enrichment; a failed read leaves the plain panel.
        if (mine === request) setOverlay(null);
      }
    })();
  }));

  return (
    <Show when={overlayHasContent(overlay())}>
      <section class="overlay-sections" aria-label="Note enrichment" data-status={overlay()!.status} tabIndex={props.scrolls ? 0 : undefined}>
        <Show when={overlay()!.status !== "active" || overlay()!.redirects_out.length > 0 || overlay()!.redirects_in.length > 0}>
          <section aria-label="Status and redirects">
            <h3>Status <span class="overlay-badge" data-status={overlay()!.status}>{overlay()!.status}</span></h3>
            <ul>
              <Redirects rows={overlay()!.redirects_out} outgoing />
              <Redirects rows={overlay()!.redirects_in} outgoing={false} />
            </ul>
          </section>
        </Show>
        <Show when={overlay()!.labels.some((label) => label.origin !== "frontmatter")}>
          <section aria-label="Labels">
            <h3>Labels</h3>
            <ul>
              <For each={overlay()!.labels}>{(label) => (
                <li data-origin={label.origin}>
                  <span>{label.label}</span>
                  <span class="overlay-badge">{label.kind}{label.lang ? ` \u00b7 ${label.lang}` : ""}</span>
                  <Show when={label.scope_note}><span class="overlay-muted"> {label.scope_note}</span></Show>
                </li>
              )}</For>
            </ul>
          </section>
        </Show>
        <Show when={overlay()!.inferred.length > 0}>
          <section aria-label="Inferred relations">
            <h3>Inferred relations</h3>
            <For each={groupByPredicate(overlay()!.inferred)}>{([predicate, edges]) => (
              <div class="overlay-group">
                <h4>{predicate}</h4>
                <ul><For each={edges}>{(edge) => <InferredRow edge={edge} />}</For></ul>
              </div>
            )}</For>
            <Show when={overlay()!.inferred_truncated}>
              <p class="overlay-muted">More inferred relations exist than are listed here.</p>
            </Show>
          </section>
        </Show>
        <Show when={overlay()!.assertions.length > 0}>
          <section aria-label="Relation qualifiers">
            <h3>Qualifiers</h3>
            <For each={overlay()!.assertions}>{(assertion) => (
              <div class="overlay-group">
                <h4>{assertion.predicate} <span class="overlay-muted">{assertion.target}</span></h4>
                <ul>
                  <For each={assertion.qualifiers}>{(qualifier) => (
                    <li data-origin={qualifier.origin}>
                      <span class="overlay-kind">{qualifier.key}</span>
                      <span>{qualifier.value ?? "\u2014"}</span>
                      <Show when={qualifier.origin === "catalog" || qualifier.origin === "pack"}>
                        <span class="overlay-badge">{qualifier.origin}</span>
                      </Show>
                    </li>
                  )}</For>
                </ul>
              </div>
            )}</For>
          </section>
        </Show>
      </section>
    </Show>
  );
}
