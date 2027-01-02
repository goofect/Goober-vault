import { createEffect, createMemo, createSignal, onMount } from "solid-js";
import { createVirtualizer, defaultRangeExtractor } from "@tanstack/solid-virtual";
import { onAppearanceChange } from "../../state/appearance";

type Rows = {
  count: () => number;
  keyAt: (index: number) => string | undefined;
  /** In pixels, read again when the appearance changes. */
  rowHeight: () => number;
  overscan?: number;
  /** For rows that grow with what they hold. */
  measureElement?: (element: Element, entry: ResizeObserverEntry | undefined) => number;
};

/** A row height token in pixels. */
export function rowHeightToken(name: string): number {
  return Number.parseFloat(getComputedStyle(document.documentElement).getPropertyValue(name)) || 28;
}

/** Draws only the rows in sight, and the active one wherever it is. */
export function createRowWindow(rows: Rows & { activeIndex: () => number }) {
  // A signal, so the virtualizer moves to each new scroller: it comes and goes with the rows.
  // Set once mounted: before that the element belongs to no window and cannot be observed.
  const [scroller, setScroller] = createSignal<HTMLDivElement>();
  const virtual = createVirtualizer<HTMLDivElement, Element>({
    get count() { return rows.count(); },
    getScrollElement: () => scroller() ?? null,
    estimateSize: rows.rowHeight,
    ...(rows.measureElement && { measureElement: rows.measureElement }),
    overscan: rows.overscan ?? 12,
    getItemKey: (index) => rows.keyAt(index) ?? index,
    rangeExtractor: (range) => {
      const indexes = defaultRangeExtractor(range);
      const active = rows.activeIndex();
      if (active < 0 || indexes.includes(active)) return indexes;
      return [...indexes, active].sort((left, right) => left - right);
    },
  });
  onAppearanceChange(() => virtual.measure());
  return { virtual, scroller, attach: (element: HTMLDivElement) => onMount(() => setScroller(element)) };
}

/** A scrolling list with one active row, kept through reorders and moved with the arrow keys,
 *  Home and End. `enabled` false leaves no row active. */
export function createRowList(rows: Rows & { enabled?: () => boolean }) {
  const [activeKey, setActiveKey] = createSignal<string | null>(null);
  let lastIndex = 0;
  const activeIndex = createMemo(() => {
    const active = activeKey();
    if (active === null) return -1;
    for (let index = 0; index < rows.count(); index++) if (rows.keyAt(index) === active) return index;
    return -1;
  });
  const { virtual, scroller, attach } = createRowWindow({ ...rows, activeIndex });

  createEffect(() => {
    const count = rows.count();
    const index = activeIndex();
    if (!count || rows.enabled?.() === false) {
      setActiveKey(null);
      lastIndex = 0;
      return;
    }
    // A row that is gone hands over to the one in its place.
    lastIndex = index < 0 ? Math.min(lastIndex, count - 1) : index;
    if (index < 0) setActiveKey(rows.keyAt(lastIndex) ?? null);
  });

  function moveTo(index: number) {
    const key = rows.keyAt(index);
    if (key === undefined) return;
    setActiveKey(key);
    // Only a move by the person scrolls: rows read again leave the view where it is.
    virtual.scrollToIndex(index, { align: "auto" });
  }

  /** Moves the active row, and says whether the key was one that does. */
  function moveByKey(event: KeyboardEvent): boolean {
    const last = rows.count() - 1;
    const index = Math.max(0, activeIndex());
    switch (event.key) {
      case "ArrowDown": moveTo(Math.min(last, index + 1)); break;
      case "ArrowUp": moveTo(Math.max(0, index - 1)); break;
      case "Home": moveTo(0); break;
      case "End": moveTo(last); break;
      default: return false;
    }
    event.preventDefault();
    return true;
  }

  return { virtual, scroller, attach, activeKey, setActiveKey, activeIndex, moveTo, moveByKey };
}
