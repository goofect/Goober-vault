import { For, onMount, Show } from "solid-js";
import type { ConceptCard, ConceptMapping, ConceptTerm } from "../../host";
import { followLink } from "../../state/vault";
import { conceptCardRequest, setConceptCardRequest } from "./dialogState";
import "./definitions.css";

/** A concept a link names: its labels, what replaced it, and how it corresponds to terms
 *  elsewhere. Reads only. */
export function ConceptCardDialog() {
  let dialog!: HTMLDialogElement;
  const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  onMount(() => dialog.showModal());

  const Term = (props: { term: ConceptTerm }) => {
    const text = () => (props.term.label ? `${props.term.label} (${props.term.term})` : props.term.term);
    return (
      <Show when={props.term.opens} fallback={<span>{text()}</span>}>
        <button type="button" class="definition-term" onClick={() => void followLink(props.term.term)}>{text()}</button>
      </Show>
    );
  };

  const Row = (props: { card: ConceptCard; mapping: ConceptMapping }) => {
    const here = () => <span>{props.card.title}</span>;
    const there = () => <Term term={props.mapping.other} />;
    return (
      <li>
        {props.mapping.from_this ? here() : there()}
        <code> {props.mapping.negated ? "not " : ""}{props.mapping.predicate} </code>
        {props.mapping.from_this ? there() : here()}
        <div class="definition-help">
          {[props.mapping.justification, props.mapping.comment, props.mapping.path].filter(Boolean).join(" · ")}
        </div>
      </li>
    );
  };

  return (
    <dialog
      data-layer="overlay"
      data-dialog="definition"
      aria-labelledby="concept-card-title"
      onClose={() => {
        setConceptCardRequest(null);
        if (opener?.isConnected) opener.focus();
      }}
      ref={dialog}
    >
      <Show when={conceptCardRequest()} keyed>
        {(card) => (
          <>
            <h2 id="concept-card-title">{card.title}</h2>
            <p class="definition-subject">
              {card.link} · {card.scheme}
              {card.status === "active" ? "" : ` · ${card.status}`}
            </p>
            <Show when={card.redirects.length}>
              <p>See <For each={card.redirects}>{(term) => <Term term={term} />}</For></p>
            </Show>
            <ul class="definition-list">
              <For each={card.labels}>
                {(label) => (
                  <li>
                    {label.label}
                    <span class="definition-help"> {[label.kind, label.lang, label.scope_note].filter(Boolean).join(" · ")}</span>
                  </li>
                )}
              </For>
            </ul>
            <h3>Matches</h3>
            <Show when={card.mappings.length} fallback={<p class="definition-help">No mapping file in .notes-app/mappings names this concept.</p>}>
              <ul class="definition-list">
                <For each={card.mappings}>{(mapping) => <Row card={card} mapping={mapping} />}</For>
              </ul>
            </Show>
            <For each={card.problems}>{(problem) => <p class="definition-error">{problem}</p>}</For>
            <div class="definition-actions">
              <button type="button" onClick={() => dialog.close()}>Close</button>
            </div>
          </>
        )}
      </Show>
    </dialog>
  );
}
