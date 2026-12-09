import { describe, expect, it } from "vitest";
import type { Diagnostic } from "../../host";
import { diagnosticsSummary, identityRecoveryIssue } from "./StatusBar";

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

describe("identity recovery banner", () => {
  it("offers identity recovery only for a read-only vault with an identity diagnostic", () => {
    const invalid = issue("invalid_vault_identity");
    expect(identityRecoveryIssue(true, [invalid])).toBe(invalid);
    expect(identityRecoveryIssue(false, [invalid])).toBeNull();
    expect(identityRecoveryIssue(true, [issue("read_only_vault")])).toBeNull();
  });
});
