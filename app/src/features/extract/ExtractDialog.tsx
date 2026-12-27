import { createEffect, createSignal, For, onCleanup, Show } from "solid-js";
import { errorText, host, type BlockExtractPlanSummary } from "../../host";
import { extractRequest, setExtractRequest } from "./extractState";
import "../constructors/constructors.css";

function valueText(value: unknown): string {
  return typeof value === "string" ? value : JSON.stringify(value);
}

/** D80: confirm a title and a schema, review what the extraction will rewrite, then commit. */
export function ExtractDialog() {
  let dialog!: HTMLDialogElement;
  let opener: HTMLElement | null = null;
  let version = 0;
  const [title, setTitle] = createSignal("");
  const [schemaId, setSchemaId] = createSignal("");
  const [schemaIds, setSchemaIds] = createSignal<string[]>([]);
  const [plan, setPlan] = createSignal<BlockExtractPlanSummary | null>(null);
  const [carry, setCarry] = createSignal<string[]>([]);
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal<string | null>(null);

  onCleanup(() => {
    version += 1;
    if (dialog.open) dialog.close();
    setExtractRequest(null);
  });

  createEffect(() => {
    const current = extractRequest();
    if (!current) return;
    const mine = ++version;
    setTitle(current.title);
    setSchemaId("");
    setSchemaIds([]);
    setPlan(null);
    setCarry([]);
    setError(null);
    if (!dialog.open) {
      opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
      dialog.showModal();
    }
    host.constructorSelection([]).then((selection) => {
      if (mine === version) setSchemaIds(selection.schema_ids);
    }).catch((cause: unknown) => {
      if (mine === version) setError(`Constructors could not be loaded: ${errorText(cause)}`);
    });
  });

  const close = () => {
    if (busy()) return;
    version += 1;
    if (dialog.open) dialog.close();
    else setExtractRequest(null);
  };

  /** Any change to the inputs drops the reviewed plan; a commit uses only a plan that matches them. */
  const edited = () => { setPlan(null); setCarry([]); setError(null); };

  /** Plans with the chosen carry-over keys; the new plan replaces the reviewed one. */
  const planWith = async (keys: string[]) => {
    const current = extractRequest();
    if (!current || !title().trim()) return;
    setBusy(true);
    setError(null);
    try {
      const summary = await host.blockExtractPlan(
        current.source,
        schemaId() || null,
        title().trim(),
        current.expectedSource,
        keys,
      );
      if (extractRequest() === current) {
        setCarry(summary.carry_over);
        setPlan(summary);
      }
    } catch (cause) {
      if (extractRequest() === current) {
        setPlan(null);
        setError(`The extraction could not be planned: ${errorText(cause)}`);
      }
    } finally {
      setBusy(false);
    }
  };

  const review = (event: SubmitEvent) => {
    event.preventDefault();
    void planWith(carry());
  };

  const toggleCarry = (key: string, checked: boolean) => {
    const next = checked ? [...carry(), key] : carry().filter((existing) => existing !== key);
    void planWith(next);
  };

  const commit = async () => {
    const current = extractRequest();
    const reviewed = plan();
    if (!current || !reviewed) return;
    setBusy(true);
    setError(null);
    try {
      await host.blockExtractCommit(reviewed.move_id);
      await current.onExtracted?.();
      if (extractRequest() === current) {
        version += 1;
        if (dialog.open) dialog.close();
        else setExtractRequest(null);
      }
    } catch (cause) {
      if (extractRequest() === current) {
        setPlan(null);
        setError(`The block could not be extracted: ${errorText(cause)}`);
      }
    } finally {
      setBusy(false);
    }
  };

  return (
    <dialog
      data-layer="overlay"
      class="command-palette constructor-picker"
      aria-labelledby="extract-dialog-title"
      onCancel={(event) => { if (busy()) event.preventDefault(); }}
      onClose={() => {
        const previous = opener;
        opener = null;
        version += 1;
        setExtractRequest(null);
        setPlan(null);
        if (previous?.isConnected) previous.focus();
      }}
      ref={dialog}
    >
      <h2 id="extract-dialog-title">Extract block to a new note</h2>
      <form onSubmit={review} aria-busy={busy()}>
        <label class="constructor-picker-label" for="extract-dialog-name">Title</label>
        <input
          id="extract-dialog-name"
          class="constructor-picker-title"
          value={title()}
          required
          disabled={busy()}
          autocomplete="off"
          onInput={(event) => { setTitle(event.currentTarget.value); edited(); }}
        />
        <label class="constructor-picker-label" for="extract-dialog-schema">Schema</label>
        <select
          id="extract-dialog-schema"
          class="constructor-picker-title"
          value={schemaId()}
          disabled={busy()}
          onChange={(event) => { setSchemaId(event.currentTarget.value); edited(); }}
        >
          <option value="">None (plain note)</option>
          <For each={schemaIds()}>{(id) => <option value={id}>{id}</option>}</For>
        </select>
        <Show when={busy()}><p role="status">Working…</p></Show>
        <Show when={error()}>{(message) => <p class="constructor-picker-error" role="alert">{message()}</p>}</Show>
        <Show when={plan()}>
          {(summary) => (
            <div role="status">
              <p>
                The block moves to <strong>{summary().destination}</strong>, and an embed stays in this note.
              </p>
              <Show when={summary().referrers.filter((referrer) => referrer.note !== summary().source.note).length > 0}>
                <p>Links in these notes will be rewritten:</p>
                <ul>
                  <For each={summary().referrers.filter((referrer) => referrer.note !== summary().source.note)}>
                    {(referrer) => <li>{referrer.note}</li>}
                  </For>
                </ul>
              </Show>
              <Show when={summary().embed_name !== summary().title}>
                <p>The embed will be <code>![[{summary().embed_name}]]</code>, the new file's name.</p>
              </Show>
              <Show when={summary().inherited.length > 0}>
                <fieldset disabled={busy()} data-extract-inherited>
                  <legend>The new note no longer inherits these values. Carry over to keep them as properties:</legend>
                  <ul>
                    <For each={summary().inherited}>
                      {(value) => (
                        <li>
                          <label>
                            <input
                              type="checkbox"
                              checked={summary().carry_over.includes(value.key)}
                              disabled={!value.carriable}
                              onChange={(event) => toggleCarry(value.key, event.currentTarget.checked)}
                            />
                            {" "}
                            <strong>{value.key}</strong>: {valueText(value.value)}
                            {value.carriable ? "" : " (stored in the app; cannot be carried over)"}
                          </label>
                        </li>
                      )}
                    </For>
                  </ul>
                </fieldset>
              </Show>
              <Show when={summary().lost_promoted_edges.length > 0}>
                <p>These links stop being promoted edges in the new note (embeds are not promoted):</p>
                <ul data-extract-promoted>
                  <For each={summary().lost_promoted_edges}>
                    {(edge) => <li>{edge.predicate}: [[{edge.target_text}]]</li>}
                  </For>
                </ul>
              </Show>
            </div>
          )}
        </Show>
        <div class="constructor-picker-actions">
          <button type="button" onClick={close} disabled={busy()}>Cancel</button>
          <Show
            when={plan()}
            fallback={<button type="submit" disabled={busy() || !title().trim()}>Review</button>}
          >
            <button type="button" data-extract-commit disabled={busy()} onClick={() => void commit()}>
              Extract block
            </button>
          </Show>
        </div>
      </form>
    </dialog>
  );
}
