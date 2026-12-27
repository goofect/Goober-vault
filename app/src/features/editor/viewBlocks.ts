// Loaders for fenced `view` blocks (REQ-VUE-11). Both paths name fences by the core parse
// revision and ordinal; static blocks first resolve the rendered source line in that parse.

import { host } from "../../host";
import type { LiveParse, Revision } from "../../host/types";
import type { ViewBlockProps } from "../views/ViewBlock";
import { STATIC_VIEW_ROWS } from "../views/staticRows";
import type { LiveSync } from "./liveSync";

/** Rows per page of a live view block. */
export const VIEW_BLOCK_PAGE_SIZE = 50;
let staticViewBlockSerial = 0;

export function liveViewBlockOrdinal(parse: LiveParse | null, from: number, position: number): number | null {
  if (!parse || position < from) return null;
  const ordinal = parse.view_blocks.indexOf(position);
  return ordinal < 0 ? null : ordinal;
}

function sameRevision(left: Revision, right: Revision): boolean {
  return left.size === right.size && left.mtime_ms === right.mtime_ms && left.hash === right.hash;
}

function lineStart(source: string, line: number): number | null {
  if (!Number.isInteger(line) || line < 1) return null;
  const editorSource = source.replace(/^\uFEFF/u, "").replace(/\r\n?/g, "\n");
  let from = 0;
  for (let current = 1; current < line; current++) {
    const newline = editorSource.indexOf("\n", from);
    if (newline < 0) return null;
    from = newline + 1;
  }
  return from;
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
    const parse = block.live.parse();
    if (!parse) throw new Error("This view block is not present in the current core parse.");
    const from = block.from();
    const ordinal = liveViewBlockOrdinal(parse, from, block.position());
    if (ordinal === null) throw new Error("This view block is not present in the current core parse.");
    return { kind: "live" as const, note_id: block.live.key, rev: parse.revision, block_ordinal: ordinal };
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
    save: async (sort, name) => {
      await block.live.flush();
      return host.viewBlockSave({ path: block.path(), target: target(), sort, ...(name ? { name } : {}) });
    },
  });
}

/** A read-only block from the saved file, capped at `STATIC_VIEW_ROWS` rows. */
export function mountStaticViewBlock(path: string, line: number, body: string, container: HTMLElement): () => void {
  const key = `static-view-block-${path}\u0000${++staticViewBlockSerial}`;
  let target: Promise<{ kind: "live"; note_id: string; rev: number; block_ordinal: number }> | undefined;
  const blockTarget = () => target ??= (async () => {
    const before = await host.noteRead(path);
    if (before.lossy) throw new Error("This note is not valid UTF-8.");
    const parse = await host.liveOpen(key, path, 0);
    const after = await host.noteRead(path);
    if (!sameRevision(before.revision, after.revision)) {
      throw new Error("This view block changed while it was loading.");
    }
    const position = lineStart(before.text, line);
    const ordinal = position === null ? -1 : parse.view_blocks.indexOf(position);
    if (ordinal < 0) throw new Error("This view block is not present in the current core parse.");
    return { kind: "live" as const, note_id: key, rev: parse.revision, block_ordinal: ordinal };
  })();
  const dispose = mountViewBlock(container, {
    body,
    path,
    mode: "static",
    load: async (cursor) => host.viewBlockRun({ path, target: await blockTarget(), sort: null, cursor, page_size: STATIC_VIEW_ROWS }),
  });
  return () => {
    dispose();
    if (target) void target.then(() => host.liveClose(key), () => host.liveClose(key)).catch(() => {});
  };
}
