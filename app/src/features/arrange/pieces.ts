// The pieces that lie over the window (REQ-WRK-43, REQ-WRK-48, REQ-WRK-49): which are picked, and what
// is done with those. Their places are in pixels of the workbench. The plan shows them at its own scale.

import { createMemo, createSignal, type Accessor } from "solid-js";
import type { ArrangeSession } from "./arrangeSession";
import { rectOf, type Float, type Rect } from "./arrangeTree";
import { labelOf } from "./contents";
import { align, boundsOf, copied, copies, flagged, group, heldStill, placed as putAt, reorder, setCopied, spaceOut, tidy, ungroup, unitOf, unitsOf, type Align, type Order } from "./groups";

const clamp = (value: number, low: number, high: number) => Math.max(low, Math.min(high, value));

/** `closePanel` closes what is open over the window before something changes under it. */
export function createPieces(session: ArrangeSession, size: Accessor<{ w: number; h: number }>, closePanel: () => void) {
  const [picked, setPicked] = createSignal<ReadonlySet<number>>(new Set());
  const bounds = () => ({ w: size().w / session.scale().x, h: size().h / session.scale().y });
  const floatIds = createMemo(() => session.floats().map((piece) => piece.id));
  /** The pieces the plan draws. A hidden one is found in the list of pieces. */
  const shownIds = createMemo(() => session.floats().filter((piece) => !piece.place.hidden).map((piece) => piece.id));
  const still = createMemo(() => heldStill(session.floats()));
  const floatOf = (id: number) => session.floats().find((piece) => piece.id === id);
  const nameOfFloat = (piece: Float) => piece.items.length ? piece.items.map(labelOf).join(" + ") : "Empty piece";
  const changeFloat = (id: number, by: (piece: Float) => Float, said = "", later = false) =>
    session.changePlan({ floats: session.floats().map((piece) => piece.id === id ? by(piece) : piece) }, said, later);
  /** What is picked and still there. Undo and a change of layout leave numbers that name nothing. */
  const held = createMemo(() => new Set(session.floats().filter((piece) => picked().has(piece.id)).map((piece) => piece.id)));
  const units = createMemo(() => unitsOf(session.floats(), held()));
  /** What was said about the last change is over once something else is picked. */
  const pick = (ids: Iterable<number>) => { session.setSaid(""); setPicked(new Set(ids)); };
  /** Adds a piece and its group to what is picked, or takes them out. */
  const togglePick = (id: number) => {
    const unit = unitOf(session.floats(), id);
    const next = new Set(held());
    const had = next.has(id);
    for (const each of unit) { if (had) next.delete(each); else next.add(each); }
    pick(next);
  };
  /** The pieces an action on `id` is about: all that is picked if it is one of them, or else its group. */
  const meant = (id: number) => held().has(id) ? [...held()] : unitOf(session.floats(), id);
  /** Which of these can be moved, sized or removed: not the locked ones, nor any that is not shown. */
  const movable = (ids: Iterable<number>) => [...ids].filter((id) => !still().has(id) && floatOf(id)?.place.hidden !== true);
  const removeFloats = (ids: readonly number[]) => {
    const gone = session.floats().filter((piece) => ids.includes(piece.id) && !still().has(piece.id));
    if (!gone.length) {
      if (ids.some((id) => still().has(id))) session.setSaid("It is locked. Unlock it first.");
      return;
    }
    closePanel();
    session.changePlan(
      { floats: tidy(session.floats().filter((piece) => !gone.includes(piece))) },
      gone.length === 1 ? `${nameOfFloat(gone[0])} removed.` : `${gone.length} pieces removed.`,
    );
  };
  /** Moves pieces together by so much, none of them past a side. */
  const movedBy = (ids: readonly number[], dx: number, dy: number) => {
    const { w, h } = bounds();
    const rects = ids.map((id) => rectOf(floatOf(id)!.place, w, h));
    const box = boundsOf(rects);
    const [x, y] = [clamp(dx, -box.left, w - box.left - box.width), clamp(dy, -box.top, h - box.top - box.height)];
    return new Map(ids.map((id, at) => [id, { ...rects[at], left: rects[at].left + x, top: rects[at].top + y }]));
  };
  const moveFloats = (rects: ReadonlyMap<number, Rect>, later = false) =>
    session.changePlan({ floats: putAt(session.floats(), rects, bounds()) }, "", later);
  const arranged = (floats: Float[], said = "") => {
    closePanel();
    session.changePlan({ floats }, said);
  };
  const addCopies = (source: readonly Float[]) => {
    if (!source.length || !session.canEdit()) return;
    const made = copies(session.floats(), source, bounds());
    pick(made.map((piece) => piece.id));
    arranged([...session.floats(), ...made], made.length === 1 ? "A copy lies over it." : `${made.length} copies.`);
  };
  const pickedPieces = () => session.floats().filter((piece) => held().has(piece.id));
  const tools = {
    align: (how: Align) => arranged(align(session.floats(), new Set(movable(held())), bounds(), how)),
    spaceOut: (along: "across" | "down") => arranged(spaceOut(session.floats(), new Set(movable(held())), bounds(), along)),
    lock: () => arranged(flagged(session.floats(), held(), "locked", !allLocked()), allLocked() ? "Unlocked." : "Locked. It stays where it is."),
    hide: () => arranged(flagged(session.floats(), held(), "hidden", !allHidden()), allHidden() ? "Shown." : "Hidden. The list of pieces brings it back."),
    group: () => arranged(group(session.floats(), held()), "Grouped. They move as one."),
    ungroup: () => arranged(ungroup(session.floats(), held()), "Ungrouped."),
    order: (to: Order) => arranged(reorder(session.floats(), held(), to)),
    duplicate: () => addCopies(pickedPieces()),
    remove: () => removeFloats([...held()]),
  };
  const allLocked = () => pickedPieces().every((piece) => piece.place.locked === true);
  const allHidden = () => pickedPieces().every((piece) => piece.place.hidden === true);
  const canGroup = () => units().length > 1;
  const canUngroup = () => pickedPieces().some((piece) => piece.place.group !== undefined);
  /** The keys for pieces: true where one was used. */
  const pieceKey = (event: KeyboardEvent) => {
    if (!session.canEdit()) return false;
    const mod = event.metaKey || event.ctrlKey;
    const key = event.key.toLowerCase();
    const any = held().size > 0;
    if (mod && key === "a" && shownIds().length) { closePanel(); pick(shownIds()); }
    else if (mod && event.shiftKey && key === "l" && any) tools.lock();
    else if (mod && event.shiftKey && key === "h" && any) tools.hide();
    else if (mod && key === "v" && copied().length) addCopies(copied());
    else if (mod && key === "c" && any) setCopied(pickedPieces());
    else if (mod && key === "x" && any) { setCopied(pickedPieces()); tools.remove(); }
    else if (mod && key === "d" && any) tools.duplicate();
    else if (mod && key === "g" && event.shiftKey && canUngroup()) tools.ungroup();
    else if (mod && key === "g" && canGroup()) tools.group();
    else if (event.key === "]" && any) tools.order(mod ? "forward" : "front");
    else if (event.key === "[" && any) tools.order(mod ? "backward" : "back");
    else return false;
    return true;
  };
  return {
    bounds, floatIds, shownIds, still, floatOf, nameOfFloat, changeFloat, held, units, pick, togglePick, meant, movable, removeFloats, movedBy, moveFloats,
    arranged, pickedPieces, tools, allLocked, allHidden, canGroup, canUngroup, pieceKey,
  };
}
