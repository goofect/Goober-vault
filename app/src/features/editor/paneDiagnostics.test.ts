import { describe, expect, it } from "vitest";
import type { EffectiveProperty } from "../../host";
import { collectPaneDiagnostics, diagnosticSeverityLabel, paneDiagnosticCounts } from "./paneDiagnostics";

type PropertyWithSeverity = EffectiveProperty & {
  diagnostics: Array<EffectiveProperty["diagnostics"][number] & { severity?: "error" | "warning" | "info" | null }>;
};

const property = (key: string, severities: ("error" | "warning" | "info" | null)[]): PropertyWithSeverity => ({
  key,
  value_type: "text",
  value: null,
  source: null,
  source_block_id: null,
  origin: "line",
  axis: null,
  inheritance_depth: 0,
  conflicted: false,
  diagnostics: severities.map((severity) => ({
    code: "validation",
    message: `${severity ?? "unclassified"} message`,
    block_id: null,
    span: null,
    source: null,
    severity,
  })),
});

describe("pane diagnostics", () => {
  it("aggregates error and warning counts while keeping info out of the pane header", () => {
    const diagnostics = collectPaneDiagnostics([
      property("status", ["error", "warning", "info", null]),
      property("owner", ["warning"]),
    ]);

    expect(paneDiagnosticCounts(diagnostics)).toEqual([
      { severity: "error", label: "Error", count: 1 },
      { severity: "warning", label: "Warning", count: 2 },
    ]);
  });

  it("gives unclassified inspector diagnostics a text label", () => {
    expect(diagnosticSeverityLabel(null)).toBe("Diagnostic");
    expect(diagnosticSeverityLabel("info")).toBe("Info");
  });
});
