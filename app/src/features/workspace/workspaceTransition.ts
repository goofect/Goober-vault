type TransitionRoot = HTMLElement & {
  startViewTransition?: (update: () => void) => unknown;
};

let workspaceRoot: TransitionRoot | null = null;

export function attachWorkspaceTransitionRoot(root: HTMLElement): () => void {
  const transitionRoot = root as TransitionRoot;
  workspaceRoot = transitionRoot;
  return () => {
    if (workspaceRoot === transitionRoot) workspaceRoot = null;
  };
}

export function runWorkspaceTransition(update: () => void): void {
  const root = workspaceRoot;
  const supportsScope = typeof CSS !== "undefined"
    && typeof CSS.supports === "function"
    && CSS.supports("view-transition-scope", "all");
  const reducedMotion = typeof window !== "undefined"
    && typeof window.matchMedia === "function"
    && window.matchMedia("(prefers-reduced-motion: reduce)").matches;

  if (!root || typeof root.startViewTransition !== "function" || !supportsScope || reducedMotion) {
    update();
    return;
  }

  root.startViewTransition(update);
}
