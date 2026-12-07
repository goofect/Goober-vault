// TeX through KaTeX, loaded the first time a note has math, so startup does not pay for it.

type Katex = typeof import("katex").default;

let loading: Promise<Katex> | null = null;

function load(): Promise<Katex> {
  loading ??= Promise.all([import("katex"), import("katex/dist/katex.min.css")]).then(([m]) => m.default);
  return loading;
}

/** Draws `tex` into `el`. Shows the TeX itself until KaTeX is ready; errors show in red
 *  in place (KaTeX's own error rendering), never as an exception. */
export function renderMath(el: HTMLElement, tex: string, display: boolean): void {
  el.textContent = tex;
  void load()
    .then((katex) =>
      katex.render(tex, el, { displayMode: display, throwOnError: false, trust: false, strict: "ignore", output: "htmlAndMathml" }),
    )
    .catch(() => {
      /* keep the TeX text */
    });
}
