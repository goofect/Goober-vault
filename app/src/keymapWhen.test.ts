import { describe, expect, it } from "vitest";
import { keymapSpecificity, matchesKeymapWhen } from "./keymapWhen";

describe("keymap when expressions", () => {
  const context = {
    panel: "editor",
    has_active_note: true,
    editor_mode: "live_preview",
    is_dirty: false,
    has_selection: true,
    schema: "item",
  };

  it("evaluates comparisons, boolean operators, negation, and parentheses", () => {
    expect(matchesKeymapWhen("panel == 'editor' && has_active_note", context)).toBe(true);
    expect(matchesKeymapWhen("schema != 'item' || !is_dirty", context)).toBe(true);
    expect(matchesKeymapWhen("!(panel == 'editor' || has_selection)", context)).toBe(false);
  });

  it("counts atomic terms regardless of negation and parentheses", () => {
    expect(keymapSpecificity(null)).toBe(0);
    expect(keymapSpecificity("!(panel == 'editor') || has_selection && !is_dirty")).toBe(3);
  });

  it("rejects unsupported names, operators, types, and malformed syntax", () => {
    expect(keymapSpecificity("modal")).toBeNull();
    expect(keymapSpecificity("panel == true")).toBeNull();
    expect(keymapSpecificity("panel ~= 'editor'")).toBeNull();
    expect(keymapSpecificity("has_active_note &&")).toBeNull();
    expect(matchesKeymapWhen("schema == 'item'", { ...context, schema: undefined })).toBe(false);
  });
});
