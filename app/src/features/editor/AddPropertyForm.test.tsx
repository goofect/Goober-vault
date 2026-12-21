// @vitest-environment jsdom
import { render } from "solid-js/web";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AddPropertyForm, propertyNameProblem, propertyValue } from "./AddPropertyForm";

describe("propertyValue", () => {
  it("turns what was typed into a value of the chosen type", () => {
    expect(propertyValue("text", " Alpha ")).toEqual({ ok: true, value: "Alpha" });
    expect(propertyValue("number", "3")).toEqual({ ok: true, value: 3 });
    expect(propertyValue("boolean", "yes")).toEqual({ ok: true, value: true });
    expect(propertyValue("boolean", "no")).toEqual({ ok: true, value: false });
    expect(propertyValue("date", "2026-12-21")).toEqual({ ok: true, value: "2026-12-21" });
    expect(propertyValue("link", "Bravo")).toEqual({ ok: true, value: "[[Bravo]]" });
    expect(propertyValue("link", "[[Bravo]]")).toEqual({ ok: true, value: "[[Bravo]]" });
    expect(propertyValue("list", "a, b")).toEqual({ ok: true, value: ["a", "b"] });
    expect(propertyValue("list", "")).toEqual({ ok: true, value: [] });
  });

  it("explains values that do not fit the chosen type", () => {
    for (const [type, text] of [
      ["number", "x"],
      ["number", ""],
      ["boolean", "maybe"],
      ["date", "tomorrow"],
      ["date", "2026-13-40"],
      ["link", ""],
      ["link", "[[a]] [[b]]"],
    ] as const) {
      const result = propertyValue(type, text);
      expect(result.ok, `${type} ${text}`).toBe(false);
      if (!result.ok) expect(result.message.length).toBeGreaterThan(0);
    }
  });
});

describe("AddPropertyForm", () => {
  let dispose: (() => void) | undefined;
  afterEach(() => {
    dispose?.();
    dispose = undefined;
    document.body.replaceChildren();
  });

  function mount(props: { existing?: string[]; disabled?: boolean; onAdd?: (key: string, value: unknown) => Promise<boolean> }) {
    const onAdd = props.onAdd ?? vi.fn().mockResolvedValue(true);
    const root = document.createElement("div");
    document.body.append(root);
    dispose = render(() => (
      <AddPropertyForm existing={props.existing ?? []} disabled={props.disabled ?? false} onAdd={onAdd} />
    ), root);
    return { root, onAdd: onAdd as ReturnType<typeof vi.fn> };
  }
  const field = (root: HTMLElement, label: string) => root.querySelector<HTMLInputElement & HTMLSelectElement>(`[aria-label="${label}"]`)!;
  function type(element: HTMLInputElement | HTMLSelectElement, value: string) {
    element.value = value;
    element.dispatchEvent(new Event("input", { bubbles: true }));
    element.dispatchEvent(new Event("change", { bubbles: true }));
  }
  const submit = (root: HTMLElement) => root.querySelector("form")!.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
  const flush = () => new Promise((resolve) => setTimeout(resolve, 0));

  it("defaults the type to Text and adds the typed value", async () => {
    const { root, onAdd } = mount({});
    expect(field(root, "Property type").value).toBe("text");
    type(field(root, "Property name"), "owner");
    type(field(root, "Property value"), "Alpha");
    submit(root);
    await flush();
    expect(onAdd).toHaveBeenCalledWith("owner", "Alpha");
    expect(field(root, "Property name").value).toBe("");
  });

  it("sends the value in the chosen type", async () => {
    const { root, onAdd } = mount({});
    type(field(root, "Property type"), "number");
    type(field(root, "Property name"), "count");
    type(field(root, "Property value"), "3");
    submit(root);
    await flush();
    expect(onAdd).toHaveBeenCalledWith("count", 3);
  });

  it("refuses bad names without calling onAdd", async () => {
    for (const name of ["", "owner", "a:b", "a[b", "a]b"]) {
      const { root, onAdd } = mount({ existing: ["Owner"] });
      type(field(root, "Property name"), name);
      submit(root);
      await flush();
      expect(root.querySelector('[role="alert"]')?.textContent, JSON.stringify(name)).toBeTruthy();
      expect(onAdd).not.toHaveBeenCalled();
      dispose?.();
      document.body.replaceChildren();
    }
  });

  it("names a line break as a bad name", () => {
    expect(propertyNameProblem("a\nb", [])).toBeTruthy();
    expect(propertyNameProblem("a\rb", [])).toBeTruthy();
    expect(propertyNameProblem("owner", ["Owner"])).toBeTruthy();
    expect(propertyNameProblem("group", ["Owner"])).toBeUndefined();
  });

  it("refuses a value that does not fit its type", async () => {
    const { root, onAdd } = mount({});
    type(field(root, "Property type"), "number");
    type(field(root, "Property name"), "count");
    type(field(root, "Property value"), "x");
    submit(root);
    await flush();
    expect(root.querySelector('[role="alert"]')?.textContent).toBeTruthy();
    expect(onAdd).not.toHaveBeenCalled();
  });

  it("keeps what was typed when the add fails", async () => {
    const { root, onAdd } = mount({ onAdd: vi.fn().mockResolvedValue(false) });
    type(field(root, "Property name"), "owner");
    type(field(root, "Property value"), "Alpha");
    submit(root);
    await flush();
    expect(onAdd).toHaveBeenCalledTimes(1);
    expect(field(root, "Property name").value).toBe("owner");
    expect(field(root, "Property value").value).toBe("Alpha");
  });

  it("is disabled in a read-only vault", async () => {
    const { root, onAdd } = mount({ disabled: true });
    for (const control of root.querySelectorAll<HTMLInputElement | HTMLSelectElement | HTMLButtonElement>("input, select, button")) {
      expect(control.disabled).toBe(true);
    }
    submit(root);
    await flush();
    expect(onAdd).not.toHaveBeenCalled();
  });
});
