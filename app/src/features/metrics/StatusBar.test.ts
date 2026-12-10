import { describe, expect, it } from "vitest";
import type { Diagnostic, KeymapDiagnostic } from "../../host";
import { diagnosticsSummary, identityRecoveryIssue, keymapDiagnosticsSummary } from "./StatusBar";

const issue = (kind: Diagnostic["kind"]): Diagnostic => ({ path: "a.md", kind, message: "" });

describe("diagnosticsSummary", () => {
  it("counts downloads apart and never hides problems behind them", () => {
    expect(diagnosticsSummary([issue("downloading"), issue("conflict_copy")])).toBe(
      "1 downloading · 1 problem in the vault",
    );
    expect(diagnosticsSummary([issue("downloading")])).toBe("1 downloading");
    expect(diagnosticsSummary([issue("not_utf8"), issue("symlink")])).toBe("2 problems in the vault");
  });
});

describe("keymap diagnostics", () => {
  it("summarizes conflicts and invalid bindings for the status bar", () => {
    const issue: KeymapDiagnostic = { path: "/mod+p", code: "keymap_chord_conflict", message: "Later binding wins." };
    expect(keymapDiagnosticsSummary([issue])).toBe("1 keymap diagnostic");
    expect(keymapDiagnosticsSummary([issue, issue])).toBe("2 keymap diagnostics");
  });
});

describe("identity recovery banner", () => {
  it("offers identity recovery only for a read-only vault with an identity diagnostic", () => {
    const invalid = issue("invalid_vault_identity");
    expect(identityRecoveryIssue(true, [invalid])).toBe(invalid);
    expect(identityRecoveryIssue(false, [invalid])).toBeNull();
    expect(identityRecoveryIssue(true, [issue("read_only_vault")])).toBeNull();
  });
});
