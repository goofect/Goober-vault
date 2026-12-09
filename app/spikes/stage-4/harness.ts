// Stage 4 spike harness (7.1). Runs every measurement in whatever WebView loads it and
// posts the results to the spike server (`/__spike/results`). Inside the Tauri app it
// also measures IPC. Not shipped.

import { EditorState } from "@codemirror/state";
import { EditorView, repositionTooltips } from "@codemirror/view";
import { completionStatus, startCompletion } from "@codemirror/autocomplete";
import { markdown } from "@codemirror/lang-markdown";
import { GFM, parser as markdownParser } from "@lezer/markdown";
import { noteEditorExtensions } from "../../src/features/editor/extensions";
import { suggestions } from "../../src/features/editor/completion";
import { obsidianMarkdown } from "../../src/features/editor/markdownSyntax";
import { MemoryDisk, NoteSession } from "./session";
import { spikeDecorations, widgetStats } from "./decorations";
import { SLICES, SPLIT_SLICE, largeNote } from "./fixtures";
import init, { is_single_block, top_level_blocks } from "./pkg/stage4_comrak.js";

const FRAME_MS = 1000 / 60;
const log = (line: string) => {
  document.getElementById("log")!.textContent += `${line}\n`;
};
const stage = () => document.getElementById("stage")!;
const frame = () => new Promise<number>((resolve) => requestAnimationFrame(resolve));
const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

/** Main-thread work in the next frame: from its animation-frame callback to the first
 *  task after it, so every rAF callback (CodeMirror's measure cycle included), style and
 *  layout count, whatever the display cadence (Low Power Mode caps WebKit at 30 fps). */
function frameWork(): Promise<{ interval: number; work: number }> {
  return new Promise((resolve) => {
    const before = performance.now();
    requestAnimationFrame((start) => {
      const channel = new MessageChannel();
      channel.port1.onmessage = () => resolve({ interval: start - before, work: performance.now() - start });
      channel.port2.postMessage(null);
    });
  });
}

function stats(values: number[]) {
  const sorted = [...values].sort((a, b) => a - b);
  const at = (q: number) => sorted[Math.min(sorted.length - 1, Math.floor(q * sorted.length))] ?? 0;
  const mean = values.reduce((a, b) => a + b, 0) / Math.max(1, values.length);
  const round = (n: number) => Math.round(n * 1000) / 1000;
  return {
    n: values.length,
    mean: round(mean),
    p50: round(at(0.5)),
    p95: round(at(0.95)),
    max: round(sorted[sorted.length - 1] ?? 0),
    over_frame: values.filter((v) => v > FRAME_MS).length,
  };
}

function timeEach(runs: number, f: () => void): number {
  f();
  const start = performance.now();
  for (let i = 0; i < runs; i++) f();
  return (performance.now() - start) / runs;
}

async function gzipSize(bytes: ArrayBuffer): Promise<number | null> {
  if (typeof CompressionStream === "undefined") return null;
  const stream = new Blob([bytes]).stream().pipeThrough(new CompressionStream("gzip"));
  return (await new Response(stream).arrayBuffer()).byteLength;
}

const isTauri = "__TAURI_INTERNALS__" in window;

/** D16, WASM side: size, cold start, per-check time, and that the check is right. */
async function wasm() {
  const url = new URL("./pkg/stage4_comrak_bg.wasm", import.meta.url);
  const started = performance.now();
  await init({ module_or_path: url });
  const coldStartMs = performance.now() - started;
  const bytes = await (await fetch(url)).arrayBuffer();
  const checks: Record<string, number> = {};
  for (const [name, text] of Object.entries(SLICES)) checks[name] = timeEach(500, () => is_single_block(text));
  const correct =
    Object.values(SLICES).every((text) => is_single_block(text)) && !is_single_block(SPLIT_SLICE);
  return { bytes: bytes.byteLength, gzip_bytes: await gzipSize(bytes), cold_start_ms: coldStartMs, check_ms: checks, correct };
}

