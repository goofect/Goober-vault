// @vitest-environment jsdom
import { createSignal } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { LayoutDocument } from "../../host";
import { ActiveLayoutSelect } from "./ActiveLayoutSelect";
import { attachWorkspaceTransitionRoot } from "./workspaceTransition";
import { setState } from "../../state/vault";

function layout(id: string, name: string | null): LayoutDocument {
  return {
    spec: {
      format: 2,
      id,
      name,
      root: { node_type: "tabs", id: `${id}-root`, panels: [] },
      docks: [],
    },
    hash: `${id}-hash`,
    read_only: false,
    diagnostics: [],
    raw: {},
  };
}

describe("ActiveLayoutSelect", () => {
  let dispose: (() => void) | undefined;
  let detachTransitionRoot: (() => void) | undefined;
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
    dispose?.();
    dispose = undefined;
    setState("vaultKey", null);
    detachTransitionRoot?.();
    detachTransitionRoot = undefined;
    Object.defineProperty(window, "matchMedia", { configurable: true, value: originalMatchMedia });
    vi.unstubAllGlobals();
    document.body.replaceChildren();
  });

  it("keeps the fallback selected until a declared layout is chosen", () => {
    const root = document.createElement("div");
    document.body.append(root);
    const onChange = vi.fn();
    dispose = render(() => (
      <ActiveLayoutSelect
        layouts={[layout("alpha", "Alpha"), layout("bravo", null)]}
        activeId={null}
        onChange={onChange}
      />
    ), root);

    const select = root.querySelector<HTMLSelectElement>("select")!;
    expect(select.getAttribute("aria-label")).toBe("Workspace layout");
    expect(select.value).toBe("");
    expect([...select.options].map((option) => option.textContent)).toEqual(["Fallback", "Alpha", "bravo"]);

    select.value = "alpha";
    select.dispatchEvent(new Event("change", { bubbles: true }));
    expect(onChange).toHaveBeenCalledWith("alpha");
  });

  it("keeps the fallback usable when there are no valid declared layouts", () => {
    const root = document.createElement("div");
    document.body.append(root);
    dispose = render(() => (
      <ActiveLayoutSelect layouts={[]} activeId={null} onChange={vi.fn()} />
    ), root);

    const select = root.querySelector<HTMLSelectElement>("select")!;
    expect([...select.options].map((option) => option.textContent)).toEqual(["Fallback"]);
    expect(select.value).toBe("");
    expect(root.querySelector('[role="status"]')).toBeNull();
  });

  it("maps the fallback option to no selected layout", () => {
    const root = document.createElement("div");
    document.body.append(root);
    const onChange = vi.fn();
    dispose = render(() => (
      <ActiveLayoutSelect layouts={[layout("alpha", "Alpha")]} activeId="alpha" onChange={onChange} />
    ), root);

    const select = root.querySelector<HTMLSelectElement>("select")!;
    select.value = "";
    select.dispatchEvent(new Event("change", { bubbles: true }));
    expect(onChange).toHaveBeenCalledWith(null);
  });

  it("offers the layout choice without blocking the fallback", () => {
    const root = document.createElement("div");
    document.body.append(root);
    dispose = render(() => (
      <ActiveLayoutSelect
        layouts={[layout("alpha", "Alpha"), layout("bravo", "Bravo")]}
        activeId={null}
        onChange={vi.fn()}
      />
    ), root);

    expect(root.querySelector('[role="status"]')?.textContent).toBe("Choose a layout");
    expect(root.querySelector<HTMLSelectElement>("select")?.value).toBe("");
  });

  it("does not prompt when the active layout is selected", () => {
    const root = document.createElement("div");
    document.body.append(root);
    dispose = render(() => (
      <ActiveLayoutSelect
        layouts={[layout("alpha", "Alpha"), layout("bravo", "Bravo")]}
        activeId="alpha"
        onChange={vi.fn()}
      />
    ), root);

    expect(root.querySelector('[role="status"]')).toBeNull();
  });

  it("routes pointer-modality layout changes through workspace transitions", () => {
    const root = document.createElement("div");
    document.body.append(root);
    const onChange = vi.fn();
    let update: (() => void) | undefined;
    const startViewTransition = vi.fn((callback: () => void) => { update = callback; });
    detachTransitionRoot = attachWorkspaceTransitionRoot({ startViewTransition } as unknown as HTMLElement);
    dispose = render(() => (
      <ActiveLayoutSelect layouts={[layout("alpha", "Alpha")]} activeId={null} onChange={onChange} />
    ), root);

    const select = root.querySelector<HTMLSelectElement>("select")!;
    const matches = vi.spyOn(select, "matches").mockReturnValue(true);
    select.dispatchEvent(new Event("pointerdown", { bubbles: true }));
    select.value = "alpha";
    select.dispatchEvent(new Event("change", { bubbles: true }));

    expect(startViewTransition).toHaveBeenCalledOnce();
    expect(matches).not.toHaveBeenCalled();
    expect(onChange).not.toHaveBeenCalled();
    update!();
    expect(onChange).toHaveBeenCalledWith("alpha");
  });

  it("ignores a pending selection after its selector unmounts", () => {
    const root = document.createElement("div");
    document.body.append(root);
    const onChange = vi.fn();
    let update: (() => void) | undefined;
    const startViewTransition = vi.fn((callback: () => void) => { update = callback; });
    detachTransitionRoot = attachWorkspaceTransitionRoot({ startViewTransition } as unknown as HTMLElement);
    dispose = render(() => (
      <ActiveLayoutSelect layouts={[layout("alpha", "Alpha")]} activeId={null} onChange={onChange} />
    ), root);

    const select = root.querySelector<HTMLSelectElement>("select")!;
    select.dispatchEvent(new Event("pointerdown", { bubbles: true }));
    select.value = "alpha";
    select.dispatchEvent(new Event("change", { bubbles: true }));
    expect(startViewTransition).toHaveBeenCalledOnce();

    dispose();
    dispose = undefined;
    update!();

    expect(onChange).not.toHaveBeenCalled();
  });

  it("ignores a pending selection after its layout context changes", () => {
    const root = document.createElement("div");
    document.body.append(root);
    const [layouts, setLayouts] = createSignal([layout("alpha", "Alpha")]);
    const onChange = vi.fn();
    let update: (() => void) | undefined;
    const startViewTransition = vi.fn((callback: () => void) => { update = callback; });
    detachTransitionRoot = attachWorkspaceTransitionRoot({ startViewTransition } as unknown as HTMLElement);
    dispose = render(() => (
      <ActiveLayoutSelect layouts={layouts()} activeId={null} onChange={onChange} />
    ), root);

    const select = root.querySelector<HTMLSelectElement>("select")!;
    select.dispatchEvent(new Event("pointerdown", { bubbles: true }));
    select.value = "alpha";
    select.dispatchEvent(new Event("change", { bubbles: true }));
    setLayouts([layout("bravo", "Bravo")]);
    update!();

    expect(onChange).not.toHaveBeenCalled();
  });

  it("ignores a pending selection after the active layout changes elsewhere", () => {
    const root = document.createElement("div");
    document.body.append(root);
    const [activeId, setActiveId] = createSignal<string | null>(null);
    const onChange = vi.fn();
    let update: (() => void) | undefined;
    const startViewTransition = vi.fn((callback: () => void) => { update = callback; });
    detachTransitionRoot = attachWorkspaceTransitionRoot({ startViewTransition } as unknown as HTMLElement);
    dispose = render(() => (
      <ActiveLayoutSelect layouts={[layout("alpha", "Alpha"), layout("bravo", "Bravo")]} activeId={activeId()} onChange={onChange} />
    ), root);

    const select = root.querySelector<HTMLSelectElement>("select")!;
    select.dispatchEvent(new Event("pointerdown", { bubbles: true }));
    select.value = "alpha";
    select.dispatchEvent(new Event("change", { bubbles: true }));
    setActiveId("bravo");
    update!();

    expect(onChange).not.toHaveBeenCalled();
  });

  it("ignores a pending selection after the active vault changes", () => {
    setState("vaultKey", "Alpha");
    const root = document.createElement("div");
    document.body.append(root);
    const onChange = vi.fn();
    let update: (() => void) | undefined;
    const startViewTransition = vi.fn((callback: () => void) => { update = callback; });
    detachTransitionRoot = attachWorkspaceTransitionRoot({ startViewTransition } as unknown as HTMLElement);
    dispose = render(() => (
      <ActiveLayoutSelect layouts={[layout("alpha", "Alpha")]} activeId={null} onChange={onChange} />
    ), root);

    const select = root.querySelector<HTMLSelectElement>("select")!;
    select.dispatchEvent(new Event("pointerdown", { bubbles: true }));
    select.value = "alpha";
    select.dispatchEvent(new Event("change", { bubbles: true }));
    setState("vaultKey", "Bravo");
    update!();

    expect(onChange).not.toHaveBeenCalled();
    setState("vaultKey", null);
  });

  it("preserves Unicode layout IDs and names through a transition", () => {
    const root = document.createElement("div");
    document.body.append(root);
    const onChange = vi.fn();
    let update: (() => void) | undefined;
    const startViewTransition = vi.fn((callback: () => void) => { update = callback; });
    detachTransitionRoot = attachWorkspaceTransitionRoot({ startViewTransition } as unknown as HTMLElement);
    dispose = render(() => (
      <ActiveLayoutSelect layouts={[layout("café", "Grüße 世界")]} activeId={null} onChange={onChange} />
    ), root);

    const select = root.querySelector<HTMLSelectElement>("select")!;
    expect(select.options[1].textContent).toBe("Grüße 世界");
    select.dispatchEvent(new Event("pointerdown", { bubbles: true }));
    select.value = "café";
    select.dispatchEvent(new Event("change", { bubbles: true }));
    update!();

    expect(onChange).toHaveBeenCalledWith("café");
  });

  it("applies pointer-driven changes immediately when scoped transitions are unsupported", () => {
    const root = document.createElement("div");
    document.body.append(root);
    const onChange = vi.fn();
    const startViewTransition = vi.fn();
    vi.stubGlobal("CSS", { supports: vi.fn().mockReturnValue(false) });
    detachTransitionRoot = attachWorkspaceTransitionRoot({ startViewTransition } as unknown as HTMLElement);
    dispose = render(() => (
      <ActiveLayoutSelect layouts={[layout("alpha", "Alpha")]} activeId={null} onChange={onChange} />
    ), root);

    const select = root.querySelector<HTMLSelectElement>("select")!;
    select.dispatchEvent(new Event("pointerdown", { bubbles: true }));
    select.value = "alpha";
    select.dispatchEvent(new Event("change", { bubbles: true }));

    expect(startViewTransition).not.toHaveBeenCalled();
    expect(onChange).toHaveBeenCalledWith("alpha");
  });

  it("applies pointer-driven changes immediately when reduced motion is requested", () => {
    const root = document.createElement("div");
    document.body.append(root);
    const onChange = vi.fn();
    const startViewTransition = vi.fn();
    Object.defineProperty(window, "matchMedia", {
      configurable: true,
      value: vi.fn().mockReturnValue({ matches: true }),
    });
    detachTransitionRoot = attachWorkspaceTransitionRoot({ startViewTransition } as unknown as HTMLElement);
    dispose = render(() => (
      <ActiveLayoutSelect layouts={[layout("alpha", "Alpha")]} activeId={null} onChange={onChange} />
    ), root);

    const select = root.querySelector<HTMLSelectElement>("select")!;
    select.dispatchEvent(new Event("pointerdown", { bubbles: true }));
    select.value = "alpha";
    select.dispatchEvent(new Event("change", { bubbles: true }));

    expect(startViewTransition).not.toHaveBeenCalled();
    expect(onChange).toHaveBeenCalledWith("alpha");
  });

  it("does not let a pending pointer transition overwrite a newer keyboard choice", () => {
    const root = document.createElement("div");
    document.body.append(root);
    const onChange = vi.fn();
    let pendingUpdate: (() => void) | undefined;
    const skipTransition = vi.fn();
    const startViewTransition = vi.fn((callback: () => void) => {
      pendingUpdate = callback;
      return { skipTransition };
    });
    detachTransitionRoot = attachWorkspaceTransitionRoot({ startViewTransition } as unknown as HTMLElement);
    dispose = render(() => (
      <ActiveLayoutSelect
        layouts={[layout("alpha", "Alpha"), layout("bravo", "Bravo")]}
        activeId={null}
        onChange={onChange}
      />
    ), root);

    const select = root.querySelector<HTMLSelectElement>("select")!;
    select.dispatchEvent(new Event("pointerdown", { bubbles: true }));
    select.value = "alpha";
    select.dispatchEvent(new Event("change", { bubbles: true }));

    select.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }));
    select.value = "bravo";
    select.dispatchEvent(new Event("change", { bubbles: true }));
    expect(onChange).toHaveBeenLastCalledWith("bravo");
    expect(skipTransition).toHaveBeenCalledOnce();
    expect(skipTransition.mock.invocationCallOrder[0]).toBeLessThan(onChange.mock.invocationCallOrder[0]);

    pendingUpdate!();
    expect(onChange).toHaveBeenLastCalledWith("bravo");
  });

  it("does not let an earlier pointer transition overwrite a newer pointer choice", () => {
    const root = document.createElement("div");
    document.body.append(root);
    const onChange = vi.fn();
    const pendingUpdates: Array<() => void> = [];
    const startViewTransition = vi.fn((update: () => void) => {
      pendingUpdates.push(update);
      return {};
    });
    detachTransitionRoot = attachWorkspaceTransitionRoot({ startViewTransition } as unknown as HTMLElement);
    dispose = render(() => (
      <ActiveLayoutSelect
        layouts={[layout("alpha", "Alpha"), layout("bravo", "Bravo")]}
        activeId={null}
        onChange={onChange}
      />
    ), root);

    const select = root.querySelector<HTMLSelectElement>("select")!;
    select.dispatchEvent(new Event("pointerdown", { bubbles: true }));
    select.value = "alpha";
    select.dispatchEvent(new Event("change", { bubbles: true }));
    select.value = "bravo";
    select.dispatchEvent(new Event("change", { bubbles: true }));

    expect(startViewTransition).toHaveBeenCalledTimes(2);
    pendingUpdates[1]();
    pendingUpdates[0]();

    expect(onChange).toHaveBeenCalledOnce();
    expect(onChange).toHaveBeenCalledWith("bravo");
  });

  it("applies keyboard-driven layout changes immediately", () => {
    const root = document.createElement("div");
    document.body.append(root);
    const onChange = vi.fn();
    const startViewTransition = vi.fn();
    detachTransitionRoot = attachWorkspaceTransitionRoot({ startViewTransition } as unknown as HTMLElement);
    dispose = render(() => (
      <ActiveLayoutSelect layouts={[layout("alpha", "Alpha")]} activeId={null} onChange={onChange} />
    ), root);

    const select = root.querySelector<HTMLSelectElement>("select")!;
    select.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }));
    select.value = "alpha";
    select.dispatchEvent(new Event("change", { bubbles: true }));

    expect(startViewTransition).not.toHaveBeenCalled();
    expect(onChange).toHaveBeenCalledWith("alpha");
  });

  it("transitions a pointer choice of the empty fallback after keyboard input", () => {
    const root = document.createElement("div");
    document.body.append(root);
    const onChange = vi.fn();
    let update: (() => void) | undefined;
    const startViewTransition = vi.fn((callback: () => void) => { update = callback; });
    detachTransitionRoot = attachWorkspaceTransitionRoot({ startViewTransition } as unknown as HTMLElement);
    dispose = render(() => (
      <ActiveLayoutSelect layouts={[layout("alpha", "Alpha")]} activeId="alpha" onChange={onChange} />
    ), root);

    const select = root.querySelector<HTMLSelectElement>("select")!;
    select.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }));
    select.closest("label")!.dispatchEvent(new Event("pointerdown", { bubbles: true }));
    select.value = "";
    select.dispatchEvent(new Event("change", { bubbles: true }));

    expect(startViewTransition).toHaveBeenCalledOnce();
    expect(onChange).not.toHaveBeenCalled();
    update!();
    expect(onChange).toHaveBeenCalledExactlyOnceWith(null);
  });

  it("keeps showing the active layout when its document is replaced", () => {
    const [layouts, setLayouts] = createSignal([layout("alpha", "Alpha")]);
    dispose = render(() => <ActiveLayoutSelect layouts={layouts()} activeId="alpha" onChange={() => undefined} />, document.body);
    const select = document.querySelector("select")!;
    expect(select.value).toBe("alpha");
    setLayouts([layout("alpha", "Alpha again")]);
    expect(select.value).toBe("alpha");
  });
});
