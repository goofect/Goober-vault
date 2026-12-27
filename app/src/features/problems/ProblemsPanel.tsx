import { createEffect, createMemo, createSignal, For, Show, lazy, Suspense } from "solid-js";
import { createVirtualizer } from "@tanstack/solid-virtual";
import { errorText, host, type IdentityReview, type NoteIdentityReview, type WorkspaceProblem } from "../../host";
import {
  catalog,
  dismiss,
  dismissNoteIdentity,
  relink,
  relinkNoteIdentity,
} from "../catalog/catalog";
import { onAppearanceChange } from "../../state/appearance";
import { openNote, state } from "../../state/vault";
import { unknownCommandDiagnostics } from "../../commands";
import { layoutDiagnostics } from "../metrics/StatusBar";
import { ConflictList } from "../conflicts/ConflictList";
import { ThemeDiagnostics } from "../theme/ThemeDiagnostics";

const BlockCandidates = lazy(() => import("../catalog/BlockCandidates"));

export type ProblemFilter = "all" | "conflicts" | "reviews" | "theme";

const FILTERS: ReadonlyArray<[ProblemFilter, string]> = [
  ["all", "All"], ["conflicts", "Conflicts"], ["reviews", "Reviews"], ["theme", "Theme"],
];

function severityLabel(problem: WorkspaceProblem): string {
  return problem.severity ?? "unclassified";
}

function codeLabel(code: string): string {
  return code.replaceAll("_", " ");
}

function BlockIdentityReviewRow(props: { review: IdentityReview }) {
  const [pending, setPending] = createSignal(false);
  const run = async (action: () => Promise<void>) => {
    if (pending()) return;
    setPending(true);
    try {
      await action();
    } finally {
      setPending(false);
    }
  };

  return (
    <li role="listitem" aria-label={`Block identity review: ${props.review.from_path}`}>
      <strong>Block identity review</strong>
      <span>
        {props.review.from_path}: {props.review.anchor ? `^${props.review.anchor}` : "a block"} needs an identity decision.
      </span>
      <Show when={props.review.candidates.length === 0}>
        <button class="link-button" type="button" disabled>Confirm</button>
      </Show>
      <Suspense>
        <BlockCandidates
          review={props.review}
          pending={pending()}
          action={(candidate) => `Confirm same block in ${candidate.path}`}
          onPick={(id) => void run(() => relink(props.review, id))}
        />
      </Suspense>
      <button
        class="link-button"
        type="button"
        disabled={pending()}
        onClick={() => void run(() => dismiss(props.review))}
      >
        Dismiss block review
      </button>
    </li>
  );
}

function NoteIdentityReviewRow(props: { review: NoteIdentityReview }) {
  const [pending, setPending] = createSignal(false);
  const run = async (action: () => Promise<void>) => {
    if (pending()) return;
    setPending(true);
    try {
      await action();
    } finally {
      setPending(false);
    }
  };
  const candidate = () => props.review.candidate_paths[0];

  return (
    <li role="listitem" aria-label={`Note identity review: ${props.review.from_path}`}>
      <strong>Note identity review</strong>
      <span>Previous path: {props.review.from_path}</span>
      <For each={props.review.candidate_paths}>
        {(path) => <span>Candidate path: {path}</span>}
      </For>
      <Show
        when={props.review.candidate_paths.length === 1}
        fallback={<button class="link-button" type="button" disabled>Confirm relink</button>}
      >
        <button
          class="link-button"
          type="button"
          disabled={pending()}
          onClick={() => void run(() => relinkNoteIdentity(props.review, candidate()))}
        >
          Confirm relink to {candidate()}
        </button>
      </Show>
      <button
        class="link-button"
        type="button"
        disabled={pending()}
        onClick={() => void run(() => dismissNoteIdentity(props.review))}
      >
        Dismiss note review
      </button>
    </li>
  );
}

/** The one vault-wide place for problems: diagnostics, conflicts, identity reviews, and theme
 *  warnings. "All" shows everything; each other filter shows one of the last three. */
