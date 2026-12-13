// @vitest-environment jsdom
import { render } from "solid-js/web";
import { afterEach, describe, expect, it } from "vitest";
import type { FormulaDiagnostic } from "../../host";
import { RuleDiagnostics } from "./RuleDiagnostics";

describe("RuleDiagnostics", () => {
  let root: HTMLDivElement | undefined;
  let dispose: (() => void) | undefined;

  afterEach(() => {
    dispose?.();
    root?.remove();
    dispose = undefined;
    root = undefined;
  });

  it("shows severity in text and announces each non-blocking issue", () => {
    const diagnostics: FormulaDiagnostic[] = [
      {
        code: "rule_evaluation_failed",
        message: "Rule 'unknown' did not apply: unknown property 'statuz'",
        severity: "warning",
      },
      {
        code: "empty_task_rollup",
        message: "task_progress is null because this entity has no counted tasks",
        severity: "info",
      },
    ];
    root = document.createElement("div");
    document.body.append(root);
    dispose = render(() => <RuleDiagnostics diagnostics={diagnostics} />, root);

    const list = root.querySelector('[aria-label="Rule diagnostics"]');
    expect(list?.getAttribute("role")).toBe("status");
    expect(list?.getAttribute("aria-live")).toBe("polite");
    expect(list?.textContent).toContain("Warning");
    expect(list?.textContent).toContain("Info");
    expect(list?.textContent).toContain("unknown property 'statuz'");
  });
});
