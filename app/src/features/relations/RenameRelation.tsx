// Renaming a relation across the folder (REQ-ONT-42): a new name, a preview of every line and
// file that would change, and only then the write.

import { createSignal, For, Show } from "solid-js";
import { host, type RelationRename } from "../../host";
import { dialogError, errorCode } from "../definitions/dialogText";
import { BackIcon } from "../icons";
import { IconButton } from "../icons/IconButton";

/** Why a file is left as it is. */
const SKIPPED: Record<string, string> = {
  unsafe_patch: "it already uses both names in one place, or cannot be edited safely",
  mixed_line_endings: "its line endings are mixed",
  unpreservable_line_endings: "its line endings are mixed",
  dirty_open_note: "it has unsaved changes",
  external_lock: "another program has it locked",
  invalid_utf8: "it is not UTF-8 text",
  migration_dependency_not_applied: "a declaration it depends on cannot be changed",
};

const skipReason = (reason: string) => SKIPPED[reason] ?? reason;
const counted = (n: number, one: string) => `${n} ${one}${n === 1 ? "" : "s"}`;

export function RenameRelation(props: {
  from: string;
  /** The folder's generation when the relation was read. */
  generation: number;
  back: () => void;
  done: (to: string, message: string) => void;
}) {
  const [to, setTo] = createSignal("");
  const [preview, setPreview] = createSignal<RelationRename | null>(null);
  const [error, setError] = createSignal("");
  const [busy, setBusy] = createSignal(false);

  const notes = () => [...new Set(preview()!.lines.map((line) => line.path))];
  const declarations = () => preview()!.plan.files.map((file) => file.path).filter((path) => path.startsWith(".notes-app/"));
  const changes = () => preview()!.plan.files.length + preview()!.plan.catalog_changes.length;
  const summary = () => {
    const plan = preview()!;
    if (!changes()) return `Nothing that can be changed writes ${plan.from}.`;
    const files = plan.plan.files.length - declarations().length;
    return files
      ? `${counted(plan.lines.length + plan.more_lines, "line")} in ${counted(files, "note")} would change.`
      : "No note would change.";
  };

  async function run(action: () => Promise<void>) {
    if (busy()) return;
    setBusy(true);
    setError("");
    try {
      await action();
    } catch (cause) {
      setError(dialogError(cause));
    } finally {
      setBusy(false);
    }
  }

  const look = async () => {
    setPreview(null);
    const name = to().trim();
    const next = await host.relationRenamePlan(props.from, name, props.generation);
    // A name typed meanwhile has its own preview to ask for.
    if (name === to().trim()) setPreview(next);
  };

  const submit = (event: Event) => {
    event.preventDefault();
    if (to().trim()) void run(look);
  };

  const apply = () => void run(async () => {
    const reviewed = preview()!;
    try {
      const report = await host.relationRename(reviewed, props.generation);
      const left = report.skipped.length
        ? ` ${counted(report.skipped.length, "file")} could not be changed and still ${report.skipped.length === 1 ? "writes" : "write"} ${reviewed.from}.`
        : "";
      props.done(reviewed.to, `Renamed ${reviewed.from} to ${reviewed.to}.${left}`);
    } catch (cause) {
      if (errorCode(cause) !== "stale_plan") throw cause;
      await look();
      setError("Something changed since the preview. This is a new one.");
    }
  });

  return (
    <div class="relation-form" role="group" aria-label={`Rename ${props.from}`}>
      <header class="relation-head">
        <IconButton label={`Back to ${props.from}`} icon={BackIcon} press={props.back} />
        <h3>Rename {props.from}</h3>
      </header>
      <form class="relation-add" onSubmit={submit}>
        <label class="relation-field">
          <span>New name</span>
          <input
            autocomplete="off"
            ref={(el) => queueMicrotask(() => el.focus())}
            value={to()}
            onInput={(e) => { setTo(e.currentTarget.value); setPreview(null); setError(""); }}
          />
        </label>
        <div class="relation-actions"><button type="submit" disabled={busy() || !to().trim()}>Preview</button></div>
      </form>
      <Show when={error()}><p class="relation-error" role="alert">{error()}</p></Show>
      <div class="relation-scroll">
        <Show when={preview()}>
          {(plan) => (
            <section aria-label="Preview">
              <p class="relation-status" role="status">{summary()}</p>
              <Show when={declarations().length}>
                <p>Declarations that would change: {declarations().join(", ")}.</p>
              </Show>
              <Show when={plan().plan.catalog_changes.length}>
                <p>{counted(plan().plan.catalog_changes.length, "value")} kept outside notes would change too.</p>
              </Show>
              <Show when={plan().plan.skipped.length}>
                <p>Left as they are:</p>
                <ul class="relation-problems">
                  <For each={plan().plan.skipped}>{(skip) => <li>{skip.path}: {skipReason(skip.reason)}</li>}</For>
                </ul>
              </Show>
              <Show when={plan().by_hand.length}>
                <p class="relation-error">These files still name {plan().from}. Change them by hand: {plan().by_hand.join(", ")}.</p>
              </Show>
              <Show when={changes()}>
                <div class="relation-actions">
                  <button type="button" onClick={props.back}>Cancel</button>
                  <button type="button" disabled={busy()} onClick={apply}>Rename</button>
                </div>
              </Show>
              <For each={notes()}>{(path) => (
                <section class="relation-change" aria-label={path}>
                  <h4>{path}</h4>
                  <For each={plan().lines.filter((line) => line.path === path)}>{(line) => (
                    <div>
                      <span class="relation-meta">Line {line.line}</span>
                      <del>{line.before}</del>
                      <ins>{line.after}</ins>
                    </div>
                  )}</For>
                </section>
              )}</For>
              <Show when={plan().more_lines}>
                <p class="relation-meta">{counted(plan().more_lines, "more line")} not shown.</p>
              </Show>
            </section>
          )}
        </Show>
      </div>
    </div>
  );
}
