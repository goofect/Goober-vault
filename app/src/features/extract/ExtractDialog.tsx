import { createEffect, createSignal, For, onCleanup, Show } from "solid-js";
import { errorText, host, type BlockExtractPlanSummary } from "../../host";
import { extractRequest, setExtractRequest } from "./extractState";
import "../constructors/constructors.css";

/** D80: confirm a title and a schema, review what the extraction will rewrite, then commit. */
export function ExtractDialog() {
  let dialog!: HTMLDialogElement;
  let opener: HTMLElement | null = null;
  let version = 0;
  const [title, setTitle] = createSignal("");
  const [schemaId, setSchemaId] = createSignal("");
  const [schemaIds, setSchemaIds] = createSignal<string[]>([]);
  const [plan, setPlan] = createSignal<BlockExtractPlanSummary | null>(null);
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
  const edited = () => { setPlan(null); setError(null); };

  const review = async (event: SubmitEvent) => {
    event.preventDefault();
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
      );
      if (extractRequest() === current) setPlan(summary);
    } catch (cause) {
      if (extractRequest() === current) setError(`The extraction could not be planned: ${errorText(cause)}`);
    } finally {
      setBusy(false);
    }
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