/** D16, IPC side: round trip with the slice as payload. `note_read` with no vault open
 *  deserialises the argument and answers `no_vault` at once, so this is transport only;
 *  the native parse time comes from the Rust bench. */
async function ipc(large: string) {
  if (!isTauri) return { skipped: "not inside the Tauri app" };
  const { invoke } = await import("@tauri-apps/api/core");
  const roundTrip = async (payload: string, runs: number) => {
    const times: number[] = [];
    for (let i = 0; i < runs; i++) {
      const start = performance.now();
      try {
        await invoke("note_read", { path: payload });
      } catch {
        // `no_vault` is the expected answer.
      }
      times.push(performance.now() - start);
    }
    return stats(times);
  };
  return { slice_round_trip_ms: await roundTrip(SLICES.listItem!, 300), large_note_round_trip_ms: await roundTrip(large, 30) };
}

/** Parser sizes and parse time on the same large note. */
function parsers(large: string) {
  // The same Lezer configuration the editor uses: GFM plus the Obsidian extensions.
  const lezer = markdownParser.configure([GFM, obsidianMarkdown]);
  return {
    note_bytes: new TextEncoder().encode(large).length,
    lezer_full_parse_ms: timeEach(10, () => void lezer.parse(large)),
    comrak_wasm_full_parse_ms: timeEach(10, () => void top_level_blocks(large)),
  };
}

const hooks = {
  onEdit: () => {},
  undo: () => false,
  redo: () => false,
  onSave: () => {},
  onBlur: () => {},
  onFollowLink: () => {},
};

/** D44: typing in a ~10,000-word note with the app's editor extensions; a debounced
 *  full reparse after each pause (here WASM on the main thread, the worst case). */
async function typing(large: string) {
  stage().replaceChildren();
  const view = new EditorView({
    parent: stage(),
    state: EditorState.create({ doc: large, extensions: noteEditorExtensions(hooks) }),
  });
  const middle = view.state.doc.line(Math.floor(view.state.doc.lines / 2)).to;
  view.dispatch({ selection: { anchor: middle }, scrollIntoView: true });
  view.focus();
  await frame();
  await frame();
  const dispatchMs: number[] = [];
  const keystrokeMs: number[] = [];
  const reparseMs: number[] = [];
  const text = "alpha entry item topic group status owner value ";
  for (let i = 0; i < 300; i++) {
    const head = view.state.selection.main.head;
    const start = performance.now();
    view.dispatch({
      changes: { from: head, insert: text[i % text.length]! },
      selection: { anchor: head + 1 },
      userEvent: "input.type",
    });
    const dispatched = performance.now() - start;
    dispatchMs.push(dispatched);
    // A keystroke's main-thread cost: the dispatch plus the frame that renders it.
    keystrokeMs.push(dispatched + (await frameWork()).work);
    if (i % 50 === 49) {
      // A pause: the debounced LiveDoc sync runs after ~150 ms idle.
      await sleep(150);
      const reparseStart = performance.now();
      top_level_blocks(view.state.doc.toString());
      reparseMs.push(performance.now() - reparseStart);
    }
  }
  view.destroy();
  return {
    words: large.split(/\s+/).length,
    lines: large.split("\n").length,
    dispatch_ms: stats(dispatchMs),
    keystroke_work_ms: stats(keystrokeMs),
    debounced_wasm_reparse_ms: stats(reparseMs),
  };
}

/** Scrolls through the container one step per frame; reports each frame's work and the
 *  cadence the WebView ran at. */
async function scrollFrames(container: HTMLElement, steps: number) {
  container.scrollTop = 0;
  await frame();
  await frame();
  const work: number[] = [];
  const intervals: number[] = [];
  const max = container.scrollHeight - container.clientHeight;
  for (let i = 1; i <= steps; i++) {
    container.scrollTop = (max * i) / steps;
    const frameResult = await frameWork();
    work.push(frameResult.work);
    intervals.push(frameResult.interval);
  }
  return { work_ms: stats(work), cadence_ms: stats(intervals).p50 };
}

