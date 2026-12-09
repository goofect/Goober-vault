import { createSignal, For, Show } from "solid-js";
import {
  catalog,
  dismiss,
  loadDevices,
  relink,
  retireDevice,
  showTransfer,
} from "./catalog";
import type { IdentityReview } from "../../host";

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
      <div class="review-actions">
        <For each={r().candidates}>
          {(c) => (
            <button class="link-button" onClick={() => void relink(r(), c.block_id)}>
              Same block as in {c.path}
              {c.matched_by === "authored_anchor" ? " (same ^id)" : " (same text)"}
            </button>
          )}
        </For>
        <button class="link-button" onClick={() => void dismiss(r())}>
          {r().candidates.length > 0 ? "Not the same block" : "Dismiss"}
        </button>
      </div>
    </li>
  );
}

/** Catalog and transfer notices in the status bar. Each is quiet until it has something
 *  to say, and nothing here changes a note. */
export function CatalogStatus() {
  const [confirming, setConfirming] = createSignal<string | null>(null);
  const problems = () => catalog.sync.ambiguous_fingerprints.length;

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
      <Show when={catalog.reviews.length > 0}>
        <details class="status-diagnostics">
          <summary>
            {catalog.reviews.length} {catalog.reviews.length === 1 ? "block needs" : "blocks need"} a look
          </summary>
          <ul class="diagnostic-list start">
            <For each={catalog.reviews}>{(review) => <ReviewItem review={review} />}</For>
          </ul>
        </details>
      </Show>
      <Show when={catalog.devices.length > 1}>
        <details class="status-diagnostics" onToggle={(e) => e.currentTarget.open && void loadDevices()}>
          <summary>{catalog.devices.filter((d) => !d.retired).length} devices</summary>
          <ul class="diagnostic-list start">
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
          <details class="status-diagnostics" open>
            <summary>
              {t().title} report
            </summary>
            <ul class="diagnostic-list start">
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
