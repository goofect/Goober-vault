import { createSignal, For, Show, lazy, Suspense } from "solid-js";
import {
  catalog,
  dismiss,
  dismissBlockMove,
  finishIncompleteBlockMove,
  loadDevices,
  relink,
  relinkNoteIdentity,
  retireDevice,
  showTransfer,
} from "./catalog";
import type { BlockMoveChangedNote, IdentityReview, IncompleteBlockMove, NoteIdentityReview } from "../../host";

const BlockCandidates = lazy(() => import("./BlockCandidates"));
const JoinedIds = lazy(() => import("./JoinedIds"));

const short = (id: string) => id.slice(0, 8);

function ReviewItem(props: { review: IdentityReview }) {
  const r = () => props.review;
  const where = () => (r().anchor ? `^${r().anchor}` : "a block");
  return (
    <li>
      <strong>{r().from_path}</strong>
      <span>
        {where()} is gone from this note.
        <Show when={r().candidates.length === 0}> Nothing in the vault matches it exactly.</Show>
        <Show when={r().probable_move}> It looks like it moved.</Show>
      </span>
      <Suspense>
        <BlockCandidates
          review={r()}
          action={(c) => `Same block as in ${c.path}`}
          onPick={(id) => void relink(r(), id)}
        />
      </Suspense>
      <div class="review-actions">
        <button class="link-button" onClick={() => void dismiss(r())}>
          {r().candidates.length > 0 ? "Not the same block" : "Dismiss"}
        </button>
      </div>
    </li>
  );
}

function NoteIdentityReviewItem(props: { review: NoteIdentityReview }) {
  const r = () => props.review;
  return (
    <li role="listitem">
      <strong>Needs review</strong>
      <span>Previous path: <strong>{r().from_path}</strong></span>
      <For each={r().candidate_paths}>
        {(candidatePath) => (
          <div class="review-actions">
            <span>Candidate path: <strong>{candidatePath}</strong></span>
            <Show when={r().candidate_paths.length === 1}>
              <button
                class="link-button"
                onClick={() => void relinkNoteIdentity(r(), candidatePath)}
              >
                Relink from {r().from_path} to {candidatePath}
              </button>
            </Show>
          </div>
        )}
      </For>
      <Show when={r().candidate_paths.length === 0}>
        <span>No exact content match is available yet.</span>
      </Show>
      <Show when={r().candidate_paths.length > 1}>
        <span>More than one note matches; relinking is unavailable until there is one exact match.</span>
      </Show>
    </li>
  );
}

function IncompleteMoveItem(props: { move: IncompleteBlockMove }) {
  const [changed, setChanged] = createSignal<BlockMoveChangedNote[] | null>(null);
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
  const finish = (confirmed: Record<string, string> = {}) => run(async () => {
    const outcome = await finishIncompleteBlockMove(props.move.move_id, confirmed);
    setChanged(outcome?.kind === "changed" ? outcome.notes : null);
  });
  const dismiss = () => run(() => dismissBlockMove(props.move.move_id));
  const confirmed = () => Object.fromEntries((changed() ?? []).map((note) => [note.note, note.hash]));

  return (
    <li role="listitem">
      <strong>Move from {props.move.source} to {props.move.destination}</strong>
      <span>Block ^{props.move.anchor} could not finish: {props.move.reason}.</span>
      <Show when={props.move.pending_notes.length > 0}>
        <span>Waiting on: {props.move.pending_notes.join(", ")}</span>
      </Show>
      <div class="review-actions">
        <button class="link-button" type="button" disabled={pending()} onClick={() => void finish()}>
          Finish
        </button>
        <button class="link-button" type="button" disabled={pending()} onClick={() => void dismiss()}>
          Dismiss
        </button>
      </div>
      <Show when={(changed()?.length ?? 0) > 0}>
        <span>These notes changed since this move was planned:</span>
        <ul class="start" data-part="diagnostic-list" role="list" aria-label="Changed notes">
          <For each={changed() ?? []}>
            {(note) => <li role="listitem">{note.note} changed since this move was planned.</li>}
          </For>
        </ul>
        <button class="link-button" type="button" disabled={pending()} onClick={() => void finish(confirmed())}>
          Confirm changed notes and finish
        </button>
      </Show>
    </li>
  );
}

/** Catalog and transfer notices in the status bar. Note changes go through the core's
 *  revision-checked commands. */
