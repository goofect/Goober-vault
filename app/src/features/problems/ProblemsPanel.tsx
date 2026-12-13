import { createEffect, createMemo, createSignal, For, Show } from "solid-js";
import { createVirtualizer } from "@tanstack/solid-virtual";
import { errorText, host, type WorkspaceProblem } from "../../host";
import { state } from "../../state/vault";

function severityLabel(problem: WorkspaceProblem): string {
  return problem.severity ?? "unclassified";
}

function codeLabel(code: string): string {
  return code.replaceAll("_", " ");
}

/** A vault-wide Problems surface over active parse, schema, shape, storage, rule, and sync diagnostics. */
export function ProblemsPanel() {
  let scroller!: HTMLDivElement;
  const [problems, setProblems] = createSignal<WorkspaceProblem[]>([]);
  const [loading, setLoading] = createSignal(false);
  const [error, setError] = createSignal<string | null>(null);
  let requestSequence = 0;

  createEffect(() => {
    const vaultKey = state.vaultKey;
    const problemsVersion = state.problemsVersion;
    void problemsVersion;
    const request = ++requestSequence;
    if (!vaultKey) {
      setProblems([]);
      setLoading(false);
      setError(null);
      return;
    }

    setLoading(true);
    setError(null);
    void host.workspaceProblems().then((next) => {
      if (request === requestSequence && state.vaultKey === vaultKey) setProblems(next);
    }).catch((cause: unknown) => {
      if (request === requestSequence && state.vaultKey === vaultKey) setError(errorText(cause));
    }).finally(() => {
      if (request === requestSequence && state.vaultKey === vaultKey) setLoading(false);
    });
  });

  const virtual = createVirtualizer({
    get count() { return problems().length; },
    getScrollElement: () => scroller,
    estimateSize: () => 72,
    overscan: 8,
    getItemKey: (index) => {
      const problem = problems()[index];
      return problem ? `${problem.path}\u0000${problem.code}\u0000${index}` : index;
    },
  });
  const rows = createMemo(() => virtual.getVirtualItems());
  const countLabel = createMemo(() => new Intl.NumberFormat().format(problems().length));

  return (
    <section class="problems-panel" aria-label="Problems">
      <header class="problems-panel-header">
        <h2>Problems</h2>
        <span aria-live="polite">
          {countLabel()} {problems().length === 1 ? "diagnostic" : "diagnostics"}
        </span>
      </header>
      <Show when={error()}>
        {(message) => <p class="problems-panel-error" role="alert">Could not refresh problems: {message()}</p>}
      </Show>
      <Show when={loading()}>
        <p class="problems-panel-status" role="status">Loading problems…</p>
      </Show>
      <Show when={!loading() && problems().length === 0 && !error()}>
        <p class="problems-panel-status" role="status">No problems found.</p>
      </Show>
      <div
        ref={scroller}
        class="problems-panel-scroll"
        role="list"
        aria-label="Active diagnostics"
        tabIndex={0}
        hidden={problems().length === 0}
      >
        <div class="problems-panel-canvas" style={{ height: `${virtual.getTotalSize()}px` }}>
          <For each={rows()}>
            {(row) => {
              const problem = () => problems()[row.index];
              return (
                <article
                  class="problems-panel-item"
                  role="listitem"
                  aria-posinset={row.index + 1}
                  aria-setsize={problems().length}
                  aria-label={`${severityLabel(problem())}: ${problem().path || "Workspace"}: ${problem().message}`}
                  style={{ transform: `translateY(${row.start}px)` }}
                >
                  <div class="problems-panel-item-heading">
                    <span class="problems-panel-severity" data-severity={severityLabel(problem())}>
                      {severityLabel(problem())}
                    </span>
                    <strong>{problem().path || "Workspace"}</strong>
                    <span>{codeLabel(problem().code)}</span>
                  </div>
                  <p>{problem().message}</p>
                  <Show when={problem().key}>
                    {(key) => <span class="problems-panel-key">Property: {key()}</span>}
                  </Show>
                </article>
              );
            }}
          </For>
        </div>
      </div>
    </section>
  );
}
