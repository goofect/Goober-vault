// The Layout editor: the window itself, with its spaces a little apart. Click one for the few things
// to do with it, drag it somewhere else, add a piece, or draw lines to divide it (REQ-WRK-26).
// It stands over the workbench while open, and every change saves itself. Loaded on demand.

import { createEffect, createMemo, createSignal, For, on, onCleanup, onMount, Show, type JSX } from "solid-js";
import { host, type LayoutLine, type SavedViewSpec } from "../../host";
import { composing } from "../../ime";
import { state } from "../../state/vault";
import { fallbackSpaceId } from "../workspace/fallbackLayout";
import {
  addOnRight, aside, carve, changeSpace, cut, divide, findSpace, findSplit, isSplit, join, LEAST, LEAST_STRETCHING, EDGES, moveTo, newFloat, newItem, place, placeFrom,
  putBeside, rectOf, resized, remove, settle, slide, space, spacesOf, styleLine, toggleKeep, trade,
  type Direction, type Float, type Item, type PlacedLine, type PlacedSpace, type Rect, type Tree, type Edge, type WindowSide,
} from "./arrangeTree";
import { styleThis } from "../looks/looks";
import { openThemeEditor } from "../theme/editorOpen";
import { closeArrange, editLayoutJson, LAYOUT_EDITOR } from "./arrangeState";
import { createPlaces, PANEL_WIDTH } from "./barPlaces";
import { createArrangeSession } from "./arrangeSession";
import { dropTarget, isEmpty, SIDES } from "./dropTarget";
import { followPointer } from "./followPointer";
import { sizesBeside } from "./sizesBeside";
import { PIECES, titleOf, viewChoices, type Piece } from "./contents";
import { draw, newLines, snapped, type Drawn } from "./drawing";
import { DrawingView, refused } from "./DrawingView";
import { EditorBar } from "./EditorBar";
import { AddTray } from "./Gallery";
import { equalParts, type Cuts } from "./equalParts";
import { boundsOf, flagged, tidy, unitOf } from "./groups";
import { lineUps, shareNear, type Guide } from "./guides";
import { closest } from "./matching";
import { drawn, holds, joinedMessage, movesIn, WORDS } from "./pieceParts";
import { createPieces } from "./pieces";
import {
  BringToFrontIcon, DuplicateIcon, EvenOutIcon, FourColumnsIcon, FourRowsIcon, GridIcon, GroupIcon, ColumnsIcon, ListViewIcon, LockIcon, MoreIcon, MotionIcon, MoveIcon, StackedIcon,
  StyleIcon, SwapIcon, TrashIcon, UngroupIcon, UnlockIcon, SideBySideIcon,
} from "../icons";
import { looksOf, LooksTray } from "./LooksTray";
import { FloatPanel, LayoutOptions, LinePanel, PieceList, SpacePanel, ToolsPanel } from "./panels";
import { PickBar } from "./PickBar";
import { PickedTools } from "./PickedTools";
import { createPictures, Picture, scrollPicture } from "./Picture";
import { readMotion } from "../motion/looks";
import { MotionPanel } from "../motion/MotionPanel";
import type { Point } from "./stroke";
import "./arrange.css";

/** A line pushed this close to the end of a space removes that space. */
const REMOVE_WITHIN = 26;
/** A lifted space is no bigger than this, so that it does not hide where it could go. */
const CARD = 440;
/** How wide a space for a new piece is. */
const NEW_SPACE = 280;

type Drag =
  | ({ kind: "draw"; points: readonly Point[]; started: PlacedSpace } & Drawn)
  /** A space that is lifted. `by` is how far the card is from the place it would take. */
  | { kind: "move"; id: number; tree: Tree; at: Point; grip: Point; w: number; h: number; says: string }
  /** A piece from the gallery, on its way to a space of its own or to lie over the window. */
  | { kind: "place"; piece: Piece; id: number; tree: Tree | null; over: Rect | null; at: Point; says: string }
  | { kind: "line"; id: number; tree: Tree; gone: number | null }
  | { kind: "float"; rects: ReadonlyMap<number, Rect>; guides: readonly Guide[] };

type Open =
  | { kind: "space" | "line" | "float"; id: number; more?: boolean }
  | { kind: "move" | "motion"; id: number; more?: undefined }
  /** `sketch` is the box that was drawn for what is added. */
  | { kind: "add"; into?: number; all?: boolean; sketch?: { x: number; y: number; w: number; h: number } }
  | ({ kind: "cuts" } & Cuts)
  | { kind: "looks"; all?: boolean }
  | { kind: "several" }
  | { kind: "list" }
  | null;

