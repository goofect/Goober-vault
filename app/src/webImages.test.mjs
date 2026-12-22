import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

// The window itself refuses web images, whatever draws them: CSS backgrounds included.
const csp = JSON.parse(readFileSync("src-tauri/tauri.conf.json", "utf8")).app.security.csp;
const directive = (name) => csp.split(";").map((part) => part.trim().split(/\s+/)).find(([first]) => first === name)?.slice(1);

describe("the content security policy (REQ-EDT-22)", () => {
  it("lets images load only from the app and the vault", () => {
    // Tauri's own schemes, as each platform spells them.
    const local = /^('self'|data:|blob:|(asset|vault-image|library-asset):|http:\/\/(asset|vault-image|library-asset)\.localhost)$/;
    expect(directive("img-src").filter((source) => !local.test(source))).toEqual([]);
    expect(directive("default-src")).not.toContain("https:");
    expect(directive("media-src")).toBeUndefined();
  });
});
