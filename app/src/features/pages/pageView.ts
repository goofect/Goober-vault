// Shows one page of a note at a time (REQ-WRK-60). The rest of the text stays in the
// document, hidden and out of reach of typing: the file is edited as the one text it is.
// Where the pages are comes from the core's parse, and is mapped through edits until the
// next one arrives.

import { type ChangeSpec, EditorSelection, EditorState, type Extension, RangeSetBuilder, StateEffect, StateField, type Text, Transaction } from "@codemirror/state";
import { Decoration, type DecorationSet, EditorView, WidgetType } from "@codemirror/view";
import type { LivePage } from "../../host";
import { fromDisk } from "../editor/extensions";
import { fromSession } from "../editor/session";

/** The pages the core found, in editor coordinates. */
export const setPages = StateEffect.define<LivePage[]>();
/** The page to show by name, or null for the whole note. */
export const showPage = StateEffect.define<string | null>();
/** The pages offered here: those a folder opens. Null offers every page. */
export const offerPages = StateEffect.define<readonly string[] | null>();

export interface PageState {
  pages: readonly LivePage[];
  /** Undefined until a page is chosen; null shows the whole note. */
  wanted: string | null | undefined;
  /** Where the shown page was, so that a renamed one stays shown. */
  index: number;
  only: readonly string[] | null;
}

const same = (a: string, b: string) => a.toLowerCase() === b.toLowerCase();

/** The pages a tab bar offers, in the note's order. */
export function offered(state: PageState): LivePage[] {
  const { pages, only } = state;
  if (!only?.length) return [...pages];
  const found = pages.filter((page) => only.some((name) => same(name, page.name)));
  // A folder whose pages are all gone shows the note's.
  return found.length ? found : [...pages];
}

/** The page on screen, or null for the whole note. */
export function shownPage(state: PageState): LivePage | null {
  if (!state.pages.length || state.wanted === null) return null;
  const tabs = offered(state);
  const named = state.wanted === undefined ? undefined : state.pages.find((page) => same(page.name, state.wanted!));
  if (named) return named;
  if (state.wanted === undefined) return tabs[0]!;
  const near = state.pages[Math.min(state.index, state.pages.length - 1)]!;
  return tabs.includes(near) ? near : tabs[0]!;
}

interface Span { from: number; to: number }

/** The stretches of text a person can reach while one page shows: what is above the first
 *  page line, and the page's own lines. Both ends are places the cursor may be. */
export function reachable(state: PageState, length: number): Span[] | null {
  const page = shownPage(state);
  if (!page) return null;
  const first = state.pages[0]!.from;
  const spans: Span[] = [];
  if (first > 0) spans.push({ from: 0, to: first - 1 });
  // The last line break before the next page line stays, so that line keeps to itself.
  spans.push({ from: page.body, to: page.to < length ? page.to - 1 : length });
  return spans.filter((span) => span.from <= span.to);
}

/** Text that shows nothing: blank lines, and the front matter at the top. */
const blank = (text: string) => !text.replace(/^---\n[\s\S]*?\n(?:---|\.\.\.)[ \t]*(?:\n|$)/, "").trim();

const within = (spans: readonly Span[], at: number) => spans.some((span) => at >= span.from && at <= span.to);

/** The nearest place the cursor may be. */
function nearest(spans: readonly Span[], at: number): number {
  let best = at;
  let distance = Infinity;
  for (const span of spans) {
    const to = Math.min(Math.max(at, span.from), span.to);
    if (Math.abs(to - at) < distance) [best, distance] = [to, Math.abs(to - at)];
  }
  return best;
}

/** The page holding a position, its page line included. */
const pageAt = (pages: readonly LivePage[], at: number): LivePage | undefined =>
  pages.filter((page) => at >= page.from).at(-1);

class Divider extends WidgetType {
  constructor(readonly name: string) { super(); }
  eq(other: Divider) { return other.name === this.name; }
  toDOM() {
    const node = document.createElement("div");
    node.className = "page-divider";
    node.setAttribute("role", "separator");
    node.textContent = this.name;
    return node;
  }
}