function mirrorText(i: number) {
  return `- Mirror ${i}: alpha **entry** item topic group status owner value record ^m${i}`;
}

/** D7: 50 mirrored blocks, static until focus against 50 live editors, scrolled. Then
 *  the static → live handoff on one block. */
async function mirrors() {
  const count = 50;
  const box = stage();
  box.replaceChildren();
  for (let i = 0; i < count; i++) {
    const div = document.createElement("div");
    div.className = "spike-mirror";
    div.textContent = mirrorText(i);
    box.append(div);
  }
  const staticScroll = await scrollFrames(box, 120);

  box.replaceChildren();
  const session = new NoteSession(new MemoryDisk(Array.from({ length: count }, (_, i) => mirrorText(i)).join("\n\n")));
  let from = 0;
  const views: EditorView[] = [];
  for (let i = 0; i < count; i++) {
    const div = document.createElement("div");
    div.className = "spike-mirror";
    box.append(div);
    const text = mirrorText(i);
    views.push(session.attachSlice(div, { from, to: from + text.length }, () => true, [markdown(), spikeDecorations()]).view);
    from += text.length + 2;
  }
  const liveScroll = await scrollFrames(box, 120);
  for (const view of views) view.destroy();

  // Handoff: a static block becomes live at the clicked offset.
  box.replaceChildren();
  const div = document.createElement("div");
  div.className = "spike-mirror";
  div.textContent = mirrorText(10);
  box.append(div);
  const offset = 12;
  const handoffStart = performance.now();
  div.textContent = "";
  const view = new EditorView({
    parent: div,
    state: EditorState.create({ doc: mirrorText(10), selection: { anchor: offset }, extensions: [markdown(), spikeDecorations()] }),
  });
  view.focus();
  await frame();
  const handoffMs = performance.now() - handoffStart;
  const caretKept = view.state.selection.main.head === offset && view.hasFocus;
  // IME can only be simulated here: synthetic composition events.
  view.contentDOM.dispatchEvent(new CompositionEvent("compositionstart", { data: "" }));
  await frame();
  const syntheticComposing = view.composing || view.compositionStarted;
  view.contentDOM.dispatchEvent(new CompositionEvent("compositionend", { data: "" }));
  view.destroy();
  return { blocks: count, static_scroll_frame_ms: staticScroll, live_scroll_frame_ms: liveScroll, handoff_ms: handoffMs, caret_kept: caretKept, synthetic_ime_composing: syntheticComposing };
}

/** The correctness checks again, in a real WebView with real layout. */
async function correctness() {
  const session = new NoteSession(new MemoryDisk("Alpha entry item topic group\n".repeat(20)));
  const views = [0, 1, 2].map(() => session.attach(stage()));
  let seed = 5;
  const next = () => ((seed = (seed * 1103515245 + 12345) % 2147483648) / 2147483648);
  for (let i = 0; i < 90; i++) {
    const view = views[i % 3]!;
    const length = view.state.doc.length;
    const from = Math.floor(next() * length);
    view.dispatch({ changes: { from, to: Math.min(length, from + 2), insert: "x" }, userEvent: "input" });
  }
  const converged = views.every((view) => view.state.doc.toString() === session.text);
  while (session.undo());
  const undone = session.text === "Alpha entry item topic group\n".repeat(20) && views.every((v) => v.state.doc.toString() === session.text);
  views.forEach((v) => v.destroy());

  const before = widgetStats.created;
  const view = new EditorView({
    parent: stage(),
    state: EditorState.create({ doc: "Alpha\n\n![[entry]]\n\nItem\n", extensions: spikeDecorations() }),
  });
  for (let i = 0; i < 20; i++) view.dispatch({ changes: { from: 0, insert: "x" } });
  await frame();
  const widgetReused = widgetStats.created - before === 1;
  view.destroy();
  return { two_views_converge: converged, shared_undo: undone, widget_eq_reuse: widgetReused };
}

