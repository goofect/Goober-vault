import { describe, expect, it } from "vitest";
import { keymapSpecificity, matchesKeymapWhen } from "./keymapWhen";

describe("keymap when clauses", () => {
  const context = {
    panel: "editor",
    schema: "item",
    selection: true,
    dirty: false,
    clean: true,
  };

  it("matches each D120 atom and its negation", () => {
    expect(matchesKeymapWhen("panel:editor", context)).toBe(true);
    expect(matchesKeymapWhen("selection && clean && schema:item", context)).toBe(true);
    expect(matchesKeymapWhen("!dirty && !panel:record", context)).toBe(true);
    expect(matchesKeymapWhen("dirty", context)).toBe(false);
  });

  it("counts joined atoms for specificity", () => {
    expect(keymapSpecificity(null)).toBe(0);
    expect(keymapSpecificity("panel:editor && !dirty && schema:item")).toBe(3);
    expect(keymapSpecificity("selection")).toBe(1);
  });

  it("rejects old expressions, unknown atoms, and malformed clauses", () => {
    for (const clause of [
      "has_active_note",
      "panel == 'editor'",
      "selection || dirty",
      "(dirty)",
      "!!dirty",
      "selection &&",
      "panel:",
      "modal",
    ]) {
      expect(keymapSpecificity(clause), clause).toBeNull();
      expect(matchesKeymapWhen(clause, context), clause).toBe(false);
    }
    expect(matchesKeymapWhen("schema:entry", { ...context, schema: undefined })).toBe(false);
  });
});