/** What is not drawn: the other pages, and for the whole note each page line, which is
 *  drawn as a rule with the page's name. */
function decorations(state: PageState, doc: Text): DecorationSet {
  const builder = new RangeSetBuilder<Decoration>();
  const spans = reachable(state, doc.length);
  if (!spans) {
    for (const page of state.pages) {
      const line = doc.lineAt(page.from);
      builder.add(line.from, line.to, Decoration.replace({ block: true, widget: new Divider(page.name) }));
    }
    return builder.finish();
  }
  const page = shownPage(state)!;
  const first = state.pages[0]!.from;
  const hide = (from: number, to: number, widget?: WidgetType) => {
    if (to < from) return;
    builder.add(doc.lineAt(from).from, doc.lineAt(to).to, Decoration.replace({ block: true, widget }));
  };
  // From the first page line to the shown page's own, then from the next page line on. A
  // rule marks where the text shown on every page ends.
  hide(first, page.body > page.from && page.body <= doc.length ? page.body - 1 : page.from,
    blank(doc.sliceString(0, first)) ? undefined : new Divider(""));
  if (page.to < doc.length) hide(page.to, doc.length);
  return builder.finish();
}

interface Value { pages: PageState; drawn: DecorationSet }

/** Positions that no longer fit the text are dropped until the core reads it again. */
const fits = (pages: readonly LivePage[], length: number) =>
  pages.every((page) => page.from <= page.body && page.body <= page.to && page.to <= length);

export const pageField = StateField.define<Value>({
  create: (state) => {
    const pages: PageState = { pages: [], wanted: undefined, index: 0, only: null };
    return { pages, drawn: decorations(pages, state.doc) };
  },
  update(value, tr) {
    let { pages, wanted, index, only } = value.pages;
    // A new text from disk has its own pages: the old places mean nothing in it.
    if (tr.docChanged) {
      pages = tr.annotation(fromDisk)
        ? []
        : pages.map((page) => ({
          name: page.name,
          from: tr.changes.mapPos(page.from, 1),
          body: tr.changes.mapPos(page.body, -1),
          to: tr.changes.mapPos(page.to, 1),
        })).map((page) => ({ ...page, body: Math.max(page.from, page.body), to: Math.max(page.from, page.body, page.to) }));
    }
    let parsed = false;
    for (const effect of tr.effects) {
      if (effect.is(setPages) && fits(effect.value, tr.state.doc.length)) {
        pages = effect.value;
        parsed = true;
      } else if (effect.is(showPage)) {
        wanted = effect.value;
      } else if (effect.is(offerPages)) {
        only = effect.value;
        // Coming from another folder starts at its first page.
        wanted = undefined;
      }
    }
    let next: PageState = { pages, wanted, index, only };
    const shown = shownPage(next);
    // A jump to a line (a search hit, the outline) opens the page the line is on. The
    // first parse does the same for a jump made before it.
    const jumped = tr.selection && !tr.isUserEvent("select") && !tr.isUserEvent("input") && !tr.isUserEvent("delete");
    const first = parsed && wanted === undefined && !value.pages.pages.length;
    if (shown && (jumped || first) && !tr.effects.some((effect) => effect.is(showPage))) {
      const head = tr.state.selection.main.head;
      const spans = reachable(next, tr.state.doc.length)!;
      if (head > 0 && !within(spans, head)) {
        const holding = pageAt(pages, head);
        if (holding) next = { ...next, wanted: holding.name, only: offered(next).includes(holding) ? only : null };
      }
    }
    const now = shownPage(next);
    if (now && parsed) next = { ...next, wanted: now.name, index: pages.indexOf(now) };
    else if (now) next = { ...next, index: Math.max(0, pages.indexOf(now)) };
    const unchanged = !tr.docChanged && next.pages === value.pages.pages && next.wanted === value.pages.wanted && next.only === value.pages.only;
    return unchanged ? value : { pages: next, drawn: decorations(next, tr.state.doc) };
  },
  provide: (field) => [
    EditorView.decorations.from(field, (value) => value.drawn),
    EditorView.atomicRanges.of((view) => view.state.field(field).drawn),
  ],
});

