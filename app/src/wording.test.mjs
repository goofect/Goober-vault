import { readdirSync, readFileSync } from "node:fs";
import { parse } from "@babel/parser";
import { describe, expect, it } from "vitest";

// Interface text says "relation," "type," and "property" (REQ-WRK-26).
const BANNED = /predicate|ontology|facet|assertion/i;
const SPOKEN = new Set(["aria-label", "title", "placeholder"]);

function children(node) {
  return Object.values(node).flatMap((value) => (Array.isArray(value) ? value : [value]))
    .filter((value) => typeof value?.type === "string");
}

/** Every string inside an attribute's value, including template literal parts. */
function strings(node) {
  if (node.type === "StringLiteral") return [node.value];
  if (node.type === "TemplateElement") return [node.value.raw];
  return children(node).flatMap(strings);
}

/** Text between tags, and the words in aria-label, title, and placeholder attributes. */
function shownText(node) {
  if (node.type === "JSXText") return [node.value];
  if (node.type === "JSXAttribute" && node.name.type === "JSXIdentifier" && SPOKEN.has(node.name.name)) {
    return node.value ? strings(node.value) : [];
  }
  return children(node).flatMap(shownText);
}

function read(path) {
  return parse(readFileSync(path, "utf8"), { sourceType: "module", plugins: ["typescript", "jsx"] });
}

describe("interface wording", () => {
  it("never shows the words predicate, ontology, facet, or assertion", () => {
    const files = readdirSync("src/features", { recursive: true, encoding: "utf8" })
      .filter((file) => file.endsWith(".tsx") && !file.endsWith(".test.tsx"));
    expect(files.length).toBeGreaterThan(20);
    const offending = files.flatMap((file) => shownText(read(`src/features/${file}`))
      .filter((text) => BANNED.test(text))
      .map((text) => `${file}: ${text.trim()}`));
    expect(offending).toEqual([]);
  });
});
