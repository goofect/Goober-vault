import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { markdown, markdownLanguage } from "@codemirror/lang-markdown";
import { commands } from "../../src/commands";
import { CommandPalette } from "../../src/features/commands/CommandPalette";
import { livePreview, previewHooks } from "../../src/features/editor/livePreview";
import { linkHoverPreview } from "../../src/features/editor/linkHoverPreview";
import { obsidianMarkdown } from "../../src/features/editor/markdownSyntax";
import "../../src/styles/index.css";
import { render } from "solid-js/web";

const wait = (milliseconds: number) => new Promise<void>((resolve) => setTimeout(resolve, milliseconds));

async function measurePaletteOpenLatency() {
  const root = document.createElement("div");
  document.body.append(root);
  const dispose = render(() => CommandPalette(), root);
  const open = commands.find((command) => command.id === "palette.open");
  if (!open) throw new Error("command palette opener is not registered");
  const dialog = root.querySelector<HTMLDialogElement>("dialog")!;
  const input = root.querySelector<HTMLInputElement>("input")!;
  const samples: number[] = [];
  try {
    for (let index = 0; index < 4; index++) {
      open.run();
      dialog.close();
      await wait(20);
    }
    for (let index = 0; index < 30; index++) {
      const started = performance.now();
      open.run();
      if (!dialog.open || document.activeElement !== input) {
        throw new Error("command palette did not open with input focus");
      }
      await wait(0);
      samples.push(performance.now() - started);
      dialog.close();
      await wait(20);
    }
  } finally {
    dispose();
    root.remove();
  }
  const sorted = [...samples].sort((left, right) => left - right);
  const median = (sorted[14]! + sorted[15]!) / 2;
  const p95 = sorted[Math.ceil(sorted.length * 0.95) - 1]!;
  return {
    status: "measured",
    browser: navigator.userAgent,
    measure: "command to next task with dialog open and input focused; first paint is not measured",
    warmups: 4,
    samples: sorted.length,
    focus_verified: true,
    median_ms: Math.round(median * 10_000) / 10_000,
    p95_ms: Math.round(p95 * 10_000) / 10_000,
    max_ms: Math.round(sorted.at(-1)! * 10_000) / 10_000,
  };
}

