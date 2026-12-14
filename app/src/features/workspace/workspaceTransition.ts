type WorkspaceViewTransition = {
  skipTransition?: () => void;
  finished?: Promise<unknown>;
};

type TransitionRoot = HTMLElement & {
  startViewTransition?: (update: () => void) => WorkspaceViewTransition | undefined;
};

let workspaceRoot: TransitionRoot | null = null;
let pendingTransition: WorkspaceViewTransition | null = null;

export function attachWorkspaceTransitionRoot(root: HTMLElement): () => void {
  const transitionRoot = root as TransitionRoot;
  workspaceRoot = transitionRoot;
  return () => {
    if (workspaceRoot === transitionRoot) {
      workspaceRoot = null;
      pendingTransition = null;
    }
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
    skipWorkspaceTransition();
    update();
    return;
  }

  const transition = root.startViewTransition(() => {
    if (workspaceRoot === root) update();
  }) ?? null;
  pendingTransition = transition;
  transition?.finished?.then(
    () => { if (pendingTransition === transition) pendingTransition = null; },
    () => { if (pendingTransition === transition) pendingTransition = null; },
  );
}

export function skipWorkspaceTransition(): void {
  const transition = pendingTransition;
  pendingTransition = null;
  transition?.skipTransition?.();
}
