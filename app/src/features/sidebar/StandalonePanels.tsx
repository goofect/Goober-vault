// Search, tags, outline and links as panels of their own, so a layout can put each one anywhere
// (REQ-WRK-27). They show the same lists as the Files panel and the foot of the note.

import { Show, type JSX } from "solid-js";
import { runSearch, state } from "../../state/vault";
import { followedNote } from "../editor/followed";
import { Backlinks } from "../backlinks/Backlinks";
import { Outgoing } from "../backlinks/Outgoing";
import { SearchField, SearchResults } from "../search/Search";
import { markPanelOnScreen, panelOnScreen, type StandalonePanel } from "../workspace/panelsOnScreen";
import { Outline } from "./Outline";
import { TagList } from "./TagList";
import { PanelNotice } from "../states/PanelNotice";

function Frame(props: { kind: StandalonePanel; label: string; children: JSX.Element }) {
  markPanelOnScreen(props.kind);
  return (
    <section class="side-panel" data-side-panel={props.kind} aria-label={props.label}>
      <Show when={state.info} fallback={<PanelNotice kind="empty" class="empty" text="No folder open." />}>{props.children}</Show>
    </section>
  );
}

export function SearchPanel() {
  return (
    <Frame kind="search" label="Search">
      <SearchField />
      <Show when={state.query.trim()} fallback={<PanelNotice kind="empty" class="empty" text="Results show here as you type." />}>
        <SearchResults />
      </Show>
    </Frame>
  );
}

export function TagsPanel() {
  // Choosing a tag searches for it. With nowhere else to show the notes, they show here.
  const here = () => state.query.trim() !== "" && !panelOnScreen("search") && !panelOnScreen("file_tree");
  return (
    <Frame kind="tags" label="Tags">
      <Show when={here()} fallback={<TagList />}>
        <button type="button" class="link-button side-panel-back" onClick={() => void runSearch("")}>Back to all tags</button>
        <SearchResults />
      </Show>
    </Frame>
  );
}

export function OutlinePanel() {
  return <Frame kind="outline" label="Outline"><Outline /></Frame>;
}

export function LinksPanel() {
  return (
    <Frame kind="links" label="Links">
      <Show when={followedNote()} fallback={<PanelNotice kind="empty" class="empty" text="No note open." />}>
        {(path) => (
          <>
            <Backlinks path={path()} />
            <Outgoing path={path()} />
          </>
        )}
      </Show>
    </Frame>
  );
}