export function ProblemsPanel() {
  let scroller!: HTMLDivElement;
  const [problems, setProblems] = createSignal<WorkspaceProblem[]>([]);
  /** The vault whose first reply, good or not, has arrived. */
  const [answered, setAnswered] = createSignal<string | null>(null);
  // Only the first read is announced: a later one keeps what is on screen.
  const loading = () => Boolean(state.vaultKey) && answered() !== state.vaultKey;
  const [error, setError] = createSignal<string | null>(null);
  let requestSequence = 0;
  const [filter, setFilter] = createSignal<ProblemFilter>("all");
  const shows = (part: ProblemFilter) => filter() === "all" || filter() === part;
  const hasReviews = () => catalog.reviews.length > 0 || catalog.noteIdentityReviews.length > 0;

  createEffect(() => {
    const vaultKey = state.vaultKey;
    const problemsVersion = state.problemsVersion;
    void problemsVersion;
    const request = ++requestSequence;
    if (!vaultKey) {
      setProblems([]);
      setAnswered(null);
      setError(null);
      return;
    }

    void host.workspaceProblems().then((next) => {
      if (request !== requestSequence || state.vaultKey !== vaultKey) return;
      setProblems(next);
      setError(null);
      setAnswered(vaultKey);
    }).catch((cause: unknown) => {
      if (request !== requestSequence || state.vaultKey !== vaultKey) return;
      setError(errorText(cause));
      setAnswered(vaultKey);
    });
  });

  const virtual = createVirtualizer({
    get count() { return problems().length; },
    getScrollElement: () => scroller,
    estimateSize: () => {
      const height = Number.parseFloat(getComputedStyle(document.documentElement).getPropertyValue("--row-height"));
      return (Number.isFinite(height) && height > 0 ? height : 28) * 3;
    },
    overscan: 8,
    getItemKey: (index) => {
      const problem = problems()[index];
      return problem ? `${problem.path}\u0000${problem.code}\u0000${index}` : index;
    },
  });
  onAppearanceChange(() => {
    virtual.measure();
    scroller.querySelectorAll<HTMLElement>(".problems-panel-item")
      .forEach((row) => virtual.measureElement(row));
  });
  const rows = createMemo(() => virtual.getVirtualItems());
  // Keymap and layout files are read by the app, not the index, so the index reports none.
  const fileIssues = createMemo(() => [
    ...[...(state.keymapFile?.diagnostics ?? []), ...unknownCommandDiagnostics()]
      .map((issue) => ({ path: issue.path || "Keymap", message: issue.message })),
    ...layoutDiagnostics(state.layoutRegistry)
      .map((issue) => ({ path: issue.path || "Layouts", message: issue.message })),
  ]);
  const total = () => problems().length + fileIssues().length;
  const countLabel = createMemo(() => new Intl.NumberFormat().format(total()));

  return (
    <section class="problems-panel" aria-label="Problems" data-filter={filter()}>
      <header class="problems-panel-header">
        <h2>Problems</h2>
        <span aria-live="polite">
          {countLabel()} {total() === 1 ? "diagnostic" : "diagnostics"}
        </span>
      </header>
      <div class="problems-panel-filters" role="group" aria-label="Show">
        <For each={FILTERS}>
          {([value, label]) => (
            <button type="button" aria-pressed={filter() === value} onClick={() => setFilter(value)}>{label}</button>
          )}
        </For>
      </div>
      <Show when={filter() === "reviews" && !hasReviews()}>
        <p class="problems-panel-status" role="status">No identity reviews.</p>
      </Show>
      <Show when={hasReviews()}>
        <section class="problems-panel-reviews" aria-label="Identity reviews" hidden={!shows("reviews")}>
          <h3>Identity reviews</h3>
          <ul class="problems-panel-review-list" role="list" aria-label="Identity reviews">
            <For each={catalog.reviews}>
              {(review) => <BlockIdentityReviewRow review={review} />}
            </For>
            <For each={catalog.noteIdentityReviews}>
              {(review) => <NoteIdentityReviewRow review={review} />}
            </For>
          </ul>
        </section>
      </Show>
      <Show when={filter() === "all" && !loading() && error()}>
        {(message) => <p class="problems-panel-error" role="alert">Could not refresh problems: {message()}</p>}
      </Show>
      <Show when={filter() === "all" && loading()}>
        <p class="problems-panel-status" role="status">Loading problems…</p>
      </Show>
      <Show when={filter() === "all" && !loading() && total() === 0 && !error()}>
        <p class="problems-panel-status" role="status">No problems found.</p>
      </Show>
      <Show when={filter() === "all" && fileIssues().length > 0}>
        <ul class="problems-panel-review-list" role="list" aria-label="Keymap and layout diagnostics">
          <For each={fileIssues()}>
            {(issue) => <li role="listitem"><strong>{issue.path}</strong><span>{issue.message}</span></li>}
          </For>
        </ul>
      </Show>
      <div
        ref={scroller}
        class="problems-panel-scroll"
        role="list"
        aria-label="Active diagnostics"
        tabIndex={0}
        hidden={filter() !== "all" || problems().length === 0}
      >
        <div class="problems-panel-canvas" style={{ height: `${virtual.getTotalSize()}px` }}>
          <For each={rows()}>
            {(row) => (
              // problems() can shrink before the virtualizer drops the item: none, no row.
              <Show when={problems()[row.index]}>
                {(problem) => {
                  // Declarations under .notes-app/ and vault-wide problems have no note to open.
                  const opens = () => /^(?!\.).*\.md$/i.test(problem().path);
                  return (
                    <article
                      class="problems-panel-item"
                      data-index={row.index}
                      ref={virtual.measureElement}
                      role="listitem"
                      aria-posinset={row.index + 1}
                      aria-setsize={problems().length}
                      aria-label={`${severityLabel(problem())}: ${problem().path || "Workspace"}: ${problem().message}`}
                      style={{ transform: `translateY(${row.start}px)` }}
                      data-opens={opens() ? "" : undefined}
                      onClick={(event) => {
                        // A click that ends a text selection is for copying, not for opening.
                        if (opens() && (event.detail === 0 || window.getSelection()?.isCollapsed !== false)) {
                          void openNote(problem().path);
                        }
                      }}
                    >
                      <div class="problems-panel-item-heading">
                        <span class="problems-panel-severity" data-severity={severityLabel(problem())}>
                          {severityLabel(problem())}
                        </span>
                        <Show when={opens()} fallback={<strong>{problem().path || "Workspace"}</strong>}>
                          {/* The click reaches the row, which opens the note. */}
                          <button type="button" class="link-button"><strong>{problem().path}</strong></button>
                        </Show>
                        <span>{codeLabel(problem().code)}</span>
                      </div>
                      <p>{problem().message}</p>
                      <Show when={problem().key}>
                        {(key) => <span class="problems-panel-key">Property: {key()}</span>}
                      </Show>
                    </article>
                  );
                }}
              </Show>
            )}
          </For>
        </div>
      </div>
      <div class="problems-panel-part" hidden={!shows("conflicts")}>
        <ConflictList />
      </div>
      <div class="problems-panel-part" hidden={!shows("theme")}>
        <ThemeDiagnostics />
      </div>
    </section>
  );
}
