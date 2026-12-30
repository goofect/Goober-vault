// Arrange: the window as a plan. Draw lines to divide it, click a space to fill it (REQ-WRK-26).
// It stands in for the workbench while open, and every change saves itself. Loaded on demand.

import { createEffect, createMemo, createSignal, For, on, onCleanup, onMount, Show } from "solid-js";
import { host, type LayoutLine, type LayoutOrnament, type SavedViewSpec } from "../../host";
import { composing } from "../../ime";
import { state } from "../../state/vault";
import { LinePiece, OrnamentPiece, PicturePiece } from "../workspace/Pieces";
import {
  aside, changeSpace, divide, findSpace, findSplit, isSplit, join, LEAST, LEAST_STRETCHING, EDGES, newFloat, newItem, place, placeFrom, rectOf, resized, remove, settle, slide, space, styleLine, toggleKeep, trade,
  type Direction, type Float, type Item, type PlacedLine, type PlacedSpace, type Rect, type Space, type Tree, type Edge,
} from "./arrangeTree";
import { styleThis } from "../looks/looks";
import { openThemeEditor } from "../theme/editorOpen";
import { closeArrange, editLayoutJson } from "./arrangeState";
import { createArrangeSession } from "./arrangeSession";
import { labelOf, titleOf, type Choice } from "./contents";
import { draw, newLines, snapped, type Drawn } from "./drawing";
import { align, boundsOf, copied, copies, flagged, group, heldStill, placed as putAt, reorder, setCopied, spaceOut, tidy, ungroup, unitOf, unitsOf, type Align, type Order } from "./groups";
import { CheckIcon, FloatIcon, LockIcon, PiecesIcon, PlusIcon, RedoIcon, StartOverIcon, UndoIcon } from "../icons";
import { IconButton } from "../icons/IconButton";
import { FloatPanel, LayoutMenu, LinePanel, PieceList, SpacePanel } from "./panels";
import { PickedTools } from "./PickedTools";
import type { Point } from "./stroke";
import "./arrange.css";

const PANEL_WIDTH = 300;
/** A line pushed this close to the end of a space removes that space. */
const REMOVE_WITHIN = 26;

type Drag =
  | ({ kind: "draw"; points: readonly Point[] } & Drawn)
  | { kind: "swap"; id: number; to: number | null; x: number; y: number }
  | { kind: "line"; id: number; tree: Tree; gone: number | null }
  | { kind: "float"; rects: ReadonlyMap<number, Rect> };

type Open = { kind: "space"; id: number } | { kind: "line"; id: number } | { kind: "float"; id: number } | { kind: "layout" } | { kind: "list" } | null;

/** A piece that is new, before anything has moved it, in pixels of the workbench. */
const NEW_PIECE = { width: 240, height: 160 };

const clamp = (value: number, low: number, high: number) => Math.max(low, Math.min(high, value));
const px = (value: number) => `${value}px`;

