import type { EffectiveProperty, MetadataDiagnostic } from "../../host";

type DiagnosticLevel = "error" | "warning" | "info";
type PaneMetadataDiagnostic = Omit<MetadataDiagnostic, "severity" | "source">
  & { severity?: DiagnosticLevel | null; source?: string | null };

export interface PaneDiagnostic {
  key: string;
  diagnostic: PaneMetadataDiagnostic;
}

export interface PaneDiagnosticCount {
  severity: "error" | "warning";
  label: string;
  count: number;
}

export function collectPaneDiagnostics(properties: readonly EffectiveProperty[]): PaneDiagnostic[] {
  return properties.flatMap((property) => property.diagnostics.map((diagnostic) => ({
    key: property.key,
    diagnostic,
  })));
}

/** Info stays in the inspector. Pane headers summarize only warnings and errors. */
export function paneDiagnosticCounts(diagnostics: readonly PaneDiagnostic[]): PaneDiagnosticCount[] {
  const errors = diagnostics.filter(({ diagnostic }) => diagnostic.severity === "error").length;
  const warnings = diagnostics.filter(({ diagnostic }) => diagnostic.severity === "warning").length;
  const counts: PaneDiagnosticCount[] = [
    { severity: "error", label: "Error", count: errors },
    { severity: "warning", label: "Warning", count: warnings },
  ];
  return counts.filter(({ count }) => count > 0);
}

export function diagnosticSeverityLabel(severity: DiagnosticLevel | null | undefined): string {
  if (!severity) return "Diagnostic";
  return severity[0]!.toUpperCase() + severity.slice(1);
}