/** W1: exercise the non-anchor tooltip positioning path with real WebView geometry. */
async function completionAnchorFallback() {
  const box = stage();
  box.replaceChildren();
  const css = window.CSS;
  const descriptor = Object.getOwnPropertyDescriptor(css, "supports");
  Object.defineProperty(css, "supports", { configurable: true, value: () => false });
  let view: EditorView | null = null;
  try {
    view = new EditorView({
      parent: box,
      state: EditorState.create({
        doc: "[[it",
        selection: { anchor: 4 },
        extensions: [markdown(), suggestions({
          notes: async () => [{ path: "item.md", title: "item", alias: null }],
          anchors: async () => ({ headings: [], blocks: [] }),
          tags: async () => [],
        })],
      }),
    });
    let coordinateReads = 0;
    const coordsAtPos = view.coordsAtPos.bind(view);
    view.coordsAtPos = (position) => {
      coordinateReads++;
      return coordsAtPos(position);
    };

    const started = startCompletion(view);
    await sleep(100);
    await frame();
    const popup = box.querySelector<HTMLElement>(".cm-tooltip-autocomplete");
    if (!popup) throw new Error("completion tooltip did not render");
    const readsAfterOpen = coordinateReads;
    repositionTooltips(view);
    await frame();
    const readsAfterReposition = coordinateReads;
    const rect = popup.getBoundingClientRect();
    const position = getComputedStyle(popup).position;
    const popover = popup as HTMLElement & { showPopover?: () => void };
    const popoverApi = typeof popover.showPopover === "function";
    let popoverOpen: boolean | null = null;
    if (popoverApi) {
      try { popoverOpen = popup.matches(":popover-open"); } catch { popoverOpen = false; }
    }
    const tooltipVisible = Number.isFinite(rect.top) && Number.isFinite(rect.left)
      && rect.width > 0 && rect.height > 0 && rect.top > -9999;
    const cachedRectangleReused = readsAfterOpen === 1 && readsAfterReposition === readsAfterOpen;
    const fallbackClass = popup.classList.contains("cm-completion-rect-fallback");
    const statusBeforeScroll = completionStatus(view.state);
    box.dispatchEvent(new Event("scroll"));
    view.scrollDOM.dispatchEvent(new Event("scroll"));
    await frame();
    const closedOnScroll = statusBeforeScroll !== null && completionStatus(view.state) === null;
    return {
      started,
      pass: started && fallbackClass && cachedRectangleReused && tooltipVisible
        && (!popoverApi || popoverOpen === true) && closedOnScroll,
      fallback_class: fallbackClass,
      completion_status_before_scroll: statusBeforeScroll,
      coordinate_reads_after_open: readsAfterOpen,
      coordinate_reads_after_reposition: readsAfterReposition,
      cached_rectangle_reused: cachedRectangleReused,
      tooltip_visible: tooltipVisible,
      tooltip_rect: { top: rect.top, left: rect.left, width: rect.width, height: rect.height },
      tooltip_text: popup.textContent,
      tooltip_has_popover_attribute: popup.hasAttribute("popover"),
      popover_api: popoverApi,
      popover_open: popoverOpen,
      closes_on_scroll: closedOnScroll,
      position,
      top: popup.style.top,
      left: popup.style.left,
    };
  } finally {
    view?.destroy();
    if (descriptor) Object.defineProperty(css, "supports", descriptor);
    else Reflect.deleteProperty(css, "supports");
  }
}