async function run() {
  const stage = document.querySelector<HTMLElement>("#stage")!;
  const resultElement = document.querySelector<HTMLElement>("#result")!;
  const paletteLatency = await measurePaletteOpenLatency();
  let embedCalls = 0;
  const view = new EditorView({
    parent: stage,
    state: EditorState.create({
      doc: "Open [[item]] to see its preview.",
      extensions: [
        markdown({ base: markdownLanguage, extensions: obsidianMarkdown }),
        livePreview(),
        previewHooks.of({
          embed: async (target) => {
            embedCalls++;
            return {
              path: `${target}.md`,
              html: "<p>Alpha item group status owner.</p>",
              line: null,
            };
          },
        }),
        linkHoverPreview,
      ],
    }),
  });

  try {
    await wait(40);
    const anchor = view.dom.querySelector<HTMLElement>(".cm-lp-link");
    if (!anchor) throw new Error("live preview did not create an internal-link target");
    const anchorRectBefore = anchor.getBoundingClientRect();
    let anchorRectReads = 0;
    const getAnchorRect = anchor.getBoundingClientRect.bind(anchor);
    anchor.getBoundingClientRect = () => {
      anchorRectReads++;
      return getAnchorRect();
    };
    const x = anchorRectBefore.left + anchorRectBefore.width / 2;
    const y = anchorRectBefore.top + anchorRectBefore.height / 2;
    anchor.dispatchEvent(new MouseEvent("mousemove", { bubbles: true, clientX: x, clientY: y }));
    await wait(360);
    await wait(40);

    const popup = view.dom.querySelector<HTMLElement>(".cm-link-hover-preview");
    if (!popup) throw new Error("link preview popup was not created");
    const popupRect = popup.getBoundingClientRect();
    const popupText = popup.textContent ?? "";
    const containsPreviewExcerpt = popupText.includes("Alpha item group status owner.");
    const anchorSupport = Object.fromEntries([
      ["anchor-name", "anchor-name: --link-preview-target"],
      ["anchor-scope", "anchor-scope: --completion-caret, --link-preview-target"],
      ["position-anchor", "position-anchor: --link-preview-target"],
      ["position-area", "position-area: block-end span-inline-end"],
      ["position-try-fallbacks", "position-try-fallbacks: flip-block"],
    ].map(([name, property]) => [name, CSS.supports(property!)])) as Record<string, boolean>;
    const anchorSupported = Object.values(anchorSupport).every(Boolean);
    const fallbackPath = popup.classList.contains("cm-link-preview-rect-fallback");
    const anchorPath = popup.classList.contains("cm-link-preview-anchor");
    const visible = !popup.hidden && popupRect.width > 0 && popupRect.height > 0;
    const insideViewport = popupRect.left >= 0 && popupRect.top >= 0
      && popupRect.right <= innerWidth && popupRect.bottom <= innerHeight;
    const belowOrAboveAnchor = popupRect.bottom >= anchorRectBefore.bottom
      || popupRect.top + 1 <= anchorRectBefore.top;
    const expectedFallbackLeft = Math.max(8, Math.min(anchorRectBefore.left, innerWidth - popupRect.width - 8));
    const expectedFallbackTop = anchorRectBefore.bottom + 8 + popupRect.height <= innerHeight - 8
      ? anchorRectBefore.bottom + 8
      : Math.max(8, anchorRectBefore.top - popupRect.height - 8);
    const fallbackPlacementMatches = fallbackPath
      && Math.abs(popupRect.left - expectedFallbackLeft) <= 3
      && Math.abs(popupRect.top - expectedFallbackTop) <= 3;
    const anchorPlacementMatches = anchorPath && belowOrAboveAnchor;
    const placementMatches = anchorSupported ? anchorPlacementMatches : fallbackPlacementMatches;
    const popoverApi = typeof popup.showPopover === "function";
    const popoverOpen = popoverApi ? popup.matches(":popover-open") : null;
    const scrollTarget = document.scrollingElement ?? document.documentElement;
    scrollTarget.dispatchEvent(new Event("scroll", { bubbles: true }));
    await wait(40);
    const closesOnScroll = popup.hidden && (!popoverApi || !popup.matches(":popover-open"));
    const result = {
      status: "measured",
      pass: visible && insideViewport && placementMatches && anchorRectReads === (anchorSupported ? 0 : 1)
        && embedCalls === 1 && containsPreviewExcerpt && (!popoverApi || popoverOpen === true) && closesOnScroll,
      command_palette_open_latency: paletteLatency,
      browser: navigator.userAgent,
      anchor_support: anchorSupported,
      anchor_support_checks: anchorSupport,
      path: anchorSupported ? "native-anchor" : "rectangle-fallback",
      anchor_rect_reads: anchorRectReads,
      popup_visible: visible,
      inside_viewport: insideViewport,
      placement_matches: placementMatches,
      fallback_placement_matches: fallbackPlacementMatches,
      anchor_placement_matches: anchorPlacementMatches,
      embed_calls: embedCalls,
      popup_text: popupText,
      contains_preview_excerpt: containsPreviewExcerpt,
      popover_api: popoverApi,
      popover_open: popoverOpen,
      closes_on_scroll: closesOnScroll,
      anchor_rect: {
        top: anchorRectBefore.top,
        left: anchorRectBefore.left,
        bottom: anchorRectBefore.bottom,
        width: anchorRectBefore.width,
        height: anchorRectBefore.height,
      },
      popup_rect: {
        top: popupRect.top,
        left: popupRect.left,
        bottom: popupRect.bottom,
        right: popupRect.right,
        width: popupRect.width,
        height: popupRect.height,
      },
    };
    document.documentElement.dataset.result = result.pass ? "pass" : "fail";
    resultElement.textContent = JSON.stringify(result, null, 2);
  } finally {
    view.destroy();
  }
}

void run().catch((error: unknown) => {
  const resultElement = document.querySelector<HTMLElement>("#result");
  if (resultElement) resultElement.textContent = String(error);
  document.documentElement.dataset.result = "error";
})
  // Served by spikes/stage-4/vite.config.ts; any other server ignores it.
  .then(() => fetch("/__spike/results?name=w1-overlays", { method: "POST", body: document.querySelector("#result")!.textContent }));
