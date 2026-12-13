// Loaders for fenced `view` blocks (6.3, D99). A live block names its fence by position in
// an open session's live document; a static block (a static mirror, a hover preview) names
// it by the source line the rendered HTML gives. The core reads the body in both cases.

import { host } from "../../host";
import type { LiveParse } from "../../host/types";
import type { ViewBlockProps } from "../views/ViewBlock";
import type { LiveSync } from "./liveSync";

/** Rows per page of a live view block. */
export const VIEW_BLOCK_PAGE_SIZE = 50;

export function liveViewBlockOrdinal(parse: LiveParse | null, from: number, position: number): number | null {
  if (!parse || position < from) return null;
  const ordinal = parse.view_blocks.filter((blockFrom) => blockFrom >= from).indexOf(position);
  return ordinal < 0 ? null : ordinal;
}

/** The view renderers load only when a note first shows a view block, so the editor chunk
 *  stays small. A block removed before they load is never drawn. */
function mountViewBlock(container: HTMLElement, props: ViewBlockProps): () => void {
  let dispose: (() => void) | undefined;
  let cancelled = false;
  void import("../views/ViewBlock").then(
    (module) => {
      if (!cancelled) dispose = module.mountViewBlock(container, props);
    },
    () => {
      if (!cancelled) container.textContent = "Views could not be loaded.";
    },
  );
  return () => {
    cancelled = true;
    dispose?.();
    dispose = undefined;
  };
}

export interface LiveViewBlock {
  body: string;
  /** The note that holds the block (it may be renamed while open). */
  path: () => string;
  live: LiveSync;
  /** The editor offset this editor's text starts at in the live document: 0 for a note
   *  editor, the slice start for a mirror. */
  from: () => number;
  /** The live document offset of this widget's opening fence. */
  position: () => number;
  changed: () => void;
}

/** An interactive block in an editor session. Pending edits are sent before each request,
 *  because the core reads the block from the live document. */
export function mountLiveViewBlock(container: HTMLElement, block: LiveViewBlock): () => void {
  const target = () => {
    const from = block.from();
    const ordinal = liveViewBlockOrdinal(block.live.parse(), from, block.position());
    if (ordinal === null) throw new Error("This view block is not present in the current core parse.");
    return { kind: "live" as const, key: block.live.key, from, ordinal };
  };
  return mountViewBlock(container, {
    body: block.body,
    path: block.path(),
    mode: "live",
    onChange: block.changed,
    load: async (cursor, sort) => {
      await block.live.flush();
      return host.viewBlockRun({ path: block.path(), target: target(), sort, cursor, page_size: VIEW_BLOCK_PAGE_SIZE });
    },
    save: async (sort) => {
      await block.live.flush();
      return host.viewBlockSave({ path: block.path(), target: target(), sort });
    },
  });
}

/** A read-only block from the saved file, at most `rowLimit` rows. */
export function mountStaticViewBlock(path: string, line: number, body: string, container: HTMLElement, rowLimit: number): () => void {
  return mountViewBlock(container, {
    body,
    path,
    mode: "static",
    rowLimit,
    load: (cursor) => host.viewBlockRun({ path, target: { kind: "saved", line }, sort: null, cursor, page_size: rowLimit }),
  });
}
