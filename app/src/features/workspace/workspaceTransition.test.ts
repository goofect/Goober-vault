import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { attachWorkspaceTransitionRoot, runWorkspaceTransition, skipWorkspaceTransition } from "./workspaceTransition";

describe("workspace transitions", () => {
  let detach: (() => void) | undefined;
  let originalMatchMedia: typeof window.matchMedia;

  beforeEach(() => {
    originalMatchMedia = window.matchMedia;
    Object.defineProperty(window, "matchMedia", {
      configurable: true,
      value: vi.fn().mockReturnValue({ matches: false }),
    });
    vi.stubGlobal("CSS", { supports: vi.fn().mockReturnValue(true) });
  });

  afterEach(() => {
    detach?.();
    detach = undefined;
    Object.defineProperty(window, "matchMedia", { configurable: true, value: originalMatchMedia });
    vi.unstubAllGlobals();
  });

  it("runs workspace layout changes through the root transition", () => {
    const update = vi.fn();
    const startViewTransition = vi.fn((callback: () => void) => callback());
    detach = attachWorkspaceTransitionRoot({ startViewTransition } as unknown as HTMLElement);

    runWorkspaceTransition(update);

    expect(startViewTransition).toHaveBeenCalledOnce();
    expect(startViewTransition.mock.calls[0]?.[0]).toBeTypeOf("function");
    expect(update).toHaveBeenCalledOnce();
  });

  it("swaps instantly when view transition scopes are unavailable", () => {
    const update = vi.fn();
    const startViewTransition = vi.fn();
    vi.stubGlobal("CSS", { supports: vi.fn().mockReturnValue(false) });
    detach = attachWorkspaceTransitionRoot({ startViewTransition } as unknown as HTMLElement);

    runWorkspaceTransition(update);

    expect(startViewTransition).not.toHaveBeenCalled();
    expect(update).toHaveBeenCalledOnce();
  });

  it("swaps instantly when reduced motion is requested", () => {
    const update = vi.fn();
    const startViewTransition = vi.fn();
    Object.defineProperty(window, "matchMedia", {
      configurable: true,
      value: vi.fn().mockReturnValue({ matches: true }),
    });
    detach = attachWorkspaceTransitionRoot({ startViewTransition } as unknown as HTMLElement);

    runWorkspaceTransition(update);

    expect(startViewTransition).not.toHaveBeenCalled();
    expect(update).toHaveBeenCalledOnce();
  });

  it("keeps a pending update when an immediate action skips its transition", () => {
    const updates: string[] = [];
    const pendingUpdate = vi.fn(() => updates.push("pointer"));
    const skipTransition = vi.fn();
    let transitionUpdate: (() => void) | undefined;
    const startViewTransition = vi.fn((update: () => void) => {
      transitionUpdate = update;
      return { skipTransition };
    });
    detach = attachWorkspaceTransitionRoot({ startViewTransition } as unknown as HTMLElement);

    runWorkspaceTransition(pendingUpdate);
    Object.defineProperty(window, "matchMedia", {
      configurable: true,
      value: vi.fn().mockReturnValue({ matches: true }),
    });
    const immediateUpdate = vi.fn(() => updates.push("keyboard"));
    runWorkspaceTransition(immediateUpdate);

    expect(skipTransition).toHaveBeenCalledOnce();
    expect(immediateUpdate).toHaveBeenCalledOnce();
    expect(skipTransition.mock.invocationCallOrder[0]).toBeLessThan(immediateUpdate.mock.invocationCallOrder[0]);
    skipWorkspaceTransition();
    expect(skipTransition).toHaveBeenCalledOnce();
    transitionUpdate!();
    expect(pendingUpdate).toHaveBeenCalledOnce();
    expect(updates).toEqual(["keyboard", "pointer"]);
  });

  it("swaps instantly before a workspace root is mounted", () => {
    const update = vi.fn();

    runWorkspaceTransition(update);

    expect(update).toHaveBeenCalledOnce();
  });

  it("does not apply a pending update after its workspace root detaches", () => {
    const update = vi.fn();
    let transitionUpdate: (() => void) | undefined;
    const startViewTransition = vi.fn((callback: () => void) => {
      transitionUpdate = callback;
      return {};
    });
    detach = attachWorkspaceTransitionRoot({ startViewTransition } as unknown as HTMLElement);

    runWorkspaceTransition(update);
    detach();
    transitionUpdate!();

    expect(update).not.toHaveBeenCalled();
  });
});