/** W1: verify native anchor placement against the application's actual editor stylesheet. */
async function completionAnchorNative() {
  const checks = [
    "anchor-name: --completion-caret",
    "anchor-scope: --completion-caret",
    "position-anchor: --completion-caret",
    "position-area: block-end span-right",
    "position-try-fallbacks: flip-block",
  ];
  const support = Object.fromEntries(checks.map((property) => [property, CSS.supports(property)]));
  if (Object.values(support).some((available) => !available)) {
    return { status: "unmeasured", reason: "WebView does not support every required anchor property", support };
  }

  await import("../../src/styles/index.css");
  const box = stage();
  box.replaceChildren();
  const view = new EditorView({
    parent: box,
    state: EditorState.create({
      doc: "[[it",
      selection: { anchor: 4 },
      extensions: [markdown(), suggestions({
        notes: async () => [{ path: "item.md", title: "item", alias: null }],
        anchors: async () => ({ headings: [], blocks: [] }),
        tags: async () => [],
      })],
    }),
  });
  try {
    view.focus();
    const started = startCompletion(view);
    await sleep(100);
    await frame();
    const popup = box.querySelector<HTMLElement>(".cm-tooltip-autocomplete");
    if (!popup) return { pass: false, reason: "completion tooltip did not render" };
    const popupRect = popup.getBoundingClientRect();
    const caretRect = view.coordsAtPos(4);
    const styles = getComputedStyle(popup);
    const popoverApi = typeof popup.showPopover === "function";
    let popoverOpen: boolean | null = null;
    if (popoverApi) {
      try { popoverOpen = popup.matches(":popover-open"); } catch { popoverOpen = false; }
    }
    const placement = styles.getPropertyValue("position-area");
    const anchored = !!caretRect && Math.abs(popupRect.left - caretRect.left) <= 3
      && popupRect.top >= caretRect.bottom - 1;
    const visible = popupRect.width > 0 && popupRect.height > 0 && popupRect.top > -9999;
    const pass = started && popup.classList.contains("cm-completion-anchor")
      && !popup.classList.contains("cm-completion-rect-fallback")
      && styles.position === "fixed" && placement.includes("block-end") && anchored && visible
      && (!popoverApi || popoverOpen === true);
    return {
      status: "measured",
      pass,
      support,
      started,
      anchor_class: popup.classList.contains("cm-completion-anchor"),
      fallback_class: popup.classList.contains("cm-completion-rect-fallback"),
      computed_position: styles.position,
      computed_position_area: placement,
      anchor_alignment: anchored,
      popup_visible: visible,
      popover_api: popoverApi,
      popover_open: popoverOpen,
      popup_rect: { top: popupRect.top, left: popupRect.left, width: popupRect.width, height: popupRect.height },
      caret_rect: caretRect && { top: caretRect.top, left: caretRect.left, bottom: caretRect.bottom },
    };
  } finally {
    view.destroy();
  }
}

async function run() {
  const engine = new URLSearchParams(location.search).get("engine") ?? (isTauri ? "tauri-webview" : "browser");
  const results: Record<string, unknown> = {
    engine,
    user_agent: navigator.userAgent,
    tauri: isTauri,
    started: new Date().toISOString(),
  };
  const large = largeNote();
  const steps: [string, () => Promise<unknown> | unknown][] = [
    ["wasm", wasm],
    ["ipc", () => ipc(large)],
    ["parsers", () => parsers(large)],
    ["correctness", correctness],
    ["completion_anchor_fallback", completionAnchorFallback],
    ["typing", () => typing(large)],
    ["mirrors", mirrors],
  ];
  for (const [name, step] of steps) {
    log(`${name}…`);
    try {
      results[name] = await step();
    } catch (error) {
      results[name] = { error: String(error) };
    }
    log(`${name}: ${JSON.stringify(results[name])}`);
  }
  log("completion_anchor_native…");
  try {
    results.completion_anchor_native = await completionAnchorNative();
  } catch (error) {
    results.completion_anchor_native = { error: String(error) };
  }
  log(`completion_anchor_native: ${JSON.stringify(results.completion_anchor_native)}`);
  await fetch(`/__spike/results?name=${encodeURIComponent(engine)}`, { method: "POST", body: JSON.stringify(results, null, 2) });
  log("done");
}

void run();
