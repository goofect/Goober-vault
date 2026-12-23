// @vitest-environment jsdom
import { afterEach, expect, it } from "vitest";
import { applyIconNames, iconNamesShown, toggleIconNames } from "./iconNames";

afterEach(() => {
  localStorage.clear();
  applyIconNames();
});

it("starts off, and remembers on this device that names were turned on", () => {
  const root = document.documentElement;
  applyIconNames();
  expect([iconNamesShown(), root.hasAttribute("data-icon-names")]).toEqual([false, false]);
  expect(toggleIconNames()).toBe(true);
  root.removeAttribute("data-icon-names");
  applyIconNames();
  expect(root.hasAttribute("data-icon-names")).toBe(true);
  expect(toggleIconNames()).toBe(false);
  expect(root.hasAttribute("data-icon-names")).toBe(false);
});
