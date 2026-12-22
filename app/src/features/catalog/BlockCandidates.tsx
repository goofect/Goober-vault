import { For, Show } from "solid-js";
import type { IdentityCandidate, IdentityReview } from "../../host";

const WHY: Record<IdentityCandidate["matched_by"], string> = {
  authored_anchor: "same ^id",
  content_hash: "same text",
  similar_text: "similar text",
};

/** What a block read, and the blocks it may be now. Loaded only when a review is shown. */
export default function BlockCandidates(props: {
  review: IdentityReview;
  action: (candidate: IdentityCandidate) => string;
  pending?: boolean;
  onPick: (candidateId: string) => void;
}) {
  return (
    <>
      <Show when={props.review.excerpt}>{(text) => <span>It read: “{text()}”</span>}</Show>
      <For each={props.review.candidates}>
        {(candidate) => (
          <div class="review-actions">
            <span>
              {`Line ${candidate.line}: “${candidate.excerpt}” (${WHY[candidate.matched_by]})`}
            </span>
            <button
              class="link-button"
              type="button"
              disabled={props.pending}
              onClick={() => props.onPick(candidate.block_id)}
            >
              {props.action(candidate)}
            </button>
          </div>
        )}
      </For>
    </>
  );
}
