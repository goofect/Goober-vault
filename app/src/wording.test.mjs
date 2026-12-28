import { readdirSync, readFileSync } from "node:fs";
import { parse } from "@babel/parser";
import { describe, expect, it } from "vitest";

// Interface text says "relation", "type" and "property" (REQ-WRK-25). The rulebook's
// internal words are the ones listed here. A file name or a CSS class that holds one
// (predicates.json, cm-lp-facet) is not one of them.
const BANNED = /(?<![\w-])(predicate|ontolog(y|ie)|facet|assertion|epistemic)s?(?![\w-]|\.json)/i;
const SPOKEN = new Set(["aria-label", "title", "placeholder", "alt", "label"]);

function children(node) {
  return Object.values(node).flatMap((value) => (Array.isArray(value) ? value : [value]))
    .filter((value) => typeof value?.type === "string");
}

/** Strings a person may read: all text between tags and in spoken attributes, and any
 *  other string that reads as words (it has a space, or starts with a capital). A lone
 *  lowercase word elsewhere is a key, a command name or a class. */
function shownText(node, spoken = false) {
  if (node.type === "JSXText") return [node.value];
  if (node.type === "StringLiteral" || node.type === "TemplateElement") {
    const text = node.type === "StringLiteral" ? node.value : node.value.raw;
    return spoken || /\s|^[A-Z]/.test(text) ? [text] : [];
  }
  const inSpoken = spoken || (node.type === "JSXAttribute" && SPOKEN.has(node.name.name));
  return children(node).flatMap((child) => shownText(child, inSpoken));
}

const offending = (source) => shownText(parse(source, { sourceType: "module", plugins: ["typescript", "jsx"] }))
  .filter((text) => BANNED.test(text))
  .map((text) => text.trim());

describe("interface wording", () => {
  it("finds an internal word wherever a person would read it", () => {
    expect(offending('const a = <label title={"predicate"}>Facet</label>;')).toEqual(["predicate", "Facet"]);
    expect(offending('setState("notice", "Choose a predicate.");')).toEqual(["Choose a predicate."]);
    expect(offending('const b = `${n} assertions`; const c = ok ? "Ontology" : "";')).toEqual(["assertions", "Ontology"]);
    expect(offending('setMember("predicate", el("div", "cm-lp-facet cm-x")); read("Fix predicates.json first");')).toEqual([]);
  });

  it("never shows the words predicate, ontology, facet, assertion or epistemic", () => {
    const files = readdirSync("src", { recursive: true, encoding: "utf8" })
      .filter((file) => /\.tsx?$/.test(file) && !/\.(test|d)\.tsx?$|host[\\/]bindings/.test(file));
    expect(files.length).toBeGreaterThan(80);
    const found = files.flatMap((file) => offending(readFileSync(`src/${file}`, "utf8")).map((text) => `${file}: ${text}`));
    expect(found).toEqual([]);
  }, 30_000); // it parses every source file, slow on a loaded machine
});