/** Keeps typing, deleting and the cursor inside what is on screen. */
const keepToPage = EditorState.transactionFilter.of((tr) => {
  // What another pane, the disk or the core wrote is applied as it is.
  if (tr.annotation(fromSession) || tr.annotation(fromDisk)) return tr;
  const userMade = tr.isUserEvent("input") || tr.isUserEvent("delete") || tr.isUserEvent("select") || tr.isUserEvent("move");
  const value = tr.startState.field(pageField, false);
  if (!value || !userMade) return tr;
  const spans = reachable(value.pages, tr.startState.doc.length);
  if (!spans) return tr;

  if (tr.docChanged) {
    let outside = false;
    tr.changes.iterChanges((from, to) => {
      if (!spans.some((span) => from >= span.from && to <= span.to)) outside = true;
    });
    if (!outside) return tr;
    // Only the parts on screen change; what was typed goes with the first of them.
    const changes: ChangeSpec[] = [];
    tr.changes.iterChanges((from, to, _fromB, _toB, inserted) => {
      let placed = false;
      for (const span of spans) {
        const start = Math.max(from, span.from);
        const end = Math.min(to, span.to);
        if (start > end || (start === end && from !== to)) continue;
        changes.push({ from: start, to: end, insert: placed ? "" : inserted });
        placed = true;
      }
    });
    return [{ changes, effects: tr.effects, userEvent: tr.annotation(Transaction.userEvent), scrollIntoView: true }];
  }

  if (!tr.selection) return tr;
  const { main } = tr.selection;
  // Selecting everything on screen selects the part the cursor is in: typing over a page
  // must not take the text shown on every page with it.
  const [shared, own] = spans;
  const doc = tr.startState.doc;
  if (own && !main.empty && main.from < own.from && main.to > shared!.to
    && blank(doc.sliceString(0, main.from)) && blank(doc.sliceString(Math.min(main.to, own.to), own.to))) {
    const head = tr.startState.selection.main.head;
    const area = within([shared!], head) ? shared! : own;
    // Never wider than what was asked: front matter stays out if it was left out.
    return [tr, { selection: EditorSelection.single(Math.max(area.from, main.from), Math.min(area.to, main.to)), sequential: true }];
  }
  if (within(spans, main.anchor) && within(spans, main.head)) return tr;
  return [tr, { selection: EditorSelection.single(nearest(spans, main.anchor), nearest(spans, main.head)), sequential: true }];
});

/** Puts the cursor at the start of the shown page: typing after choosing a page goes on
 *  that page, not into the text above the first one. */
export function cursorToPage(view: EditorView): void {
  const page = shownPage(view.state.field(pageField).pages);
  if (page) view.dispatch({ selection: { anchor: Math.min(page.body, view.state.doc.length) }, userEvent: "select.page" });
}

/** Runs something that changes the text from outside the view (undo, redo) and shows the
 *  page it changed, so that nothing changes out of sight. */
export function showingChange(view: EditorView, run: () => boolean): boolean {
  const before = view.state.doc;
  const ran = run();
  const after = view.state.doc;
  const state = view.state.field(pageField).pages;
  const spans = reachable(state, after.length);
  if (before === after || !spans) return ran;
  let at = 0;
  const [a, b] = [before.toString(), after.toString()];
  while (at < a.length && at < b.length && a[at] === b[at]) at += 1;
  const holding = within(spans, at) ? undefined : pageAt(state.pages, at);
  if (holding) view.dispatch({ effects: showPage.of(holding.name) });
  return ran;
}

export const pageView: Extension = [pageField, keepToPage];
