/** Returns heights measured from rendered CodeMirror line elements in a browser DOM. */
export function renderedLineBoxHeights(root: ParentNode): number[] {
  return Array.from(root.querySelectorAll<HTMLElement>(".cm-line"), (line) =>
    line.getBoundingClientRect().height,
  );
}

export interface LineBoxProbeAction {
  action: string;
  run(): void | Promise<void>;
}

export interface LineBoxProbeResult {
  action: string;
  status: "pass" | "fail";
  heights: number[];
}

export interface LineBoxProbeReport {
  baseline: number[];
  results: LineBoxProbeResult[];
  status: "pass" | "fail";
}

/** Runs browser actions in order and fails on any changed line count or exact line height. */
export async function probeRenderedLineBoxInvariant(
  root: ParentNode,
  actions: readonly LineBoxProbeAction[],
  settleLayout: () => Promise<void>,
): Promise<LineBoxProbeReport> {
  await settleLayout();
  const baseline = renderedLineBoxHeights(root);
  const results: LineBoxProbeResult[] = [];

  for (const { action, run } of actions) {
    await run();
    await settleLayout();
    const heights = renderedLineBoxHeights(root);
    const unchanged = baseline.length === heights.length
      && baseline.every((height, index) => height === heights[index]);
    results.push({ action, status: unchanged ? "pass" : "fail", heights });
  }

  return {
    baseline,
    results,
    status: results.some(({ status }) => status === "fail") ? "fail" : "pass",
  };
}
