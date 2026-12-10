// @vitest-environment jsdom
import { render } from "solid-js/web";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { LayoutDocument } from "../../host";
import { ActiveLayoutSelect } from "./ActiveLayoutSelect";

function layout(id: string, name: string | null): LayoutDocument {
  return {
    spec: {
      format: 1,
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

  afterEach(() => {
    dispose?.();
    dispose = undefined;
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
});
