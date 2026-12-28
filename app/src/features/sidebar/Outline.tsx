// The open note's headings. Choosing one opens the note at its line and moves to its text.

import { createResource, For, Match, Show, Switch } from "solid-js";
import { host, type IndexedBlock } from "../../host";
import { openNote, setState, state } from "../../state/vault";
import { followedNote } from "../editor/followed";
import { cursorPosition } from "../editor/cursor";
import { focusEditorForNote } from "../editor/registry";
import { PanelNotice } from "../states/PanelNotice";

export interface OutlineHeading {
  line: number;
  depth: number;
  text: string;
  /** The headings nested under this one. */
  below: OutlineHeading[];
}

/** A heading path is its headings joined by "#". A heading may itself contain "#", so the
 *  path is read against the headings above it rather than split. */
export function outlineHeadings(blocks: readonly Pick<IndexedBlock, "kind" | "line" | "heading_path">[]): OutlineHeading[] {
  const above: { path: string; heading: OutlineHeading }[] = [];
  const top: OutlineHeading[] = [];
  for (const block of blocks) {
    const path = block.heading_path;
    if (block.kind !== "heading" || path === null) continue;
    while (above.length && !path.startsWith(`${above.at(-1)!.path}#`)) above.pop();
    const parent = above.at(-1);
    const heading = { line: block.line, depth: above.length, text: parent ? path.slice(parent.path.length + 1) : path, below: [] };
    (parent?.heading.below ?? top).push(heading);
    above.push({ path, heading });
  }
  return top;
}

/** The line of the last heading at or above a line: the one the line is under. */
function headingAt(headings: readonly OutlineHeading[], line: number): number | undefined {
  const last = headings.filter((heading) => heading.line <= line).at(-1);
  return last && (headingAt(last.below, line) ?? last.line);
}

function Branches(props: { of: OutlineHeading[]; path: string; current: number | undefined }) {
  return (
    <ul>
      <For each={props.of}>
        {(heading) => (
          <li>
            <button class="outline-row" title={heading.text} style={{ "--depth": String(heading.depth) }} aria-current={heading.line === props.current ? "location" : undefined} onClick={() => open(props.path, heading.line)}>
              {heading.text}
            </button>
            <Show when={heading.below.length}><Branches of={heading.below} path={props.path} current={props.current} /></Show>
          </li>
        )}
      </For>
    </ul>
  );
}

function open(path: string, line: number) {
  // The editor scrolls when the line changes, so the same heading can be chosen again.
  setState("scrollToLine", null);
  void openNote(path, line);
  focusEditorForNote(state.vaultKey ?? "", path);
}

export function Outline() {
  const [outline, { refetch }] = createResource(
    () => { const path = followedNote(); return path ? { path, version: state.indexVersion } : false; },
    async ({ path }) => {
      try {
        return { path, headings: outlineHeadings((await host.noteBlocks(path)).blocks), problem: null };
      } catch (e) {
        return { path, headings: [], problem: (e as { message?: string }).message ?? "Could not read the headings." };
      }
    },
  );
  /** Only what was read for the note now open; a refresh of it keeps the list in place. */
  const shown = () => (outline.latest?.path === followedNote() ? outline.latest : undefined);
  const current = () => {
    const at = cursorPosition();
    return at?.path === followedNote() ? headingAt(shown()?.headings ?? [], at.line) : undefined;
  };
  return (
    <div class="outline-list" role="group" aria-label="Outline">
      <Switch>
        <Match when={!followedNote()}><PanelNotice kind="empty" class="empty" text="No note open." /></Match>
        <Match when={shown()?.problem}>{(problem) => <PanelNotice kind="error" class="empty" text={problem()} retry={() => void refetch()} />}</Match>
        <Match when={shown()?.headings.length === 0}><PanelNotice kind="empty" class="empty" text="No headings in this note." /></Match>
        <Match when={shown()}>
          {(found) => <Branches of={found().headings} path={found().path} current={current()} />}
        </Match>
      </Switch>
    </div>
  );
}
