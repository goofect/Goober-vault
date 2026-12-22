// Pasted and dropped images: the file is saved next to the note and linked as `![[name]]`.

import { type Extension, StateEffect, StateField, Transaction } from "@codemirror/state";
import { EditorView } from "@codemirror/view";

const EXTENSIONS: Record<string, string> = {
  "image/png": "png",
  "image/jpeg": "jpg",
  "image/gif": "gif",
  "image/webp": "webp",
};

export interface ImageInsertHooks {
  /** Saves the file next to the open note and returns the path it was given. */
  save(name: string, bytes: Uint8Array): Promise<string>;
  failed(message: string): void;
}

/** The image files a paste or drop should save. Copied text often carries a picture of
 *  itself as well (office apps do this), so a paste with text stays a text paste. */
export function imagesToInsert(transfer: DataTransfer, source: "paste" | "drop"): File[] {
  if (source === "paste" && Array.from(transfer.types).includes("text/plain")) return [];
  return Array.from(transfer.files).filter((file) => file.type in EXTENSIONS);
}

export function pastedImageName(mime: string, now: Date): string {
  const two = (value: number) => String(value).padStart(2, "0");
  const stamp = `${now.getFullYear()}${two(now.getMonth() + 1)}${two(now.getDate())}`
    + `${two(now.getHours())}${two(now.getMinutes())}${two(now.getSeconds())}`;
  return `Pasted image ${stamp}.${EXTENSIONS[mime] ?? "png"}`;
}

/** Where each image still being saved will go. Held in the editor state, so it follows
 *  edits and is dropped when the editor moves to another note. */
interface Place { from: number; to: number }
const start = StateEffect.define<{ id: number } & Place>();
const end = StateEffect.define<number>();
const places = StateField.define<ReadonlyMap<number, Place>>({
  create: () => new Map(),
  update(value, transaction) {
    let next = value;
    if (transaction.docChanged && value.size) {
      next = new Map([...value].map(([id, place]) => {
        const from = transaction.changes.mapPos(place.from, 1);
        return [id, { from, to: Math.max(from, transaction.changes.mapPos(place.to, -1)) }];
      }));
    }
    for (const effect of transaction.effects) {
      if (effect.is(start)) next = new Map(next).set(effect.value.id, { from: effect.value.from, to: effect.value.to });
      if (effect.is(end)) {
        const without = new Map(next);
        without.delete(effect.value);
        next = without;
      }
    }
    return next;
  },
});

let lastId = 0;

/** A read-only note takes no image; say so rather than doing nothing. */
function refused(view: EditorView, hooks: ImageInsertHooks) {
  if (view.state.readOnly) hooks.failed("Read-only note: image not added.");
  return view.state.readOnly;
}

async function saveAndLink(
  view: EditorView,
  hooks: ImageInsertHooks,
  files: { file: File; name: string }[],
  place: Place,
) {
  const id = ++lastId;
  view.dispatch({ effects: start.of({ id, ...place }) });
  const saved: string[] = [];
  for (const { file, name } of files) {
    try {
      const path = await hooks.save(name, new Uint8Array(await file.arrayBuffer()));
      saved.push(path.split("/").pop()!);
    } catch (e) {
      hooks.failed((e as { message?: string }).message ?? `Could not save ${name}.`);
    }
  }
  const at = view.state.field(places, false)?.get(id);
  if (!at || view.state.readOnly || !view.dom.isConnected) {
    if (saved.length) hooks.failed(`Saved ${saved.join(", ")}, but the note was closed before it could be linked.`);
    return;
  }
  const insert = saved.map((name) => `![[${name}]]`).join("\n");
  view.dispatch({
    changes: saved.length ? { from: at.from, to: at.to, insert } : undefined,
    selection: saved.length ? { anchor: at.from + insert.length } : undefined,
    effects: end.of(id),
    annotations: saved.length ? Transaction.userEvent.of("input.paste") : undefined,
  });
}

/** Takes image files from a paste or drop. A dropped file of any other kind is refused, so
 *  the editor never pours a file's bytes into the note. Without `hooks`, nothing is saved. */
export function imageInsert(hooks: ImageInsertHooks | undefined, now: () => Date = () => new Date()): Extension {
  return [
    places,
    EditorView.domEventHandlers({
      paste(event, view) {
        const data = event.clipboardData;
        const files = data ? imagesToInsert(data, "paste") : [];
        if (!files.length) return false;
        event.preventDefault();
        if (!hooks || refused(view, hooks)) return true;
        const stamp = now();
        const { from, to } = view.state.selection.main;
        void saveAndLink(view, hooks, files.map((file) => ({ file, name: pastedImageName(file.type, stamp) })), { from, to });
        return true;
      },
      drop(event, view) {
        const data = event.dataTransfer;
        if (!data?.files.length) return false;
        event.preventDefault();
        if (!hooks || refused(view, hooks)) return true;
        const files = imagesToInsert(data, "drop");
        if (!files.length) {
          hooks.failed("Only PNG, JPEG, GIF and WebP images can be dropped into a note.");
          return true;
        }
        const at = view.posAtCoords({ x: event.clientX, y: event.clientY }) ?? view.state.selection.main.head;
        void saveAndLink(view, hooks, files.map((file) => ({ file, name: file.name })), { from: at, to: at });
        return true;
      },
    }),
  ];
}

/** Without this, a file dropped anywhere else replaces the app with the file. */
export function guardFileDrops(target: Window): () => void {
  const refuse = (event: DragEvent) => {
    if (event.dataTransfer && Array.from(event.dataTransfer.types).includes("Files")) event.preventDefault();
  };
  target.addEventListener("dragover", refuse);
  target.addEventListener("drop", refuse);
  return () => {
    target.removeEventListener("dragover", refuse);
    target.removeEventListener("drop", refuse);
  };
}
