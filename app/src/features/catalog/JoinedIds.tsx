import { createResource, For, Show } from "solid-js";
import { errorText, type IdentityLink } from "../../host";
import { identityLinksApi } from "../../host/api/identityLinks";
import { setState } from "../../state/vault";

/** Blocks two devices each named before they synced, with the join undone or remade on request.
 *  Loaded only when the status bar is shown. */
export default function JoinedIds() {
  const [links, { refetch }] = createResource(() => identityLinksApi.list());
  const set = async (link: IdentityLink, linked: boolean) => {
    try {
      await identityLinksApi.set(link.ids[0], link.ids[1], linked);
    } catch (e) {
      setState("error", errorText(e));
    }
    await refetch();
  };

  return (
    <Show when={links.latest?.length}>
      <details data-part="status-diagnostics">
        <summary>
          {links.latest!.length} {links.latest!.length === 1 ? "block had" : "blocks had"} two IDs
        </summary>
        <ul class="start" data-part="diagnostic-list" role="list" aria-label="Joined block IDs">
          <For each={links.latest}>
            {(link) => (
              <li role="listitem">
                <span>
                  {link.path ? `${link.path}: “${link.excerpt}”` : "A block with no record of its text"}
                  {link.linked ? " (joined)" : " (kept apart)"}
                </span>
                <div class="review-actions">
                  <button class="link-button" type="button" onClick={() => void set(link, !link.linked)}>
                    {link.linked ? "Undo join" : "Join again"}
                  </button>
                </div>
              </li>
            )}
          </For>
        </ul>
      </details>
    </Show>
  );
}
