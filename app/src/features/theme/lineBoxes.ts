/** Returns heights measured from rendered CodeMirror line elements in a browser DOM. */
export function renderedLineBoxHeights(root: ParentNode): number[] {
  return Array.from(root.querySelectorAll<HTMLElement>(".cm-line"), (line) =>
    line.getBoundingClientRect().height,
  );
}
