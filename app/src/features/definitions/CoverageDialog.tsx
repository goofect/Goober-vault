import { For, onMount, Show } from "solid-js";
import type { CoverageGroup } from "../../host/types";
import { coverageRequest, setCoverageRequest } from "./dialogState";
import "./definitions.css";

/** What RDF export has no term for, and what it leaves out. Reads only. */
export function CoverageDialog() {
  let dialog!: HTMLDialogElement;
  const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  onMount(() => {
    dialog.showModal();
    // showModal focuses Close, the only button, which scrolls a long report to its end.
    dialog.querySelector("h2")?.focus();
  });

  const Group = (props: { title: string; unit: string; group: CoverageGroup }) => (
    <>
      <h3>{`${props.title} ${props.group.missing.length} of ${props.group.total}`}</h3>
      <ul class="definition-list">
        <For each={props.group.missing}>
          {(item) => (
            <li>
              {`${item.name} (${item.count} ${props.unit}${item.count === 1 ? "" : "s"})`}
              <Show when={item.problem}>
                <div class="definition-help">{item.problem}</div>
              </Show>
            </li>
          )}
        </For>
      </ul>
    </>
  );

  return (
    <dialog
      data-layer="overlay"
      data-dialog="definition"
      aria-labelledby="coverage-title"
      onClose={() => {
        setCoverageRequest(null);
        if (opener?.isConnected) opener.focus();
      }}
      ref={dialog}
    >
      <Show when={coverageRequest()} keyed>
        {(coverage) => (
          <>
            <h2 id="coverage-title" tabindex="-1">RDF coverage</h2>
            <Group title="Types without a class" unit="note" group={coverage.types} />
            <Group title="Properties without a term" unit="note" group={coverage.properties} />
            <Group title="Relations without a term" unit="statement" group={coverage.relations} />
            <h3>Left out of export</h3>
            <ul class="definition-list">
              <For each={coverage.left_out}>{(line) => <li>{line}</li>}</For>
            </ul>
            <div class="definition-actions">
              <button type="button" onClick={() => dialog.close()}>Close</button>
            </div>
          </>
        )}
      </Show>
    </dialog>
  );
}
