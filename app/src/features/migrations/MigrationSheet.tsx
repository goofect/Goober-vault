// Runs a declared migration from the app (REQ-EXT-09). Every run starts with the dry-run plan:
// the files, the exact byte-span patches, the app-value changes, and what cannot be
// changed. Nothing is written until the person applies that plan, and the core refuses
// the plan if the vault changed since it was shown.

import { createEffect, createSignal, For, Show } from "solid-js";
import { errorText, type MigrationReport, type MigrationSummary } from "../../host";
import { migrationsApi as host } from "../../host/api/migrations";
import { setState } from "../../state/vault";
import { saveOpenNotes } from "../editor/registry";
import { migrationsOpen, setMigrationsOpen } from "./migrationsState";
import "./migrations.css";

type Step =
  | { kind: "list" }
  | { kind: "plan"; plan: MigrationReport }
  | { kind: "result"; result: MigrationReport };

const plural = (count: number, one: string, many = `${one}s`) => `${count} ${count === 1 ? one : many}`;

const isStale = (e: unknown) => (e as { code?: unknown } | null)?.code === "stale_plan";

export function MigrationSheet() {
  let dialog!: HTMLDialogElement;
  let opener: HTMLElement | null = null;
  let version = 0;
  const [migrations, setMigrations] = createSignal<MigrationSummary[] | null>(null);
  const [step, setStep] = createSignal<Step>({ kind: "list" });
  const [busy, setBusy] = createSignal<string | null>(null);
  const [error, setError] = createSignal<string | null>(null);

  createEffect(() => {
    if (!migrationsOpen()) return;
    if (!dialog.open) {
      opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
      dialog.showModal();
    }
    void loadList();
  });

  async function loadList() {
    const asked = ++version;
    setStep({ kind: "list" });
    setMigrations(null);
    setError(null);
    setBusy("Loading migrations…");
    try {
      const list = await host.migrationsList();
      if (asked !== version) return;
      setMigrations(list);
      queueMicrotask(() => dialog.querySelector<HTMLButtonElement>("[data-migration-id]:not(:disabled), button")?.focus());
    } catch (e) {
      if (asked === version) setError(`Migrations could not be listed: ${errorText(e)}`);
    } finally {
      if (asked === version) setBusy(null);
    }
  }

  async function plan(id: string, note: string | null = null) {
    const asked = ++version;
    setError(note);
    setBusy("Planning (nothing is written)…");
    try {
      await saveOpenNotes(); // the plan is made from what the person sees
      const report = await host.migrationPlan(id);
      if (asked !== version) return;
      setStep({ kind: "plan", plan: report });
      queueMicrotask(() => dialog.querySelector<HTMLElement>(".migration-plan")?.focus());
    } catch (e) {
      if (asked === version) setError(`The plan could not be made: ${errorText(e)}`);
    } finally {
      if (asked === version) setBusy(null);
    }
  }

  async function apply(reviewed: MigrationReport) {
    const asked = ++version;
    setError(null);
    setBusy("Applying…");
    try {
      await saveOpenNotes(); // a note changed since the plan makes it stale, never lost
      const result = await host.migrationApply(reviewed);
      if (asked !== version) return;
      setStep({ kind: "result", result });
      if (result.status === "partial") {
        setState("error", `Migration ${result.id} was only partly applied: ${plural(result.skipped.length, "file")} skipped.`);
      } else {
        setState({ error: null, notice: `Migration ${result.id} applied to ${plural(result.applied.length, "file")}.` });
      }
      queueMicrotask(() => dialog.querySelector<HTMLElement>(".migration-plan")?.focus());
    } catch (e) {
      if (asked !== version) return;
      if (isStale(e)) {
        setBusy(null);
        await plan(reviewed.id, "The vault changed after this plan was made. Here is the new plan; review it again.");
        return;
      }
      setError(`The migration could not be applied: ${errorText(e)}`);
    } finally {
      if (asked === version) setBusy(null);
    }
  }

  const close = () => {
    if (busy() === "Applying…") return;
    if (dialog.open) dialog.close();
    else setMigrationsOpen(false);
  };

  const planHasWork = (p: MigrationReport) =>
    p.status === "planned" && (p.files.length > 0 || p.catalog_changes.length > 0);

  return (
    <dialog
      data-layer="overlay"
      data-dialog="migration"
      aria-labelledby="migration-sheet-title"
      onCancel={(event) => { if (busy() === "Applying…") event.preventDefault(); }}
      onClose={() => {
        const previous = opener;
        const active = document.activeElement;
        opener = null;
        version += 1;
        setMigrationsOpen(false);
        setStep({ kind: "list" });
        setMigrations(null);
        setBusy(null);
        setError(null);
        if (previous?.isConnected && (active === dialog || dialog.contains(active))) previous.focus();
      }}
      ref={dialog}
    >
      <h2 id="migration-sheet-title">Run a migration</h2>
      <div aria-busy={!!busy()}>
        <Show when={busy()}>{(message) => <p role="status">{message()}</p>}</Show>
        <Show when={error()}>{(message) => <p class="migration-error" role="alert">{message()}</p>}</Show>

        <Show when={step().kind === "list" && migrations()}>
          {(list) => (
            <Show
              when={list().length > 0}
              fallback={<p role="status">No migrations are declared. Add one to .notes-app/migrations/.</p>}
            >
              <ul class="migration-list" aria-label="Declared migrations">
                <For each={list()}>
                  {(m) => (
                    <li>
                      <button
                        type="button"
                        data-migration-id={m.id}
                        disabled={!!busy() || !!m.problem}
                        aria-describedby={`migration-${m.id}-about`}
                        onClick={() => void plan(m.id)}
                      >
                        {m.id}
                      </button>
                      <span id={`migration-${m.id}-about`}>
                        {m.problem ? `Cannot run: ${m.problem}` : m.applied ? "Already applied." : m.description ?? ""}
                      </span>
                    </li>
                  )}
                </For>
              </ul>
            </Show>
          )}
        </Show>

        <Show when={(() => { const s = step(); return s.kind === "plan" ? s.plan : s.kind === "result" ? s.result : null; })()}>
          {(report) => {
            const isResult = () => step().kind === "result";
            return (
              <section class="migration-plan" tabIndex={-1} aria-label={isResult() ? "Migration result" : "Migration plan"}>
                <h3>{report().id}</h3>
                <Show when={report().description}>{(d) => <p>{d()}</p>}</Show>
                <p data-migration-status>
                  {report().status === "already_applied"
                    ? "This migration was already applied. Nothing to do."
                    : isResult()
                      ? `${plural(report().applied.length, "file")} changed${report().skipped.length ? `, ${plural(report().skipped.length, "file")} skipped` : ""}.`
                      : `This plan changes ${plural(report().files.length, "file")} and ${plural(report().catalog_changes.length, "app value")}. Nothing has been written yet.`}
                </p>
                <Show when={!isResult() && report().files.length > 0}>
                  <h4>Files</h4>
                  <ul class="migration-files">
                    <For each={report().files}>
                      {(file) => (
                        <li>
                          <details>
                            <summary>{file.path}: {plural(file.patches.length, "patch", "patches")}</summary>
                            <ul>
                              <For each={file.patches}>
                                {(patch) => (
                                  <li>
                                    Bytes {patch.start}–{patch.end} become <code>{patch.replacement}</code>
                                  </li>
                                )}
                              </For>
                            </ul>
                          </details>
                        </li>
                      )}
                    </For>
                  </ul>
                </Show>
                <Show when={!isResult() && report().catalog_changes.length > 0}>
                  <h4>App values</h4>
                  <ul class="migration-files">
                    <For each={report().catalog_changes}>
                      {(change) => (
                        <li>
                          {change.path} {change.target.scope === "block" ? `(block ${change.target.block_id}) ` : ""}
                          {change.operation} {change.key}
                          <Show when={change.value !== null && change.value !== undefined}>
                            {" "}= <code>{JSON.stringify(change.value)}</code>
                          </Show>
                        </li>
                      )}
                    </For>
                  </ul>
                </Show>
                <Show when={isResult() && report().applied.length > 0}>
                  <h4>Changed</h4>
                  <ul class="migration-files"><For each={report().applied}>{(path) => <li>{path}</li>}</For></ul>
                </Show>
                <Show when={report().skipped.length > 0}>
                  <h4>{isResult() ? "Skipped" : "Cannot be changed"}</h4>
                  <ul class="migration-files">
                    <For each={report().skipped}>{(s) => <li>{s.path}: {s.reason}</li>}</For>
                  </ul>
                </Show>
              </section>
            );
          }}
        </Show>

        <div class="migration-actions">
          <Show when={step().kind !== "list"}>
            <button type="button" disabled={!!busy()} onClick={() => void loadList()}>Back</button>
          </Show>
          <button type="button" disabled={busy() === "Applying…"} onClick={close}>
            {step().kind === "result" ? "Done" : "Cancel"}
          </button>
          <Show when={(() => { const s = step(); return s.kind === "plan" && planHasWork(s.plan) ? s.plan : null; })()}>
            {(reviewed) => (
              <button type="button" data-migration-apply disabled={!!busy()} onClick={() => void apply(reviewed())}>
                Apply this plan
              </button>
            )}
          </Show>
        </div>
      </div>
    </dialog>
  );
}