/** The size of a piece over the window that has no size of its own yet. */
const NEW_PIECE = { width: 260, height: 220 };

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
  const [drawing, setDrawing] = createSignal(false);
  /** The look being tried, while the tray of looks is open, and the layout it was made from. */
  const [tried, setTried] = createSignal("");
  const [untried, setUntried] = createSignal<Tree>(space());
  const [views, setViews] = createSignal<readonly SavedViewSpec[]>([]);
  const session = createArrangeSession(size);
  let byKey = false;

  const tree = () => {
    const held = drag();
    return (held?.kind === "line" || held?.kind === "move" || held?.kind === "place" ? held.tree : null) ?? session.tree();
  };
  const placed = createMemo(() => place(settle(tree(), size().w, size().h), size().w, size().h));
  const spaces = createMemo(() => new Map(placed().spaces.map((part) => [part.space.id, part])));
  const lines = createMemo(() => new Map(placed().lines.map((line) => [line.split.id, line])));
  const alone = () => placed().spaces.length === 1;
  const blank = () => session.ready() && !session.problem() && alone() && placed().spaces[0].space.items.length === 0 && !placed().spaces[0].space.unknown && session.floats().length === 0;
  /** An empty window has nothing to move, so a line can be drawn on it at once. */
  const draws = () => drawing() || blank();
  const settled = () => settle(session.tree(), size().w, size().h);
  const titleAt = (id: number) => {
    const found = findSpace(session.tree(), id);
    return found ? titleOf(found) : "";
  };
  const openOf = (kind: "space" | "line" | "float" | "move" | "motion") => {
    const shown = open();
    return shown?.kind === kind ? shown : undefined;
  };
  const openSpace = () => { const shown = openOf("space") ?? openOf("move") ?? openOf("motion"); return shown && spaces().get(shown.id); };
  const openLine = () => { const shown = openOf("line"); return shown && lines().get(shown.id); };
  /** The space that the last line divided, as far as it went before that. */
  const openCuts = () => { const shown = open(); return shown?.kind === "cuts" ? spaces().get(shown.keeps) : undefined; };
  const across = () => { const shown = open(); return shown?.kind === "cuts" && shown.dir === "row"; };
  const openFloat = () => { const shown = openOf("float") ?? openOf("motion"); return shown && floatOf(shown.id); };
  const more = () => { const shown = open(); return shown !== null && "more" in shown && shown.more === true; };
  const adding = () => { const shown = open(); return shown?.kind === "add" ? shown : undefined; };
  const showMore = () => setOpen((shown) => shown?.kind === "motion" ? { kind: floatOf(shown.id) ? "float" : "space", id: shown.id, more: true }
    : shown && (shown.kind === "space" || shown.kind === "line" || shown.kind === "float") ? { ...shown, more: !shown.more } : shown);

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
      if (!drag() && !open() && swapFrom() === null && !held().size && !drawing()) return;
      event.preventDefault();
      event.stopPropagation();
      const dragged = drag() !== null;
      release();
      setSwapFrom(null);
      if (dragged) return;
      if (open()) shut();
      else if (held().size) pick([]);
      else setDrawing(false);
    }
  };
  // A panel or a tool that closes takes the focus with it, and the page is left holding it.
  onMount(() => {
    const loose = (event: KeyboardEvent) => { if (event.target === document.body) keys(event); };
    window.addEventListener("keydown", loose);
    onCleanup(() => window.removeEventListener("keydown", loose));
  });
  onCleanup(() => {
    release();
    // Back to where the person was. The button that opened this view is drawn again after it closes.
    queueMicrotask(() => {
      const button = document.querySelector<HTMLElement>("[data-arrange-button], [data-settings-button]");
      if (opener instanceof HTMLElement && opener.isConnected && opener !== document.body) opener.focus();
      else button?.focus();
    });
  });
  createEffect(on(() => state.vaultKey, closeArrange, { defer: true }));

  const { point, hold, cancel: release } = followPointer(() => board, () => session.canEdit(), () => setDrag(null));

  const shut = () => {
    const was = open();
    setOpen(null);
    if (!byKey || !was) return;
    const target = was.kind === "add" ? "[data-add-button]" : was.kind === "looks" ? "[data-looks-button]" : was.kind === "list" ? "[data-pieces-button]" : was.kind === "cuts" ? "[data-draw-button]" : was.kind === "several" ? ".arrange-float[data-chosen] .arrange-name" : was.kind === "line" ? `[data-line="${was.id}"]` : was.kind === "float" ? `[data-float-name="${was.id}"]` : `[data-name="${was.id}"]`;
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
    const part = findSpace(session.tree(), id);
    setOpen(part && !part.items.length && !part.unknown ? { kind: "add", into: id } : { kind: "space", id });
  };

  const targetAt = (at: Point, own: number | null) => dropTarget(at, own, place(settled(), size().w, size().h).spaces, size());
  const whereIs = (target: { beside: number | null; side: WindowSide }) => {
    const words = SIDES.find(({ side }) => side === target.side)!;
    return target.beside === null ? words.whole : `${words.beside} ${titleAt(target.beside)}`;
  };
  const moveSpace = (id: number, side: WindowSide) => {
    const said = `${titleAt(id)} is now ${whereIs({ beside: null, side })}.`;
    session.change(moveTo(settled(), id, null, side, size().w, size().h), said);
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

  /** Lifts a space and shows the window as it would be with the space put down here. */
  const startMove = (event: PointerEvent, part: PlacedSpace, tap: () => void) => {
    const { id } = part.space;
    const { w, h } = size();
    const base = settled();
    const from = point(event);
    const grip: Point = [from[0] - part.x, from[1] - part.y];
    let next = base;
    let said = "";
    hold(event, 8, (at) => {
      const target = alone() ? null : targetAt(at, id);
      let says = alone() ? "This is the only space, so there is nowhere else to put it." : "Drag it to a side of the window, or beside or onto another piece.";
      next = base;
      if (target && "side" in target) {
        next = moveTo(base, id, target.beside, target.side, w, h);
        says = `Let go to put it ${whereIs(target)}.`;
        said = `${titleAt(id)} is now ${whereIs(target)}.`;
      } else if (target) {
        const { onto } = target;
        const into = findSpace(base, onto);
        const traded = trade(base, id, onto);
        next = into && isEmpty(into) ? remove(traded, onto) : traded;
        says = into && isEmpty(into) ? "Let go to put it here." : `Let go to swap ${titleAt(id)} and ${titleAt(onto)}.`;
        said = into && isEmpty(into) ? "" : `Swapped ${titleAt(id)} and ${titleAt(onto)}.`;
      }
      setDrag({ kind: "move", id, tree: settle(next, w, h), at, grip, w: part.w, h: part.h, says });
    }, () => { if (next !== base) session.change(next, said); }, tap);
  };

  const startDraw = (event: PointerEvent, part: PlacedSpace) => {
    byKey = false;
    pick([]);
    const wasOpen = open();
    setOpen(null);
    const tap = () => {
      if (wasOpen && "id" in wasOpen && wasOpen.kind === "space" && wasOpen.id === part.space.id) return;
      choose(part.space.id);
    };
    if (swapFrom() !== null) {
      hold(event, 8, () => undefined, () => undefined, tap);
      return;
    }
    if (!draws()) {
      startMove(event, part, tap);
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
    let made: Drawn = { next: null };
    hold(event, 8, (at, next) => {
      const last = points[points.length - 1];
      const all = [...points, at];
      if (Math.hypot(at[0] - last[0], at[1] - last[1]) >= 3) points.push(at);
      made = draw(base, before, started, all, next.shiftKey);
      setDrag({ kind: "draw", points: all, started, ...made });
    }, () => {
      if (made.over) setOpen({ kind: "add", sketch: made.over });
      if (!made.next) return;
      const joined = made.rub?.joined;
      session.change(made.next, joined ? joinedMessage(joined.gone, joined.into) : made.box ? "" : "Divided. Click the empty space to choose what goes in it.");
      if (made.box) setOpen({ kind: "add", into: made.box.id, sketch: made.box });
      const [line, more] = joined ? [] : newLines(before, made.next, size().w, size().h);
      if (line && !more && !made.box && !isSplit(line.split.a) && !isSplit(line.split.b)) {
        const [a, b] = [line.split.a.id, line.split.b.id];
        const keeps = findSpace(base, a) ? a : b;
        setOpen({ kind: "cuts", keeps, made: [keeps === a ? b : a], dir: line.split.dir });
      }
    }, tap);
  };

  const closestTo = (box: { w: number; h: number }, count: number) => closest(box.w / session.scale().x, box.h / session.scale().y, [...PIECES, ...viewChoices(views())], count);
  /** Puts what was drawn in the window, or over it. */
  const layDrawn = (over: boolean) => {
    const box = adding()?.sketch;
    if (!box) return;
    if (over) {
      void session.undo();
      setOpen({ kind: "add", sketch: box });
      return;
    }
    const [cx, cy] = [box.x + box.w / 2, box.y + box.h / 2];
    const part = place(settled(), size().w, size().h).spaces.find(({ x, y, w, h }) => cx >= x && cx < x + w && cy >= y && cy < y + h);
    const made = part && !part.space.unknown && carve(settled(), part.space.id, part.w, part.h, { l: box.x - part.x, r: box.x + box.w - part.x, t: box.y - part.y, b: box.y + box.h - part.y });
    if (!made) { session.setSaid("There is no room for it in the window here."); return; }
    session.change(made.tree);
    setOpen({ kind: "add", into: made.inner, sketch: box });
  };
  /** Makes what the last line divided into equal parts, or into a grid. */
  const even = (count: number, grid = false, shown = open()) => {
    if (shown?.kind !== "cuts") return;
    const made = equalParts(settled(), size(), shown, count, grid);
    if (!made) { session.setSaid(`This space is too small to divide into ${grid ? "a grid" : count}.`); return; }
    session.change(made.tree, grid ? "Divided into a grid." : `Divided into ${count} equal parts.`);
    setOpen({ kind: "cuts", ...made.cuts });
  };

  const startLine = (event: PointerEvent, line: PlacedLine) => {
    byKey = false;
    pick([]);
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

  // Written whole, so it no longer comes from the file.
  const rewritten = (items: readonly Item[], uid: number, panel: Record<string, unknown>) =>
    items.map((item) => item.uid === uid ? { uid, panel } : item);
  /** Changes what a space or a floating piece holds. */
  const changeItems = (id: number, by: (items: readonly Item[]) => readonly Item[], said = "") => {
    if (floatOf(id)) changeFloat(id, (piece) => ({ ...piece, items: by(piece.items) }), said);
    else session.change(changeSpace(settled(), id, (part) => ({ ...part, items: by(part.items) })), said);
  };
  const contentsOf = (id: number) => ({
    rewrite: (uid: number, panel: Record<string, unknown>) => changeItems(id, (items) => rewritten(items, uid, panel)),
    takeOut: (uid: number) => changeItems(id, (items) => items.filter((item) => item.uid !== uid)),
    add: () => setOpen({ kind: "add", into: id, all: true }),
  });

  const {
    bounds, floatIds, shownIds, still, floatOf, nameOfFloat, changeFloat, held, units, pick, togglePick, meant, movable, removeFloats, movedBy, moveFloats,
    arranged, pickedPieces, tools, allLocked, allHidden, canGroup, canUngroup, pieceKey,
  // The list of pieces stays open, since these actions are used from it.
  } = createPieces(session, size, () => { if (open()?.kind !== "list") setOpen(null); });
  const rectFor = (piece: Float) => {
    const held = drag();
    return (held?.kind === "float" ? held.rects.get(piece.id) : undefined) ?? rectOf(piece.place, bounds().w, bounds().h);
  };
  const onPlan = (rect: Rect) => {
    const { x, y } = session.scale();
    return { x: rect.left * x, y: rect.top * y, w: rect.width * x, h: rect.height * y };
  };
  /** A new piece over the window, at this place or in the middle. */
  const addOver = (piece: Piece, at?: Rect) => {
    const { w, h } = bounds();
    const { width, height } = piece.size ?? NEW_PIECE;
    const middle = { width, height, left: Math.round((w - width) / 2), top: Math.round((h - height) / 2) };
    const rect = at ?? aside(middle, session.floats().map(rectFor), w, h);
    const made = newFloat([newItem(piece.panel)], placeFrom(rect, w, h, piece.size !== undefined));
    pick([made.id]);
    session.changePlan({ floats: [...session.floats(), made] }, `${piece.label} lies over the window. Drag it anywhere.`);
    setOpen({ kind: "float", id: made.id });
  };
  /** Adds a piece where it was asked for, or else where there is room for it. */
  const addPiece = (piece: Piece) => {
    const shown = open();
    const asked = shown?.kind === "add" ? shown.into : undefined;
    const empty = spacesOf(session.tree()).find(isEmpty);
    const into = asked ?? empty?.id;
    if (shown?.kind === "add" && shown.sketch && asked === undefined) {
      const { x, y } = session.scale();
      const { sketch: box } = shown;
      addOver(piece, { left: Math.round(box.x / x), top: Math.round(box.y / y), width: Math.round(box.w / x), height: Math.round(box.h / y) });
    } else if (into !== undefined) {
      changeItems(into, (items) => [...items, newItem(piece.panel)], `${piece.label} added.`);
      setOpen({ kind: floatOf(into) ? "float" : "space", id: into });
    } else if (piece.size) addOver(piece);
    else {
      const made = space([newItem(piece.panel)]);
      session.change(addOnRight(settled(), made, NEW_SPACE, size().w, size().h), `${piece.label} added on the right.`);
      setOpen({ kind: "space", id: made.id });
    }
  };
  /** Takes a piece from the gallery to where it is dropped. Words and drawings lie over the window
   *  unless they are put at a side of something. */
  const startPlace = (event: PointerEvent, piece: Piece) => {
    const made = space([newItem(piece.panel)]);
    const { w, h } = size();
    const base = settled();
    const was = open();
    byKey = false;
    let tree: Tree | null = null;
    let over: Rect | null = null;
    let onto: number | null = null;
    hold(event, 8, (at) => {
      if (open()) setOpen(null);
      const inside = at[0] >= 0 && at[1] >= 0 && at[0] <= w && at[1] <= h;
      const target = inside ? targetAt(at, null) : null;
      [tree, over, onto] = [null, null, null];
      let says = "Drop it on the window.";
      if (target && "side" in target) {
        const row = target.side === "left" || target.side === "right";
        tree = putBeside(base, made, row ? NEW_SPACE : piece.size?.height ?? 200, target.beside, target.side, w, h);
        says = `Let go to put it ${whereIs(target)}.`;
      } else if (target) {
        const into = findSpace(base, target.onto);
        if (into && !into.unknown && (isEmpty(into) || !piece.size)) {
          onto = into.id;
          says = isEmpty(into) ? "Let go to put it here." : `Let go to add it to ${titleOf(into)} as a tab.`;
        } else {
          const { x, y } = session.scale();
          const { width, height } = piece.size ?? NEW_PIECE;
          over = { left: Math.round(at[0] / x - width / 2), top: Math.round(at[1] / y - height / 2), width, height };
          says = "Let go to lay it over the window.";
        }
      }
      setDrag({ kind: "place", piece, id: onto ?? made.id, tree, over, at, says });
    }, () => {
      if (onto !== null) { const into = onto; changeItems(into, (items) => [...items, newItem(piece.panel)], `${piece.label} added.`); setOpen({ kind: "space", id: into }); }
      else if (tree) { session.change(tree, `${piece.label} added.`); setOpen({ kind: "space", id: made.id }); }
      else if (over) addOver(piece, over);
    }, () => { setOpen(was); addPiece(piece); });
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

  /** Drags the picked pieces, or pulls a side or corner of one. Nothing snaps unless Shift is held. */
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
    hold(event, 3, (at, move) => {
      const [dx, dy] = [(at[0] - from[0]) / x, (at[1] - from[1]) / y];
      let guides: readonly Guide[] = [];
      if (edge) {
        next = new Map([[id, resized(start, edge, dx, dy, w, h)]]);
      } else {
        if (!held().has(id)) pick(only ? [id] : unitOf(session.floats(), id));
        const ids = movable(only ? [id] : held());
        const others = session.floats().filter((each) => !ids.includes(each.id) && !each.place.hidden).map((each) => rectOf(each.place, w, h));
        next = movedBy(ids, dx, dy);
        const near = lineUps(boundsOf([...next.values()]), others, { w, h });
        if (move.shiftKey) next = movedBy(ids, dx + near.dx, dy + near.dy);
        guides = near.guides;
      }
      setDrag({ kind: "float", rects: next, guides });
    }, () => {
      moveFloats(next);
      if (held().size === 1) setOpen({ kind: "float", id });
    }, tap);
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
    await session.ensureFile();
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
      if (held.over) return `Let go to choose what goes here. ${closestTo(held.over, 2).map(({ label }) => label).join(" or ")} would fit.`;
      if (!held.next && !refused(held)) return "Draw a line to divide, or a box for a piece.";
      return held.next ? "Let go to divide here. Shift finds halves and thirds, and Esc leaves it." : "Too small to divide here. Scribble over a line to rub it out.";
    }
    if (held?.kind === "line") return held.gone === null
      ? "Push the line all the way over to remove a space. Hold Shift for halves, thirds and other lines."
      : `Let go to remove ${titleAt(held.gone)}.`;
    if (held?.kind === "float") return held.guides.length ? "Let go to leave it here. Hold Shift to line it up." : "Let go to leave it here.";
    if (held?.kind === "move" || held?.kind === "place") return held.says;
    const from = swapFrom();
    if (from !== null) return `Click what to swap with ${titleAt(from)}.`;
    if (session.said()) return session.said();
    if (state.readOnly) return "This folder is read-only here, so its layouts can't be changed.";
    if (blank()) return "Your window is one empty space.";
    const picked = pickedPieces().length;
    if (picked && allLocked()) return picked === 1 ? "This piece is locked. Unlock it to move or size it." : "These pieces are locked. Unlock them to move or size them.";
    if (picked > 1) return `${picked} pieces picked. Drag one to move them all.`;
    if (picked === 1) return "Drag the piece anywhere, or pull a side or corner.";
    const shown = open();
    // The actions beside what is picked say enough.
    if (shown && ["space", "line", "list", "several"].includes(shown.kind)) return "";
    if (shown?.kind === "add" && !shown.all) return "Click a piece, or drag it where you want it.";
    if (shown?.kind === "looks") return "Click one to try it. Yours now brings yours back.";
    if (shown?.kind === "move") return `Where should ${titleAt(shown.id)} go?`;
    if (drawing()) return "Draw a line to divide a space, or a box for a piece. Scribble over a line to rub it out.";
    return "Click anything to change it, or drag it somewhere else.";
  };

  const drawnLines = createMemo(() => {
    const held = drag();
    if (held?.kind !== "draw" || !held.next || held.rub) return [];
    return newLines(place(settled(), size().w, size().h), held.next, size().w, size().h);
  });
  const drawHeld = () => { const held = drag(); return held?.kind === "draw" ? held : null; };
  const guides = createMemo<Guide[]>(() => {
    const held = drag();
    if (held?.kind === "float") {
      const { x, y } = session.scale();
      return held.guides.map((each) => each.dir === "row" ? { ...each, at: each.at * x, from: each.from * y, to: each.to * y } : { ...each, at: each.at * y, from: each.from * x, to: each.to * x });
    }
    const line = held?.kind === "line" && held.gone === null ? lines().get(held.id) : held?.kind === "draw" && !held.box ? drawnLines()[0] : undefined;
    if (!line) return [];
    const { dir } = line.split;
    const near = shareNear(dir === "row" ? line.x : line.y, line.start, line.a + line.b);
    const from = dir === "row" ? line.y : line.x;
    return near ? [{ dir, at: near.at, from, to: from + line.length, label: near.label }] : [];
  });
  /** Sizes beside the line in hand, or inside the box being drawn. */
  const tags = createMemo(() => {
    const held = drag();
    const box = held?.kind === "draw" ? held.box ?? held.over : undefined;
    if (box) {
      const { x, y, w, h } = box;
      return [{ text: `${w} by ${h}`, x: x + w / 2, y: y + h / 2, shift: "-50% -50%" }];
    }
    const line = held?.kind === "line" && held.gone === null ? lines().get(held.id) : held?.kind === "draw" ? drawnLines()[0] : undefined;
    return line ? sizesBeside(line, held?.kind === "line" ? placed().spaces : [], size()) : [];
  });
  /** Nothing snaps, but a line at the very same place as the one in hand lights up. */
  const level = (line: PlacedLine) => {
    const held = drag();
    const inHand = held?.kind === "line" ? lines().get(held.id) : held?.kind === "draw" ? drawnLines()[0] : undefined;
    if (!inHand || inHand.split.id === line.split.id || inHand.split.dir !== line.split.dir) return false;
    return inHand.split.dir === "row" ? inHand.x === line.x : inHand.y === line.y;
  };

  const { panelPlace, barPlace, spaceBar, floatBar, several, severalBar, floatPanel, underBar, motionPlace } = createPlaces(size, (piece) => onPlan(rectFor(piece)), pickedPieces);
  const boxAt = (id: number) => { const piece = floatOf(id); return piece ? onPlan(rectFor(piece)) : spaces().get(id) ?? { x: 0, y: 0, w: 0, h: 0 }; };
  const openByKey = (id: number) => {
    byKey = true;
    if (session.canEdit()) choose(id);
  };

  const motionAction = (what: { id: number; items: readonly Item[] }) => movesIn(what) && {
    label: "Motion", icon: MotionIcon, tip: "Motion: how it appears and moves", pressed: openOf("motion") !== undefined,
    press: () => setOpen(openOf("motion") ? { kind: floatOf(what.id) ? "float" : "space", id: what.id } : { kind: "motion", id: what.id }),
  };

  // What the window shows, copied into the spaces here. The built-in layout names its spaces its own way.
  const { pictures, again } = createPictures(() => {
    const layout = session.editingId();
    return session.ready() && !drag() ? [...spacesOf(session.tree()), ...session.floats()].flatMap(({ id, from, items }) =>
      from && items.length ? [{ id, kinds: items.map(({ panel }) => String(panel.kind)), spaceId: layout === null ? fallbackSpaceId(from) : `${layout}:/${from.join("/")}` }] : []) : [];
  });

  // The spaces stand in the page in the order they are read, so that Tab goes the way the eye does.
  // Moving one in the page would stop it on its way to its new place, so that waits until it is there.
  const [arrived, setArrived] = createSignal(0);
  const motion = () => Number.parseFloat(getComputedStyle(document.documentElement).getPropertyValue("--motion-slow")) || 0;
  let sorted = 0;
  const order = createMemo<readonly number[]>((before) => {
    const now = [...spaces().keys()];
    const asRead = arrived() !== sorted || (drag() === null && motion() === 0);
    sorted = arrived();
    return asRead ? now : [...before.filter((id) => now.includes(id)), ...now.filter((id) => !before.includes(id))];
  }, []);
  createEffect(() => {
    spaces();
    if (drag() !== null) return;
    const later = setTimeout(() => { setArrived((count) => count + 1); pictures().forEach(scrollPicture); }, motion() + 60);
    onCleanup(() => clearTimeout(later));
  });

  const attempt = async (key: string) => {
    if (tried() === key) return;
    // Each look is made from the layout as it was, so the one being tried is taken back first.
    if (tried()) await session.undo();
    setTried(key);
    const look = looksOf(size().w, size().h).find((each) => each.key === key);
    const next = look?.make(settled());
    if (next) session.change(next, `${look!.label}. Choose Yours now to go back.`);
  };
  const toggleTray = (kind: "add" | "looks") => {
    byKey = false;
    setSwapFrom(null);
    setDrawing(false);
    pick([]);
    setTried("");
    setUntried(settled());
    setOpen(open()?.kind === kind ? null : { kind });
  };
  const back = (by: () => Promise<void>) => { setOpen(null); setTried(""); void by(); };
  const trying = () => { const shown = open(); return shown?.kind === "looks" ? shown : undefined; };
  const addTitle = () => {
    const into = adding()?.into;
    if (into === undefined) return adding()?.sketch ? "What goes here?" : "Add";
    const piece = floatOf(into);
    const part = findSpace(session.tree(), into);
    return piece ? `Add to ${nameOfFloat(piece)}` : part && !isEmpty(part) ? `Add to ${titleOf(part)}` : "What goes here?";
  };
  const emptyAsked = () => {
    const shown = open();
    const part = shown?.kind === "add" && shown.into !== undefined ? findSpace(session.tree(), shown.into) : null;
    return part && isEmpty(part) && !alone() ? part.id : null;
  };

  return (
    <section
      ref={section}
      class="arrange"
      aria-label={LAYOUT_EDITOR}
      tabIndex={-1}
      onKeyDown={keys}
    >
      <div ref={board} class="arrange-board" data-mode={draws() ? "draw" : "move"} data-drag={drag()?.kind} data-busy={adding() || trying() ? "" : undefined}>
        <Show when={session.problem()}>
          <p class="arrange-problem" role="alert">{session.problem()}</p>
        </Show>
        <Show when={session.ready() && !session.problem()}>
          <For each={order()}>
            {(id) => {
              const part = createMemo<PlacedSpace>((last) => spaces().get(id) ?? last!);
              const holding = () => part().space.items.length > 0 || part().space.unknown === true;
              const chosen = () => {
                const held = drag();
                const shown = open();
                if (held) return held.kind === "place" && held.id === id;
                return openSpace()?.space.id === id || swapFrom() === id || (shown?.kind === "add" && shown.into === id);
              };
              const going = () => {
                const held = drag();
                return held?.kind === "line" && held.gone === id;
              };
              /** Where the card is while this space is in the hand: its frame is the place it would take. */
              const lifted = () => {
                const held = drag();
                return held?.kind === "move" && held.id === id ? held : null;
              };
              const card = (): JSX.CSSProperties | undefined => {
                const held = lifted();
                return held ? {
                  width: px(held.w),
                  height: px(held.h),
                  transform: `translate(${held.at[0] - held.grip[0] - part().x}px, ${held.at[1] - held.grip[1] - part().y}px) rotate(1.5deg) scale(${Math.min(1, CARD / held.w, CARD / held.h)})`,
                  "transform-origin": `${held.grip[0]}px ${held.grip[1]}px`,
                } : undefined;
              };
              return (
                <div
                  class="arrange-space"
                  data-space={id}
                  data-full={holding() ? "" : undefined}
                  data-chosen={chosen() ? "" : undefined}
                  data-going={going() ? "" : undefined}
                  data-lifted={lifted() ? "" : undefined}
                  style={{ left: px(part().x), top: px(part().y), width: px(part().w), height: px(part().h) }}
                  onPointerDown={(event) => startDraw(event, part())}
                >
                  <div class="arrange-pane" style={card()}>
                    <Picture of={pictures().get(id)} />
                    <Show when={!blank()}>
                      <button
                        type="button"
                        class="arrange-name"
                        data-name={id}
                        data-pictured={pictures().has(id) ? "" : undefined}
                        data-narrow={part().w < 120 ? "" : undefined}
                        aria-label={`${titleOf(part().space)}, ${part().w} by ${part().h}. Press Enter to change it, or Delete to remove it.`}
                        onClick={(event) => { if (event.detail === 0) openByKey(id); }}
                        onKeyDown={(event) => {
                          if ((event.key !== "Delete" && event.key !== "Backspace") || !session.canEdit()) return;
                          event.preventDefault();
                          removeSpace(id);
                          section.focus({ preventScroll: true });
                        }}
                      >
                        <span>{holding() ? titleOf(part().space) : "Choose"}</span>
                      </button>
                    </Show>
                  </div>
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
                return (held?.kind === "line" && held.id === id) || openOf("line")?.id === id;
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
              return (
                <div
                  class="arrange-float"
                  data-float={id}
                  data-bare={piece().place.bare ? "" : undefined}
                  data-locked={still().has(id) ? "" : undefined}
                  data-chosen={held().has(id) || openFloat()?.id === id ? "" : undefined}
                  style={{ left: px(box().x), top: px(box().y), width: px(box().w), height: px(box().h) }}
                  onPointerDown={(event) => startFloat(event, id)}
                >
                  <Picture of={pictures().get(id)} />
                  <button
                    type="button"
                    class="arrange-name"
                    data-float-name={id}
                    data-pictured={pictures().has(id) ? "" : undefined}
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
                    <span><Show when={!pictures().has(id) && drawn(piece())} fallback={nameOfFloat(piece())}>{(shown) => shown()}</Show></span>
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
              <p>Drag down or across to divide the window, or press Add and pick a piece. It doesn't have to be neat.</p>
            </div>
          </Show>
          <DrawingView held={drawHeld()} lines={drawnLines()} tags={tags()} guides={guides()} />
          <Show when={adding()?.into === undefined && adding()?.sketch}>
            {(box) => <div class="arrange-slot" style={{ left: px(box().x), top: px(box().y), width: px(box().w), height: px(box().h) }} />}
          </Show>
          <Show when={(() => { const held = drag(); return held?.kind === "place" ? held : null; })()}>
            {(held) => (
              <>
                <Show when={held().over}>
                  {(rect) => {
                    const box = () => onPlan(rect());
                    return <div class="arrange-slot" style={{ left: px(box().x), top: px(box().y), width: px(box().w), height: px(box().h) }} />;
                  }}
                </Show>
                <span class="arrange-ghost" aria-hidden="true" style={{ left: px(held().at[0]), top: px(held().at[1]) }}>{held().piece.label}</span>
              </>
            )}
          </Show>

          <Show when={session.canEdit() && !drag() && openSpace()}>
            {(part) => {
              const { id } = part().space;
              const bar = () => spaceBar(part());
              const half = (dir: Direction) => cut(settled(), id, dir, (dir === "row" ? part().w : part().h) * 0.6, dir === "row" ? part().w : part().h);
              const split = (dir: Direction) => {
                session.change(half(dir), "Divided. Click the empty space to choose what goes in it.");
                const made = spacesOf(session.tree()).find(isEmpty);
                setOpen(made ? { kind: "add", into: made.id } : null);
              };
              return (
                <>
                  <Show when={open()?.kind !== "move"} fallback={
                    <PickBar label={`Move ${titleOf(part().space)}`} byKey={byKey} style={bar()} actions={SIDES.map(({ side, label, whole, icon }) => ({
                      label, icon, tip: `Put it ${whole}`, press: () => { moveSpace(id, side); setOpen({ kind: "space", id }); },
                    }))} />
                  }>
                    <PickBar label={titleOf(part().space)} byKey={byKey && !more()} style={bar()} actions={[
                      !alone() && { label: "Move", icon: MoveIcon, press: () => setOpen({ kind: "move", id }) },
                      !alone() && { label: "Swap", icon: SwapIcon, tip: "Swap with another space", press: () => { setSwapFrom(id); setOpen(null); } },
                      motionAction(part().space),
                      holds(part().space) && { label: "Look", icon: StyleIcon, tip: "Text, color and border", press: () => void styleSpaceOf(id) },
                      { label: "Remove", icon: TrashIcon, tip: "Remove this space", danger: true, press: () => removeSpace(id) },
                      { label: "More", icon: MoreIcon, pressed: more(), press: () => { byKey = true; showMore(); } },
                    ]} />
                    <Show when={!more() && !part().space.unknown && part().w >= 4 * LEAST}>
                      <button type="button" class="arrange-split" aria-label="Add a space on the right" data-tip="Add a space on the right" style={{ left: px(part().x + part().w - 24), top: px(part().y + part().h / 2) }} onPointerDown={(event) => event.stopPropagation()} onClick={() => split("row")}><SideBySideIcon aria-hidden="true" /></button>
                    </Show>
                    <Show when={!more() && !part().space.unknown && part().h >= 4 * LEAST && part().w >= 2 * LEAST}>
                      <button type="button" class="arrange-split" aria-label="Add a space below" data-tip="Add a space below" style={{ left: px(part().x + part().w / 2), top: px(part().y + part().h - 24) }} onPointerDown={(event) => event.stopPropagation()} onClick={() => split("column")}><StackedIcon aria-hidden="true" /></button>
                    </Show>
                  </Show>
                  <Show when={more()}>
                    <SpacePanel
                      space={part().space}
                      items={part().space.items}
                      byKey={byKey}
                      style={underBar(bar(), 520)}
                      {...contentsOf(id)}
                      divide={(dir, count) => parts(id, dir, count)}
                      grid={() => even(2, true, { kind: "cuts", keeps: id, made: [], dir: "row" })}
                      keepable={[
                        ...(part().w < size().w && part().w >= LEAST_STRETCHING ? ["width"] as const : []),
                        ...(part().h < size().h && part().h >= LEAST_STRETCHING ? ["height"] as const : []),
                      ]}
                      keep={(axis) => keep(id, axis)}
                      names={naming(id)}
                      float={holds(part().space) ? () => lift(id) : undefined}
                    />
                  </Show>
                </>
              );
            }}
          </Show>
          <Show when={session.canEdit() && !drag() && openFloat()}>
            {(piece) => {
              const { id } = piece();
              const bar = () => floatBar(piece());
              return (
                <>
                  <PickBar label={nameOfFloat(piece())} byKey={byKey && !more()} style={bar()} actions={[
                    motionAction(piece()),
                    holds(piece()) && { label: "Look", icon: StyleIcon, tip: "Text, color and border", press: () => void styleSpaceOf(id) },
                    !movesIn(piece()) && floatIds().at(-1) !== id && { label: "To front", icon: BringToFrontIcon, tip: "Bring to the front", press: () => raise(id) },
                    { label: "Duplicate", icon: DuplicateIcon, press: () => { pick([id]); tools.duplicate(); } },
                    { label: "Remove", icon: TrashIcon, tip: "Remove this piece", danger: true, press: () => removeFloats([id]) },
                    { label: "More", icon: MoreIcon, pressed: more(), press: () => { byKey = true; showMore(); } },
                  ]} />
                  <Show when={more()}>
                    <FloatPanel
                      title={nameOfFloat(piece())}
                      items={piece().items}
                      bare={piece().place.bare ?? false}
                      rect={rectFor(piece())}
                      locked={still().has(id)}
                      setRect={(edge, value) => {
                        const { w, h } = bounds();
                        const rect = rectFor(piece());
                        const next = edge === "left" ? { ...rect, left: clamp(value, 0, w - rect.width) }
                          : edge === "top" ? { ...rect, top: clamp(value, 0, h - rect.height) }
                          : edge === "width" ? resized(rect, "e", value - rect.width, 0, w, h)
                          : resized(rect, "s", 0, value - rect.height, w, h);
                        moveFloats(new Map([[id, next]]));
                      }}
                      byKey={byKey}
                      style={floatPanel(piece())}
                      {...contentsOf(id)}
                      frame={(bare) => changeFloat(id, (each) => ({ ...each, place: { ...each.place, bare } }))}
                      names={naming(id)}
                      putBack={!still().has(id) && under(piece()) ? () => putBack(id) : undefined}
                    >
                      <PickedTools units={1} canGroup={false} canUngroup={canUngroup()} locked={allLocked()} hidden={allHidden()} {...tools} />
                    </FloatPanel>
                  </Show>
                </>
              );
            }}
          </Show>
          <Show when={session.canEdit() && !drag() && openOf("motion") && (openSpace()?.space ?? openFloat())}>
            {(what) => (
              <Show when={movesIn(what())}>
                {(item) => (
                  <MotionPanel
                    motion={readMotion(item().panel.motion)}
                    words={WORDS.has(String(item().panel.kind))}
                    change={(motion) => {
                      const { motion: _before, ...panel } = item().panel;
                      contentsOf(what().id).rewrite(item().uid, motion ? { ...panel, motion } : panel);
                    }}
                    again={() => again(what().id)}
                    byKey={byKey}
                    style={motionPlace(boxAt(what().id))}
                  />
                )}
              </Show>
            )}
          </Show>
          <Show when={session.canEdit() && !drag() && held().size > 1 && (!open() || open()?.kind === "several") && several().length > 1}>
            <PickBar label={`${held().size} pieces`} byKey={false} style={severalBar()} actions={[
              canGroup() && { label: "Group", icon: GroupIcon, press: tools.group },
              !canGroup() && canUngroup() && { label: "Ungroup", icon: UngroupIcon, press: tools.ungroup },
              { label: "Duplicate", icon: DuplicateIcon, press: tools.duplicate },
              { label: allLocked() ? "Unlock" : "Lock", icon: allLocked() ? UnlockIcon : LockIcon, press: tools.lock },
              { label: "Remove", icon: TrashIcon, danger: true, press: tools.remove },
              { label: "More", icon: MoreIcon, pressed: open()?.kind === "several", press: () => setOpen(open()?.kind === "several" ? null : { kind: "several" }) },
            ]} />
            <Show when={open()?.kind === "several"}>
              <ToolsPanel byKey={byKey} style={underBar(severalBar(), 300)}>
                <PickedTools units={units().length} canGroup={canGroup()} canUngroup={canUngroup()} locked={allLocked()} hidden={allHidden()} {...tools} />
              </ToolsPanel>
            </Show>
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
              style={panelPlace(size().w / 2 - PANEL_WIDTH / 2, size().h - 320, 300)}
            />
          </Show>
          <Show when={session.canEdit() && !drag() && openCuts()}>
            {(part) => (
              <PickBar label="Equal parts" byKey={false} style={spaceBar(part())} actions={[
                { label: "Halves", icon: across() ? SideBySideIcon : StackedIcon, tip: "Divide into 2 equal parts", press: () => even(2) },
                { label: "Thirds", icon: across() ? ColumnsIcon : ListViewIcon, tip: "Divide into 3 equal parts", press: () => even(3) },
                { label: "Quarters", icon: across() ? FourColumnsIcon : FourRowsIcon, tip: "Divide into 4 equal parts", press: () => even(4) },
                { label: "Grid", icon: GridIcon, tip: "Divide both ways, into a grid", press: () => even(2, true) },
              ]} />
            )}
          </Show>
          <Show when={session.canEdit() && !drag() && openLine()}>
            {(line) => {
              const { id } = line().split;
              const bar = () => line().split.dir === "row"
                ? barPlace(line().x, line().y + line().length / 2 - 28)
                : barPlace(line().x + line().length / 2, line().y + 14);
              return (
                <>
                  <PickBar label="This line" byKey={byKey && !more()} style={bar()} actions={[
                    { label: "Even out", icon: EvenOutIcon, tip: "Even out both sides", press: () => evenOut(id) },
                    { label: "Look", icon: StyleIcon, tip: "Thickness, style and color", pressed: more(), press: () => { byKey = true; showMore(); } },
                    { label: "Rub out", icon: TrashIcon, danger: true, press: () => rubOut(id) },
                  ]} />
                  <Show when={more()}>
                    <LinePanel
                      byKey={byKey}
                      style={underBar(bar(), 420)}
                      line={line().split.line ?? {}}
                      preview={(change) => setLineInHand({ id, change })}
                      change={(change) => changeLine(id, change)}
                    />
                  </Show>
                </>
              );
            }}
          </Show>
        </Show>
      </div>

      <Show when={!drag() && adding()}>
        {(shown) => (
          <AddTray
            title={addTitle()}
            views={views()}
            all={shown().all ?? false}
            showAll={(all) => setOpen({ ...shown(), all })}
            sketch={shown().sketch && { closest: closestTo(shown().sketch!, 6), over: shown().into === undefined, lay: layDrawn }}
            above={shown().sketch !== undefined && shown().sketch!.y + shown().sketch!.h / 2 > size().h / 2}
            add={addPiece}
            hold={startPlace}
            remove={emptyAsked() === null ? undefined : () => removeSpace(emptyAsked()!)}
          />
        )}
      </Show>
      <Show when={trying()}>
        {(shown) => (
          <LooksTray
            tree={untried()}
            w={size().w}
            h={size().h}
            looks={session.canEdit() ? looksOf(size().w, size().h) : []}
            tried={tried()}
            attempt={(key) => void attempt(key)}
            all={shown().all ?? false}
            showAll={(all) => setOpen({ kind: "looks", all })}
            layouts={session.layouts()}
            editingId={session.editingId()}
            readOnly={state.readOnly}
            goTo={(id) => { if (id !== session.editingId()) void session.goTo(id).then(() => { setTried(""); setUntried(settled()); }); }}
            add={() => { setOpen(null); void session.add(); }}
          >
            <LayoutOptions
              name={session.editingId() === null ? null : session.nameOf(session.editingId())}
              readOnly={!session.canEdit()}
              rename={(name) => void session.rename(name)}
              duplicate={() => { setOpen(null); void session.duplicate(); }}
              startEmpty={() => { setOpen(null); session.changePlan({ tree: space(), floats: [] }, "The window is one empty space again. Undo brings everything back."); }}
              editJson={() => void session.flush().then(() => editLayoutJson(session.editingId()))}
              editTheme={() => void session.flush().then(() => { closeArrange(); openThemeEditor(); })}
              remove={() => { setOpen(null); void session.removeLayout(); }}
            />
          </LooksTray>
        )}
      </Show>

      <EditorBar
        hint={hint()}
        quiet={adding() !== undefined || trying() !== undefined || openOf("motion") !== undefined}
        bringBack={session.deleted() ? () => void session.bringBack() : undefined}
        canEdit={session.canEdit()}
        tray={adding() ? "add" : trying() ? "looks" : null}
        toggleTray={toggleTray}
        drawing={draws()}
        draw={() => { setOpen(null); setSwapFrom(null); pick([]); setDrawing(!drawing()); }}
        list={floatIds().length > 0 ? { open: open()?.kind === "list", toggle: () => { setSwapFrom(null); setOpen(open()?.kind === "list" ? null : { kind: "list" }); } } : undefined}
        undo={session.canUndo() ? () => back(session.undo) : undefined}
        redo={session.canRedo() ? () => back(session.redo) : undefined}
        putBack={session.canPutBack() ? () => back(session.putBack) : undefined}
      />
    </section>
  );
}