export function Arrange() {
  let section!: HTMLElement;
  let board!: HTMLDivElement;
  const opener = document.activeElement;
  const [size, setSize] = createSignal({ w: 0, h: 0 });
  const [drag, setDrag] = createSignal<Drag | null>(null);
  const [open, setOpen] = createSignal<Open>(null);
  const [swapFrom, setSwapFrom] = createSignal<number | null>(null);
  // Start over takes a second press, since it takes everything off the window at once.
  const [startingOver, setStartingOver] = createSignal(false);
  let disarm: ReturnType<typeof setTimeout> | undefined;
  onCleanup(() => clearTimeout(disarm));
  const startOver = () => {
    setOpen(null);
    clearTimeout(disarm);
    if (!startingOver()) {
      setStartingOver(true);
      disarm = setTimeout(() => setStartingOver(false), 6000);
      return;
    }
    setStartingOver(false);
    session.changePlan({ tree: space(), floats: [] }, "The window is one empty space again.");
  };
  const [picked, setPicked] = createSignal<ReadonlySet<number>>(new Set());
  const [views, setViews] = createSignal<readonly SavedViewSpec[]>([]);
  const session = createArrangeSession(size);
  let byKey = false;
  let release: (() => void) | undefined;

  const tree = () => {
    const held = drag();
    return held?.kind === "line" ? held.tree : session.tree();
  };
  const placed = createMemo(() => place(settle(tree(), size().w, size().h), size().w, size().h));
  const spaces = createMemo(() => new Map(placed().spaces.map((part) => [part.space.id, part])));
  const lines = createMemo(() => new Map(placed().lines.map((line) => [line.split.id, line])));
  const alone = () => placed().spaces.length === 1;
  const blank = () => session.ready() && !session.problem() && alone() && placed().spaces[0].space.items.length === 0 && !placed().spaces[0].space.unknown && session.floats().length === 0;
  const settled = () => settle(session.tree(), size().w, size().h);
  const titleAt = (id: number) => {
    const found = findSpace(session.tree(), id);
    return found ? titleOf(found) : "";
  };
  const spaceOf = (choice: Open) => choice?.kind === "space" ? spaces().get(choice.id) : undefined;
  const lineOf = (choice: Open) => choice?.kind === "line" ? lines().get(choice.id) : undefined;

  onMount(() => {
    const measure = () => {
      const w = Math.round(board.clientWidth);
      const h = Math.round(board.clientHeight);
      if (w > 0 && h > 0 && (w !== size().w || h !== size().h)) setSize({ w, h });
    };
    const observer = new ResizeObserver(measure);
    observer.observe(board);
    measure();
    onCleanup(() => observer.disconnect());
    section.focus({ preventScroll: true });
    void host.savedViewsList().then((registry) => setViews(registry.views)).catch(() => undefined);
  });
  /** The arrange keys: heard on the view, and on the page while nothing in it has focus. */
  const keys = (event: KeyboardEvent) => {
    if (composing(event)) return;
    const typing = (event.target instanceof HTMLInputElement && event.target.type !== "checkbox") || event.target instanceof HTMLTextAreaElement || event.target instanceof HTMLSelectElement;
    if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "z" && !typing) {
      event.preventDefault();
      event.stopPropagation();
      setOpen(null);
      void (event.shiftKey ? session.redo() : session.undo());
    } else if (!typing && !drag() && pieceKey(event)) {
      event.preventDefault();
      event.stopPropagation();
    } else if (event.key === "Escape") {
      if (!drag() && !open() && swapFrom() === null && !held().size) return;
      event.preventDefault();
      event.stopPropagation();
      release?.();
      setSwapFrom(null);
      if (open()) shut();
      else pick([]);
    }
  };
  // A panel or a tool that closes takes the focus with it, and the page is left holding it.
  onMount(() => {
    const loose = (event: KeyboardEvent) => { if (event.target === document.body) keys(event); };
    window.addEventListener("keydown", loose);
    onCleanup(() => window.removeEventListener("keydown", loose));
  });
  onCleanup(() => {
    release?.();
    // Back to where the person was. The button that opened this view is drawn again after it closes.
    queueMicrotask(() => {
      const button = document.querySelector<HTMLElement>("[data-arrange-button], [data-settings-button]");
      if (opener instanceof HTMLElement && opener.isConnected && opener !== document.body) opener.focus();
      else button?.focus();
    });
  });
  createEffect(on(() => state.vaultKey, closeArrange, { defer: true }));

  const point = (event: PointerEvent): Point => {
    const box = board.getBoundingClientRect();
    return [event.clientX - box.left, event.clientY - box.top];
  };

  /** Follows the pointer until it lets go. */
  const hold = (event: PointerEvent, least: number, move: (at: Point, event: PointerEvent) => void, drop: () => void, tap: () => void) => {
    if (event.button !== 0 || !session.canEdit()) return;
    event.stopPropagation();
    release?.();
    const from = point(event);
    let moved = false;
    const onMove = (next: PointerEvent) => {
      const at = point(next);
      if (!moved && Math.hypot(at[0] - from[0], at[1] - from[1]) < least) return;
      moved = true;
      move(at, next);
    };
    const end = () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", cancel);
      release = undefined;
    };
    const onUp = () => {
      end();
      if (moved) drop();
      else tap();
      setDrag(null);
    };
    const cancel = () => {
      end();
      setDrag(null);
    };
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", cancel);
    release = cancel;
  };

  const shut = () => {
    const was = open();
    setOpen(null);
    if (!byKey || !was) return;
    const target = was.kind === "layout" ? "[data-layout-current]" : was.kind === "list" ? "[data-pieces-button]" : was.kind === "line" ? `[data-line="${was.id}"]` : was.kind === "float" ? `[data-float-name="${was.id}"]` : `[data-name="${was.id}"]`;
    queueMicrotask(() => (section.querySelector<HTMLElement>(target) ?? section).focus({ preventScroll: true }));
  };

  const swap = (first: number, second: number) => {
    const said = `Swapped ${titleAt(first)} and ${titleAt(second)}.`;
    setSwapFrom(null);
    session.change(trade(settled(), first, second), said);
  };
  const choose = (id: number) => {
    const from = swapFrom();
    if (from !== null) {
      if (from === id) setSwapFrom(null);
      else swap(from, id);
      return;
    }
    session.setSaid("");
    setOpen({ kind: "space", id });
  };
  const removeSpace = (id: number) => {
    const said = `${titleAt(id)} removed.`;
    setOpen(null);
    if (alone()) session.change(space(), said);
    else session.change(remove(settled(), id), said);
  };
  const rubOut = (id: number) => {
    const joined = join(settled(), id);
    setOpen(null);
    if (!joined) {
      session.setSaid("There is more than one space on both sides. Rub out one of the smaller lines first.");
      return;
    }
    session.change(joined.tree, joinedMessage(joined.gone, joined.into));
  };

  const startDraw = (event: PointerEvent, part: PlacedSpace) => {
    byKey = false;
    setPicked(new Set<number>());
    const wasOpen = open();
    setOpen(null);
    const onName = event.target instanceof Element && event.target.closest("[data-name]") !== null;
    const tap = () => {
      if (wasOpen?.kind === "space" && wasOpen.id === part.space.id) return;
      choose(part.space.id);
    };
    if (swapFrom() !== null) {
      hold(event, 8, () => undefined, () => undefined, tap);
      return;
    }
    if (onName && !alone() && (part.space.items.length > 0 || part.space.unknown)) {
      let to: number | null = null;
      hold(event, 8, (at) => {
        const over = placed().spaces.find(({ x, y, w, h }) => at[0] >= x && at[0] < x + w && at[1] >= y && at[1] < y + h);
        to = over && over.space.id !== part.space.id ? over.space.id : null;
        setDrag({ kind: "swap", id: part.space.id, to, x: at[0], y: at[1] });
      }, () => {
        if (to !== null) swap(part.space.id, to);
      }, tap);
      return;
    }
    if (part.space.unknown) {
      hold(event, 8, () => undefined, () => undefined, tap);
      return;
    }
    const base = settled();
    const before = place(base, size().w, size().h);
    const started = before.spaces.find((candidate) => candidate.space.id === part.space.id) ?? part;
    const points: Point[] = [point(event)];
    let drawn: Drawn = { next: null };
    hold(event, 8, (at, next) => {
      const last = points[points.length - 1];
      const all = [...points, at];
      if (Math.hypot(at[0] - last[0], at[1] - last[1]) >= 3) points.push(at);
      drawn = draw(base, before, started, all, next.shiftKey);
      setDrag({ kind: "draw", points: all, ...drawn });
    }, () => {
      if (!drawn.next) return;
      const joined = drawn.rub?.joined;
      session.change(drawn.next, joined ? joinedMessage(joined.gone, joined.into) : drawn.box ? "" : "Divided. Click a space to choose what goes in it.");
      if (drawn.box) setOpen({ kind: "space", id: drawn.box.id });
    }, tap);
  };

  const startLine = (event: PointerEvent, line: PlacedLine) => {
    byKey = false;
    setPicked(new Set<number>());
    setOpen(null);
    const base = settled();
    const node = findSplit(base, line.split.id);
    if (!node) return;
    const row = node.dir === "row";
    const from = point(event);
    let next: Tree = base;
    let gone: number | null = null;
    hold(event, 2, (at, move) => {
      let to = node.sa + (row ? at[0] - from[0] : at[1] - from[1]);
      if (move.shiftKey) {
        const others = placed().lines.filter((other) => other.split.id !== node.id);
        to = snapped(line.start + to, line.start, node.sa + node.sb, node.dir, others) - line.start;
      }
      gone = !isSplit(node.a) && to < REMOVE_WITHIN ? node.a.id
        : !isSplit(node.b) && to > node.sa + node.sb - REMOVE_WITHIN ? node.b.id : null;
      next = slide(base, node.id, to);
      setDrag({ kind: "line", id: node.id, tree: next, gone });
    }, () => {
      if (gone !== null) session.change(remove(base, gone), `${titleAt(gone)} removed.`);
      else session.change(next);
    }, () => setOpen({ kind: "line", id: node.id }));
  };

  const lineKey = (event: KeyboardEvent, line: PlacedLine) => {
    const row = line.split.dir === "row";
    if (event.key === "Enter" || event.key === " ") {
      event.preventDefault();
      byKey = true;
      if (session.canEdit()) setOpen({ kind: "line", id: line.split.id });
    } else if (event.key === "Delete" || event.key === "Backspace") {
      event.preventDefault();
      if (session.canEdit()) rubOut(line.split.id);
      section.focus({ preventScroll: true });
    } else {
      const by = row ? { ArrowLeft: -1, ArrowRight: 1 }[event.key] : { ArrowUp: -1, ArrowDown: 1 }[event.key];
      if (by === undefined) return;
      event.preventDefault();
      session.change(slide(settled(), line.split.id, line.a + by * (event.shiftKey ? 20 : 1)), "", true);
    }
  };

  const toggled = (items: readonly Item[], choice: Choice, held: number | null) =>
    held === null ? [...items, newItem(choice.panel)] : items.filter((item) => item.uid !== held);
  // Written whole, so it no longer comes from the file.
  const rewritten = (items: readonly Item[], uid: number, panel: Record<string, unknown>) =>
    items.map((item) => item.uid === uid ? { uid, panel } : item);
  const toggle = (id: number, choice: Choice, held: number | null) =>
    session.change(changeSpace(settled(), id, (part) => ({ ...part, items: toggled(part.items, choice, held) })));
  const rewrite = (id: number, uid: number, panel: Record<string, unknown>) =>
    session.change(changeSpace(settled(), id, (part) => ({ ...part, items: rewritten(part.items, uid, panel) })));

  // Floating pieces are kept in pixels of the workbench. The plan shows them at its own scale.
  const bounds = () => ({ w: size().w / session.scale().x, h: size().h / session.scale().y });
  const floatIds = createMemo(() => session.floats().map((piece) => piece.id));
  /** The pieces the plan draws. A hidden one is found in the list of pieces. */
  const shownIds = createMemo(() => session.floats().filter((piece) => !piece.place.hidden).map((piece) => piece.id));
  const still = createMemo(() => heldStill(session.floats()));
  const floatOf = (id: number) => session.floats().find((piece) => piece.id === id);
  const rectFor = (piece: Float) => {
    const held = drag();
    return (held?.kind === "float" ? held.rects.get(piece.id) : undefined) ?? rectOf(piece.place, bounds().w, bounds().h);
  };
  const onPlan = (rect: Rect) => {
    const { x, y } = session.scale();
    return { x: rect.left * x, y: rect.top * y, w: rect.width * x, h: rect.height * y };
  };
  const nameOfFloat = (piece: Float) => piece.items.length ? piece.items.map(labelOf).join(" + ") : "Empty piece";
  /** A piece that is only a picture, a line or a shape shows as itself. */
  const drawn = (piece: Float) => {
    const [item, more] = piece.items;
    if (!item || more) return null;
    const { kind, image, fit, line, ornament, color } = item.panel;
    if (kind === "line") return <LinePiece line={line as LayoutLine | undefined} />;
    if (kind === "ornament") return <OrnamentPiece ornament={ornament as LayoutOrnament} color={color as string | undefined} />;
    if (kind === "picture" && image) return <PicturePiece image={String(image)} cover={fit === "cover"} />;
    return null;
  };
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
  /** Closes what is open over the window, but leaves the list of pieces, which these actions are used from. */
  const closePanel = () => { if (open()?.kind !== "list") setOpen(null); };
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
  const addFloat = () => {
    const { w, h } = bounds();
    const middle = { ...NEW_PIECE, left: Math.round((w - NEW_PIECE.width) / 2), top: Math.round((h - NEW_PIECE.height) / 2) };
    const piece = newFloat([], placeFrom(aside(middle, session.floats().map(rectFor), w, h), w, h, false));
    pick([piece.id]);
    session.changePlan({ floats: [...session.floats(), piece] });
    byKey = false;
    if (session.canEdit()) setOpen({ kind: "float", id: piece.id });
  };
  /** Lifts what a space holds over the window, where the space was. Its neighbour takes the room. */
  const lift = (id: number) => {
    const part = spaces().get(id);
    if (!part || part.space.unknown) return;
    const { x, y } = session.scale();
    const { w, h } = bounds();
    // A little smaller than the space was, so that it shows as lying over what takes the room.
    const rect = { left: part.x / x + 12, top: part.y / y + 12, width: part.w / x - 24, height: part.h / y - 24 };
    const piece = newFloat(part.space.items, placeFrom(rect, w, h, false));
    const rest = alone() ? space() : remove(settled(), id);
    pick([piece.id]);
    setOpen({ kind: "float", id: piece.id });
    session.changePlan({ tree: rest, floats: [...session.floats(), piece] }, `${titleOf(part.space)} now floats. Drag it anywhere.`);
  };
  /** The space under the middle of a piece, if it can take what the piece holds. */
  const under = (piece: Float) => {
    const box = onPlan(rectFor(piece));
    const [cx, cy] = [box.x + box.w / 2, box.y + box.h / 2];
    const found = placed().spaces.find(({ x, y, w, h }) => cx >= x && cx < x + w && cy >= y && cy < y + h);
    return found && !found.space.unknown ? found.space : null;
  };
  const putBack = (id: number) => {
    const piece = floatOf(id);
    const into = piece && under(piece);
    if (!piece || !into) return;
    setOpen(null);
    session.changePlan({
      tree: changeSpace(settled(), into.id, (part) => ({ ...part, items: [...part.items, ...piece.items] })),
      floats: tidy(session.floats().filter((each) => each.id !== id)),
    }, `${nameOfFloat(piece)} is back in the window.`);
  };
  const raise = (id: number) => {
    const piece = floatOf(id);
    if (piece) session.changePlan({ floats: [...session.floats().filter((each) => each.id !== id), piece] });
  };

  /** Drags the picked pieces, or pulls a side or corner of one. Nothing snaps. */
  const startFloat = (event: PointerEvent, id: number, edge?: Edge) => {
    byKey = false;
    const piece = floatOf(id);
    if (!piece) return;
    const wasOpen = open();
    setOpen(null);
    const { w, h } = bounds();
    const start = rectOf(piece.place, w, h);
    const from = point(event);
    const { x, y } = session.scale();
    const adding = event.shiftKey || event.metaKey || event.ctrlKey;
    const only = event.altKey;
    let next: ReadonlyMap<number, Rect> = new Map([[id, start]]);
    const tap = () => {
      if (adding && !edge) { togglePick(id); return; }
      const unit = only ? [id] : unitOf(session.floats(), id);
      pick(unit);
      if (unit.length === 1 && !(wasOpen?.kind === "float" && wasOpen.id === id)) setOpen({ kind: "float", id });
    };
    // A locked piece can be picked and opened, but a drag does not take it anywhere.
    if (still().has(id)) return hold(event, Infinity, () => {}, () => {}, tap);
    hold(event, 3, (at) => {
      const [dx, dy] = [(at[0] - from[0]) / x, (at[1] - from[1]) / y];
      if (edge) {
        next = new Map([[id, resized(start, edge, dx, dy, w, h)]]);
      } else {
        if (!held().has(id)) pick(only ? [id] : unitOf(session.floats(), id));
        next = movedBy(movable(only ? [id] : held()), dx, dy);
      }
      setDrag({ kind: "float", rects: next });
    }, () => moveFloats(next), tap);
  };
  const floatKey = (event: KeyboardEvent, id: number) => {
    if (!floatOf(id) || !session.canEdit()) return;
    if (event.key === "Delete" || event.key === "Backspace") {
      event.preventDefault();
      removeFloats(meant(id));
      section.focus({ preventScroll: true });
      return;
    }
    const by = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] }[event.key];
    if (!by) return;
    event.preventDefault();
    if (still().has(id)) { session.setSaid("It is locked. Unlock it first."); return; }
    const step = event.shiftKey ? 20 : 1;
    if (event.altKey) {
      const { w, h } = bounds();
      const rect = rectOf(floatOf(id)!.place, w, h);
      moveFloats(new Map([[id, resized(rect, "se", by[0] * step, by[1] * step, w, h)]]), true);
    } else moveFloats(movedBy(movable(meant(id)), by[0] * step, by[1] * step), true);
  };
  const keep = (id: number, axis: "width" | "height") => {
    const part = spaces().get(id);
    if (part) session.change(toggleKeep(settled(), id, axis, axis === "width" ? part.w : part.h));
  };
  const parts = (id: number, dir: Direction, count: number) => {
    const part = spaces().get(id);
    const length = part ? (dir === "row" ? part.w : part.h) : 0;
    setOpen(null);
    if (length < count * LEAST) session.setSaid(`This space is too small to divide into ${count} that way.`);
    else session.change(divide(settled(), id, dir, count, length), `Divided into ${count} equal parts. Drag a line to change that.`);
  };
  /** A line as it is while its thickness or color is dragged. */
  const [lineInHand, setLineInHand] = createSignal<{ id: number; change: Partial<LayoutLine> } | null>(null);
  const lineLook = (line: PlacedLine): LayoutLine => {
    const held = lineInHand();
    return { ...line.split.line, ...(held?.id === line.split.id ? held.change : {}) };
  };
  const changeLine = (id: number, change: Partial<LayoutLine>) => {
    setLineInHand(null);
    session.change(styleLine(settled(), id, change));
  };
  const naming = (id: number) => {
    if (session.editingId() === null) return undefined;
    const from = () => (findSpace(session.tree(), id) ?? floatOf(id))?.from;
    return {
      held: session.namesAt(from()),
      set: (names: string[]) => void session.setNames(from, names),
      refuse: session.setSaid,
    };
  };
  /** The look is seen on the space itself, so this goes back to the window. */
  const styleSpaceOf = async (id: number) => {
    setOpen(null);
    await session.flush();
    const from = (findSpace(session.tree(), id) ?? floatOf(id))?.from;
    const layout = session.editingId();
    if (!from || layout === null || session.problem()) return;
    closeArrange();
    styleThis({ kind: "space", layout, id: `${layout}:/${from.join("/")}` });
  };
  const evenOut = (id: number) => {
    const base = settled();
    const node = findSplit(base, id);
    if (node) session.change(slide(base, id, (node.sa + node.sb) / 2), "Evened out.");
  };

  const hint = () => {
    const held = drag();
    if (held?.kind === "draw") {
      if (held.rub) return held.rub.joined ? "Let go to rub out this line." : "There is more than one space on both sides. Rub out one of the smaller lines first.";
      if (held.box) return "Let go to make this space.";
      return held.next ? "Let go to divide here. Hold Shift for halves, thirds and other lines." : "Too small to divide here. Scribble over a line to rub it out.";
    }
    if (held?.kind === "line") return held.gone === null
      ? "Push the line all the way over to remove a space. Hold Shift for halves, thirds and other lines."
      : `Let go to remove ${titleAt(held.gone)}.`;
    if (held?.kind === "float") return "Let go to leave it here.";
    if (held?.kind === "swap") return held.to === null
      ? "Drop it on another space to swap them."
      : `Let go to swap ${titleAt(held.id)} and ${titleAt(held.to)}.`;
    const from = swapFrom();
    if (from !== null) return `Click the space to swap with ${titleAt(from)}.`;
    if (session.said()) return session.said();
    if (state.readOnly) return "This folder is read-only here, so its layouts can't be changed.";
    if (blank()) return "Your window is one empty space.";
    const picked = pickedPieces().length;
    if (picked && allLocked()) return picked === 1 ? "This piece is locked. Unlock it to move or size it." : "These pieces are locked. Unlock them to move or size them.";
    if (picked > 1) return `${picked} pieces picked. Drag one to move them all, or use the buttons above. Escape lets them go.`;
    if (picked === 1 || open()?.kind === "float") return "Drag the piece anywhere, or pull a side or corner. Arrow keys move it, and with Alt they size it.";
    return placed().spaces.some(({ space: part }) => part.items.length === 0 && !part.unknown)
      ? "Click a space to fill it. An empty one is left out when you are done."
      : "Draw a line, a corner or a box. Scribble over a line to rub it out. Drag a name onto another space to swap them.";
  };

  const drawnLines = createMemo(() => {
    const held = drag();
    if (held?.kind !== "draw" || !held.next || held.rub) return [];
    return newLines(place(settled(), size().w, size().h), held.next, size().w, size().h);
  });
  /** Sizes beside the line in hand, or inside the box being drawn. */
  const tags = createMemo(() => {
    const held = drag();
    if (held?.kind === "draw" && held.box) {
      const { x, y, w, h } = held.box;
      return [{ text: `${w} by ${h}`, x: x + w / 2, y: y + h / 2, shift: "-50% -50%" }];
    }
    const line = held?.kind === "line" && held.gone === null ? lines().get(held.id) : held?.kind === "draw" ? drawnLines()[0] : undefined;
    if (!line) return [];
    const row = line.split.dir === "row";
    const middle = line.length / 2;
    const beside = (offset: number) => placed().spaces.find(({ x, y, w, h }) => {
      const [px_, py] = row ? [line.x + offset, line.y + middle] : [line.x + middle, line.y + offset];
      return px_ >= x && px_ < x + w && py >= y && py < y + h;
    });
    const near = held?.kind === "line" ? (row ? beside(-1)?.w : beside(-1)?.h) ?? line.a : line.a;
    const far = held?.kind === "line" ? (row ? beside(1)?.w : beside(1)?.h) ?? line.b : line.b;
    const text = (value: number) => `${value} (${Math.round(100 * value / (row ? size().w : size().h))}%)`;
    return row
      ? [{ text: text(near), x: line.x - 12, y: line.y + middle, shift: "-100% -50%" }, { text: text(far), x: line.x + 12, y: line.y + middle, shift: "0 -50%" }]
      : [{ text: text(near), x: line.x + middle, y: line.y - 10, shift: "-50% -100%" }, { text: text(far), x: line.x + middle, y: line.y + 10, shift: "-50% 0" }];
  });
  /** Nothing snaps, but a line at the very same place as the one in hand lights up. */
  const level = (line: PlacedLine) => {
    const held = drag();
    const inHand = held?.kind === "line" ? lines().get(held.id) : held?.kind === "draw" ? drawnLines()[0] : undefined;
    if (!inHand || inHand.split.id === line.split.id || inHand.split.dir !== line.split.dir) return false;
    return inHand.split.dir === "row" ? inHand.x === line.x : inHand.y === line.y;
  };

  const nameSize = (part: PlacedSpace) => {
    if (part.space.items.length === 0) return 15;
    const title = titleOf(part.space);
    const longest = Math.max(4, ...title.split(" ").map((word) => word.length));
    return Math.round(clamp(Math.min((part.w - 40) / (longest * 0.62), (part.h - 20) / (title.split(" + ").length * 1.6), title.length > 14 ? 34 : 48), 13, 48));
  };
  const panelPlace = (x: number, y: number, height: number) => {
    const top = clamp(y, 8, Math.max(8, size().h - height - 8));
    return { left: px(clamp(x, 8, Math.max(8, size().w - PANEL_WIDTH - 8))), top: px(top), "max-height": px(size().h - top - 8) };
  };
  const openByKey = (id: number) => {
    byKey = true;
    if (session.canEdit()) choose(id);
  };

  return (
    <section
      ref={section}
      class="arrange"
      aria-label="Arrange the layout"
      tabIndex={-1}
      onKeyDown={keys}
    >
      <header class="arrange-bar">
        <div class="arrange-names" role="group" aria-label="Layouts">
          <Show when={session.editingId() === null}>
            <button type="button" aria-pressed="true" data-layout-current>Fallback</button>
          </Show>
          <For each={session.layouts()}>
            {(layout) => {
              const isCurrent = () => layout.spec.id === session.editingId();
              return (
                <button
                  type="button"
                  aria-pressed={isCurrent()}
                  aria-haspopup={isCurrent() ? "dialog" : undefined}
                  aria-expanded={isCurrent() ? open()?.kind === "layout" : undefined}
                  data-layout-current={isCurrent() ? "" : undefined}
                  title={isCurrent() ? "Name, duplicate, delete" : undefined}
                  onClick={(event) => {
                    byKey = event.detail === 0;
                    setSwapFrom(null);
                    if (!isCurrent()) {
                      setOpen(null);
                      void session.goTo(layout.spec.id);
                    } else setOpen(open()?.kind === "layout" ? null : { kind: "layout" });
                  }}
                >
                  {layout.spec.name || layout.spec.id}
                </button>
              );
            }}
          </For>
          <IconButton label="New layout" icon={PlusIcon} disabled={state.readOnly} press={() => { setOpen(null); void session.add(); }} />
        </div>
        {/* In the bar, where they cover no piece. Their place is kept while there is a piece to pick,
            so that in a narrow window, where it is a row of its own, picking one does not move the plan. */}
        <Show when={floatIds().length > 0 && session.canEdit()}>
          <div class="arrange-picked">
            <Show when={held().size > 0}>
              <PickedTools units={units().length} canGroup={canGroup()} canUngroup={canUngroup()} locked={allLocked()} hidden={allHidden()} {...tools} />
            </Show>
          </div>
        </Show>
        <div class="arrange-main">
          <Show when={floatIds().length > 0}>
            <IconButton
              label="List of pieces"
              icon={PiecesIcon}
              data-pieces-button=""
              pressed={open()?.kind === "list"}
              press={() => { setSwapFrom(null); setOpen(open()?.kind === "list" ? null : { kind: "list" }); }}
            />
          </Show>
          <IconButton label="Float a piece" icon={FloatIcon} disabled={!session.canEdit()} press={() => { setSwapFrom(null); setOpen(null); addFloat(); }} />
          <IconButton label="Undo" icon={UndoIcon} disabled={!session.canUndo()} press={() => { setOpen(null); void session.undo(); }} />
          <IconButton label="Redo" icon={RedoIcon} disabled={!session.canRedo()} press={() => { setOpen(null); void session.redo(); }} />
          <IconButton
            label="Start over"
            icon={StartOverIcon}
            disabled={!session.canEdit() || blank()}
            press={startOver}
          />
          <IconButton label="Done" icon={CheckIcon} class="arrange-done" press={closeArrange} />
        </div>
      </header>

      <div ref={board} class="arrange-board" data-drawing={drag()?.kind === "draw" ? "" : undefined}>
        <Show when={session.problem()}>
          <p class="arrange-problem" role="alert">{session.problem()}</p>
        </Show>
        <Show when={session.ready() && !session.problem()}>
          <For each={[...spaces().keys()]}>
            {(id) => {
              const part = createMemo<PlacedSpace>((last) => spaces().get(id) ?? last!);
              const holding = () => part().space.items.length > 0 || part().space.unknown === true;
              const chosen = () => {
                const held = drag();
                const shown = open();
                return (shown?.kind === "space" && shown.id === id) || swapFrom() === id || (held?.kind === "swap" && (held.id === id || held.to === id));
              };
              const going = () => {
                const held = drag();
                return held?.kind === "line" && held.gone === id;
              };
              return (
                <div
                  class="arrange-space"
                  data-space={id}
                  data-full={holding() ? "" : undefined}
                  data-chosen={chosen() ? "" : undefined}
                  data-going={going() ? "" : undefined}
                  style={{ left: px(part().x), top: px(part().y), width: px(part().w), height: px(part().h) }}
                  onPointerDown={(event) => startDraw(event, part())}
                >
                  <Show when={!blank()}>
                    <button
                      type="button"
                      class="arrange-name"
                      data-name={id}
                      style={{ "font-size": px(nameSize(part())) }}
                      aria-label={`${titleOf(part().space)}, ${part().w} by ${part().h}. Press Enter to change it, or Delete to remove it.`}
                      onClick={(event) => { if (event.detail === 0) openByKey(id); }}
                      onKeyDown={(event) => {
                        if ((event.key !== "Delete" && event.key !== "Backspace") || !session.canEdit()) return;
                        event.preventDefault();
                        removeSpace(id);
                        section.focus({ preventScroll: true });
                      }}
                    >
                      {holding() ? titleOf(part().space) : "Choose"}
                    </button>
                  </Show>
                </div>
              );
            }}
          </For>
          <For each={[...lines().keys()]}>
            {(id) => {
              const line = createMemo<PlacedLine>((last) => lines().get(id) ?? last!);
              const row = () => line().split.dir === "row";
              const nameOfSide = (side: Tree): string => isSplit(side) ? nameOfSide(side.a) : titleOf(side);
              const rubbing = () => {
                const held = drag();
                return held?.kind === "draw" && held.rub?.line === id;
              };
              const inHand = () => {
                const held = drag();
                const shown = open();
                return (held?.kind === "line" && held.id === id) || (shown?.kind === "line" && shown.id === id);
              };
              return (
                <div
                  class="arrange-line"
                  data-line={id}
                  data-dir={line().split.dir}
                  data-held={inHand() ? "" : undefined}
                  data-level={level(line()) ? "" : undefined}
                  data-rub={rubbing() ? "" : undefined}
                  data-styled={Object.keys(lineLook(line())).length ? "" : undefined}
                  role="separator"
                  tabIndex={0}
                  aria-orientation={row() ? "vertical" : "horizontal"}
                  aria-valuemin={0}
                  aria-valuemax={line().a + line().b}
                  aria-valuenow={line().a}
                  aria-label={`Line between ${nameOfSide(line().split.a)} and ${nameOfSide(line().split.b)}. Arrow keys move it, Enter shows what you can do, Delete rubs it out.`}
                  style={{
                    left: px(line().x),
                    top: px(line().y),
                    height: row() ? px(line().length) : undefined,
                    width: row() ? undefined : px(line().length),
                    "--line-width": lineLook(line()).width === undefined ? undefined : px(lineLook(line()).width!),
                    "--line-style": lineLook(line()).style,
                    "--line-color": lineLook(line()).color,
                  }}
                  onPointerDown={(event) => startLine(event, line())}
                  onKeyDown={(event) => lineKey(event, line())}
                />
              );
            }}
          </For>
          <For each={shownIds()}>
            {(id) => {
              const piece = createMemo<Float>((last) => floatOf(id) ?? last!);
              const box = () => onPlan(rectFor(piece()));
              const chosen = () => {
                const shown = open();
                return held().has(id) || (shown?.kind === "float" && shown.id === id);
              };
              return (
                <div
                  class="arrange-float"
                  data-float={id}
                  data-bare={piece().place.bare ? "" : undefined}
                  data-locked={still().has(id) ? "" : undefined}
                  data-chosen={chosen() ? "" : undefined}
                  style={{ left: px(box().x), top: px(box().y), width: px(box().w), height: px(box().h) }}
                  onPointerDown={(event) => startFloat(event, id)}
                >
                  <button
                    type="button"
                    class="arrange-name"
                    data-float-name={id}
                    aria-label={`${nameOfFloat(piece())}, floating, ${piece().place.width} by ${piece().place.height}. Press Enter to change it, arrow keys to move it, or Delete to remove it.`}
                    onClick={(event) => {
                      if (event.detail !== 0 || !session.canEdit()) return;
                      byKey = true;
                      if (event.shiftKey) { setOpen(null); togglePick(id); return; }
                      const unit = event.altKey ? [id] : unitOf(session.floats(), id);
                      pick(unit);
                      setOpen(unit.length === 1 ? { kind: "float", id } : null);
                    }}
                    onKeyDown={(event) => floatKey(event, id)}
                  >
                    <Show when={drawn(piece())} fallback={nameOfFloat(piece())}>{(shown) => shown()}</Show>
                  </button>
                  <Show when={!still().has(id)} fallback={<span class="arrange-lock" aria-hidden="true"><LockIcon class="icon" /></span>}>
                    <For each={EDGES}>{(edge) => <span class="arrange-edge" data-edge={edge} aria-hidden="true" onPointerDown={(event) => startFloat(event, id, edge)} />}</For>
                    <span class="arrange-corner" aria-hidden="true" onPointerDown={(event) => startFloat(event, id, "se")} />
                  </Show>
                </div>
              );
            }}
          </For>
          <Show when={blank() && !drag() && !open()}>
            <div class="arrange-first">
              <h2>Draw a line to start</h2>
              <p>Drag down or across to divide the window, or draw a box where you want a space. It doesn't have to be neat. Then click a space to choose what goes there.</p>
            </div>
          </Show>
          <For each={drawnLines()}>
            {(line) => (
              <div
                class="arrange-new"
                data-dir={line.split.dir}
                style={line.split.dir === "row"
                  ? { left: px(line.x), top: px(line.y), height: px(line.length) }
                  : { left: px(line.x), top: px(line.y), width: px(line.length) }}
              />
            )}
          </For>
          <Show when={(() => { const held = drag(); return held?.kind === "draw" ? held : null; })()}>
            {(held) => (
              <>
                <Show when={held().box}>
                  {(box) => <div class="arrange-box" style={{ left: px(box().x), top: px(box().y), width: px(box().w), height: px(box().h) }} />}
                </Show>
                <svg class="arrange-ink" aria-hidden="true">
                  <polyline points={held().points.map(([x, y]) => `${Math.round(x)},${Math.round(y)}`).join(" ")} />
                </svg>
              </>
            )}
          </Show>
          <For each={tags()}>
            {(tag) => <span class="arrange-tag" aria-hidden="true" style={{ left: px(tag.x), top: px(tag.y), translate: tag.shift }}>{tag.text}</span>}
          </For>
          <Show when={(() => { const held = drag(); return held?.kind === "swap" ? held : null; })()}>
            {(held) => <span class="arrange-ghost" aria-hidden="true" style={{ left: px(held().x), top: px(held().y) }}>{titleAt(held().id)}</span>}
          </Show>

          <Show when={spaceOf(open())}>
            {(part) => (
              <SpacePanel
                space={part().space}
                views={views()}
                alone={alone()}
                byKey={byKey}
                style={panelPlace(part().x + part().w / 2 - PANEL_WIDTH / 2, part().y + part().h / 2 - 230, 460)}
                toggle={(choice, held) => toggle(part().space.id, choice, held)}
                rewrite={(uid, panel) => rewrite(part().space.id, uid, panel)}
                divide={(dir, count) => parts(part().space.id, dir, count)}
                keepable={[
                  ...(part().w < size().w && part().w >= LEAST_STRETCHING ? ["width"] as const : []),
                  ...(part().h < size().h && part().h >= LEAST_STRETCHING ? ["height"] as const : []),
                ]}
                keep={(axis) => keep(part().space.id, axis)}
                look={session.editingId() !== null && part().space.items.length > 0 ? () => void styleSpaceOf(part().space.id) : undefined}
                names={naming(part().space.id)}
                float={part().space.items.length > 0 && !part().space.unknown ? () => lift(part().space.id) : undefined}
                swap={() => { setSwapFrom(part().space.id); setOpen(null); }}
                remove={() => removeSpace(part().space.id)}
              />
            )}
          </Show>
          <Show when={(() => { const shown = open(); return shown?.kind === "float" ? floatOf(shown.id) : undefined; })()} keyed={false}>
            {(piece) => {
              const box = () => onPlan(rectFor(piece()));
              return (
                <FloatPanel
                  title={nameOfFloat(piece())}
                  items={piece().items}
                  views={views()}
                  bare={piece().place.bare ?? false}
                  rect={rectFor(piece())}
                  locked={still().has(piece().id)}
                  setRect={(edge, value) => {
                    const { w, h } = bounds();
                    const rect = rectFor(piece());
                    const next = edge === "left" ? { ...rect, left: clamp(value, 0, w - rect.width) }
                      : edge === "top" ? { ...rect, top: clamp(value, 0, h - rect.height) }
                      : edge === "width" ? resized(rect, "e", value - rect.width, 0, w, h)
                      : resized(rect, "s", 0, value - rect.height, w, h);
                    moveFloats(new Map([[piece().id, next]]));
                  }}
                  byKey={byKey}
                  style={panelPlace(box().x + box().w + 12 + PANEL_WIDTH > size().w ? box().x - PANEL_WIDTH - 12 : box().x + box().w + 12, box().y, 720)}
                  toggle={(choice, held) => changeFloat(piece().id, (each) => ({ ...each, items: toggled(each.items, choice, held) }))}
                  rewrite={(uid, panel) => changeFloat(piece().id, (each) => ({ ...each, items: rewritten(each.items, uid, panel) }))}
                  frame={(bare) => changeFloat(piece().id, (each) => ({ ...each, place: { ...each.place, bare } }))}
                  look={session.editingId() !== null && piece().items.length > 0 ? () => void styleSpaceOf(piece().id) : undefined}
                  names={naming(piece().id)}
                  putBack={!still().has(piece().id) && under(piece()) ? () => putBack(piece().id) : undefined}
                  raise={floatIds().at(-1) !== piece().id ? () => raise(piece().id) : undefined}
                  remove={() => removeFloats([piece().id])}
                />
              );
            }}
          </Show>
          <Show when={open()?.kind === "list"}>
            <PieceList
              pieces={[...floatIds()].reverse()}
              name={(id) => { const piece = floatOf(id); return piece ? nameOfFloat(piece) : ""; }}
              picked={(id) => held().has(id)}
              locked={(id) => floatOf(id)?.place.locked === true}
              hidden={(id) => floatOf(id)?.place.hidden === true}
              pick={(id, adding) => { if (adding) togglePick(id); else pick(unitOf(session.floats(), id)); }}
              lock={(id) => arranged(flagged(session.floats(), new Set([id]), "locked", !floatOf(id)?.place.locked))}
              hide={(id) => arranged(flagged(session.floats(), new Set([id]), "hidden", !floatOf(id)?.place.hidden))}
              canEdit={session.canEdit()}
              byKey={byKey}
              style={panelPlace(size().w - PANEL_WIDTH - 8, 8, 460)}
            />
          </Show>
          <Show when={lineOf(open())}>
            {(line) => (
              <LinePanel
                byKey={byKey}
                style={line().split.dir === "row"
                  ? panelPlace(line().x + 14, line().y + line().length / 2 - 130, 420)
                  : panelPlace(line().x + line().length / 2 - PANEL_WIDTH / 2, line().y + 14, 420)}
                close={shut}
                line={line().split.line ?? {}}
                preview={(change) => setLineInHand({ id: line().split.id, change })}
                change={(change) => changeLine(line().split.id, change)}
                evenOut={() => evenOut(line().split.id)}
                rubOut={() => rubOut(line().split.id)}
              />
            )}
          </Show>
        </Show>
        <Show when={open()?.kind === "layout" && session.editingId() !== null}>
          <LayoutMenu
            name={session.nameOf(session.editingId())}
            byKey={byKey}
            style={panelPlace(8, 8, 200)}
            readOnly={state.readOnly}
            close={shut}
            rename={(name) => void session.rename(name)}
            duplicate={() => { setOpen(null); void session.duplicate(); }}
            editJson={() => void session.flush().then(() => editLayoutJson(session.editingId()))}
            editTheme={() => void session.flush().then(() => { closeArrange(); openThemeEditor(); })}
            remove={() => { setOpen(null); void session.removeLayout(); }}
          />
        </Show>
      </div>
      <p class="arrange-hint">
        <span role="status">{startingOver() ? "Press Start over again to remove every space, side and floating piece." : hint()}</span>
        <Show when={session.deleted()}>
          <button type="button" class="link-button" onClick={() => void session.bringBack()}>Bring it back</button>
        </Show>
      </p>
    </section>
  );
}

function joinedMessage(gone: Space, into: Space): string {
  if (gone.items.length === 0 || into.items.length === 0) return "Rubbed out.";
  return `${gone.items.map(labelOf).join(" + ")} joined ${titleOf(into)} as ${gone.items.length === 1 ? "a tab" : "tabs"}.`;
}
