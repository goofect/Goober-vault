import { createEffect, createSignal, For, Show } from "solid-js";
import type { EditorSession, ConflictSnapshot } from "./session";
import { resolveMerge, threeWayMerge, type MergeChoice, type MergePlan } from "./threeWay";
import "./threeWay.css";

interface Props { session: EditorSession }

export function ThreeWayCompare(props: Props) {
  const [snapshot, setSnapshot] = createSignal<ConflictSnapshot | null>(null);
  const [plan, setPlan] = createSignal<MergePlan | null>(null);
  const [choices, setChoices] = createSignal<Readonly<Record<number, MergeChoice>>>({});
  const [busy, setBusy] = createSignal(false);
  const [message, setMessage] = createSignal("");
  let request = 0;

  async function refresh() {
    const current = ++request;
    setSnapshot(null);
    setPlan(null);
    setChoices({});
    setMessage("");
    try {
      const value = await props.session.conflictSnapshot();
      if (current !== request) return;
      setSnapshot(value);
      setPlan(threeWayMerge(value.base, value.draft, value.disk));
    } catch (error) {
      if (current === request) setMessage(error instanceof Error ? error.message : String(error));
    }
  }

  createEffect(() => {
    const status = props.session.status();
    if (status.kind === "conflict" && status.reason !== "removed") void refresh();
    else {
      request++;
      setSnapshot(null);
      setPlan(null);
    }
  });

  const merged = () => {
    const currentPlan = plan();
    return currentPlan ? resolveMerge(currentPlan, choices()) : null;
  };

  async function confirm() {
    const current = snapshot();
    const text = merged();
    if (!current || text === null || busy()) return;
    setBusy(true);
    setMessage("");
    try {
      const result = await props.session.applyConflictCompare(current, text);
      if (result === "stale_draft") {
        await refresh();
        setMessage("The draft changed while the comparison was open. Review the current versions and try again.");
      } else if (result === "stale_disk") {
        await refresh();
        setMessage("The file changed again. Review the latest versions before confirming.");
      } else if (result === "not_conflicted") {
        setMessage("This conflict has already been resolved.");
      } else if (result === "save_failed") {
        setMessage("The confirmed merge could not be saved. Your text is still available.");
      }
    } catch (error) {
      setMessage(error instanceof Error ? error.message : String(error));
    } finally {
      setBusy(false);
    }
  }

  return (
    <section class="editor-three-way" aria-label="Three-way conflict comparison">
      <header class="editor-three-way-head">
        <h3>Compare base, draft, and disk</h3>
        <button type="button" class="editor-action" onClick={() => void refresh()} disabled={busy()}>Refresh comparison</button>
      </header>
      <Show when={snapshot()} fallback={<p class="editor-three-way-message" role="status">{message() || "Reading the three versions…"}</p>}>
        {(current) => (
          <>
            <Show when={plan()?.conflicts.length}>
              <ol class="editor-three-way-hunks" aria-label="Conflicting changes">
                <For each={plan()!.conflicts}>{(hunk) => (
                  <li>
                    <fieldset>
                      <legend>Conflicting change {hunk.index + 1}</legend>
                      <div class="editor-three-way-hunk-versions">
                        <figure><figcaption>Base</figcaption><pre>{hunk.base || "(empty)"}</pre></figure>
                        <figure><figcaption>Draft</figcaption><pre>{hunk.draft || "(empty)"}</pre></figure>
                        <figure><figcaption>Disk</figcaption><pre>{hunk.disk || "(empty)"}</pre></figure>
                      </div>
                      <label>
                        <input type="radio" name={`conflict-${current().generation}-${hunk.index}`} checked={choices()[hunk.index] === "draft"} onChange={() => setChoices((old) => ({ ...old, [hunk.index]: "draft" }))} />
                        Use this draft change
                      </label>
                      <label>
                        <input type="radio" name={`conflict-${current().generation}-${hunk.index}`} checked={choices()[hunk.index] === "disk"} onChange={() => setChoices((old) => ({ ...old, [hunk.index]: "disk" }))} />
                        Use this disk change
                      </label>
                    </fieldset>
                  </li>
                )}</For>
              </ol>
            </Show>
            {/* Folded away when there are changes to choose between: those come first. */}
            <details open={!plan()?.conflicts.length}>
              <summary>Whole versions</summary>
              <div class="editor-three-way-versions" aria-label="Compared versions">
                <figure><figcaption>Base revision</figcaption><pre>{current().base}</pre></figure>
                <figure><figcaption>Your draft</figcaption><pre>{current().draft}</pre></figure>
                <figure><figcaption>On disk</figcaption><pre>{current().disk}</pre></figure>
              </div>
            </details>
            <div class="editor-three-way-footer">
              <Show when={message()}><p class="editor-three-way-message" role="status">{message()}</p></Show>
              <button type="button" class="editor-action" data-kind="danger" disabled={busy() || merged() === null} onClick={() => void confirm()}>
                {busy() ? "Applying confirmed changes…" : plan()?.conflicts.length ? "Confirm selected changes" : "Confirm combined changes"}
              </button>
            </div>
          </>
        )}
      </Show>
    </section>
  );
}