export function CatalogStatus() {
  const [confirming, setConfirming] = createSignal<string | null>(null);
  const problems = () => catalog.sync.ambiguous_fingerprints.length;
  const diagnostics = () => catalog.sync.diagnostics ?? [];

  return (
    <>
      <Show when={catalog.sync.incomplete_devices.length > 0}>
        <span title="Some change files from another device have not arrived yet. They are tried again automatically; until then later changes from that device wait.">
          Sync incomplete
        </span>
      </Show>
      <Show when={problems() > 0}>
        <span title="Two devices gave the same block different identities. Both are kept until you choose.">
          {problems()} {problems() === 1 ? "block has" : "blocks have"} two identities
        </span>
      </Show>
      <Suspense>
        <JoinedIds />
      </Suspense>
      <Show when={diagnostics().length > 0}>
        <details data-part="status-diagnostics">
          <summary>{diagnostics().length} catalog sync {diagnostics().length === 1 ? "diagnostic" : "diagnostics"}</summary>
          <ul class="start" data-part="diagnostic-list" role="list" aria-label="Catalog sync diagnostics">
            <For each={diagnostics()}>{(diagnostic) => <li role="listitem">{diagnostic}</li>}</For>
          </ul>
        </details>
      </Show>
      <Show when={catalog.reviews.length > 0}>
        <details data-part="status-diagnostics">
          <summary>
            {catalog.reviews.length} {catalog.reviews.length === 1 ? "block needs" : "blocks need"} a look
          </summary>
          <ul class="start" data-part="diagnostic-list">
            <For each={catalog.reviews}>{(review) => <ReviewItem review={review} />}</For>
          </ul>
        </details>
      </Show>
      <Show when={catalog.noteIdentityReviews.length > 0}>
        <details data-part="status-diagnostics">
          <summary>
            {catalog.noteIdentityReviews.length} {catalog.noteIdentityReviews.length === 1 ? "note needs" : "notes need"} an identity review
          </summary>
          <ul class="start" data-part="diagnostic-list" role="list" aria-label="Note identity reviews">
            <For each={catalog.noteIdentityReviews}>
              {(review) => <NoteIdentityReviewItem review={review} />}
            </For>
          </ul>
        </details>
      </Show>
      <Show when={catalog.incompleteMoves.length > 0}>
        <details data-part="status-diagnostics">
          <summary>
            {catalog.incompleteMoves.length} incomplete {catalog.incompleteMoves.length === 1 ? "block move needs" : "block moves need"} attention
          </summary>
          <ul class="start" data-part="diagnostic-list" role="list" aria-label="Incomplete block moves">
            <For each={catalog.incompleteMoves}>
              {(move) => <IncompleteMoveItem move={move} />}
            </For>
          </ul>
        </details>
      </Show>
      <Show when={catalog.devices.length > 1}>
        <details data-part="status-diagnostics" onToggle={(e) => e.currentTarget.open && void loadDevices()}>
          <summary>{catalog.devices.filter((d) => !d.retired).length} devices</summary>
          <ul class="start" data-part="diagnostic-list">
            <For each={catalog.devices}>
              {(device) => (
                <li>
                  <strong>
                    {short(device.device_id)}
                    {device.is_local ? " (this device)" : ""}
                    {device.retired ? " (retired)" : ""}
                  </strong>
                  <span>{device.last_sequence} changes seen</span>
                  <Show when={!device.retired && !device.is_local}>
                    <div class="review-actions">
                      <Show
                        when={confirming() === device.device_id}
                        fallback={
                          <button class="link-button" onClick={() => setConfirming(device.device_id)}>
                            Retire this device…
                          </button>
                        }
                      >
                        <span>Its later changes will be ignored.</span>
                        <button
                          class="link-button"
                          onClick={() => {
                            setConfirming(null);
                            void retireDevice(device.device_id);
                          }}
                        >
                          Retire it
                        </button>
                        <button class="link-button" onClick={() => setConfirming(null)}>
                          Keep it
                        </button>
                      </Show>
                    </div>
                  </Show>
                </li>
              )}
            </For>
          </ul>
        </details>
      </Show>
      <Show when={catalog.transfer}>
        {(t) => (
          <details data-part="status-diagnostics" open>
            <summary>
              {t().title} report
            </summary>
            <ul class="start" data-part="diagnostic-list">
              <li>
                <strong>{t().destination}</strong>
                <span>{t().copied.length} copied</span>
              </li>
              <For each={t().renamed}>
                {([from, to]) => (
                  <li>
                    <strong>{from}</strong>
                    <span>kept as {to}, because that name was taken</span>
                  </li>
                )}
              </For>
              <For each={t().skipped}>
                {(item) => (
                  <li>
                    <strong>{item.path || "(unknown)"}</strong>
                    <span>skipped: {item.reason}</span>
                  </li>
                )}
              </For>
              <For each={t().mismatched}>
                {(path) => (
                  <li>
                    <strong>{path}</strong>
                    <span>did not match its source and was not kept</span>
                  </li>
                )}
              </For>
              <li>
                <button class="link-button" onClick={() => showTransfer(null)}>
                  Close report
                </button>
              </li>
            </ul>
          </details>
        )}
      </Show>
    </>
  );
}
