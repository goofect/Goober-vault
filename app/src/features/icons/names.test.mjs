import { readdirSync, readFileSync } from "node:fs";
import { parse } from "@babel/parser";
import { describe, expect, it } from "vitest";

// A button that shows only a picture still has a name for a screen reader and the tooltip.

const nodes = (node) => Object.values(node).flatMap((value) => (Array.isArray(value) ? value : [value]))
  .filter((value) => typeof value?.type === "string");
const tag = (element) => element.openingElement.name.name ?? "";
const named = (element) => element.openingElement.attributes.some((attribute) =>
  attribute.type === "JSXSpreadAttribute" || ["aria-label", "aria-labelledby", "title"].includes(attribute.name.name));

/** Could anything inside be read as words? Text and computed values count; icons do not. */
function hasWords(node) {
  if (node.type === "JSXText") return node.value.trim() !== "";
  if (node.type === "JSXExpressionContainer") {
    const inside = node.expression;
    if (inside.type === "JSXEmptyExpression") return false;
    return inside.type === "JSXElement" || inside.type === "JSXFragment" ? hasWords(inside) : true;
  }
  if (node.type === "JSXFragment") return node.children.some(hasWords);
  if (node.type !== "JSXElement") return false;
  const name = tag(node);
  if (/Icon$|^svg$|^Dynamic$/.test(name)) return false;
  // A component such as <Show> may draw words from its props or children.
  if (name === "Show") return node.children.some(hasWords);
  return node.children.length === 0 ? /^[A-Z]/.test(name) : node.children.some(hasWords);
}

function nameless(source) {
  const found = [];
  const walk = (node) => {
    if (node.type === "JSXElement" && tag(node) === "button" && !named(node) && !node.children.some(hasWords)) {
      found.push(node.loc.start.line);
    }
    nodes(node).forEach(walk);
  };
  walk(parse(source, { sourceType: "module", plugins: ["typescript", "jsx"] }));
  return found;
}

describe("accessible names", () => {
  it("finds a button that shows only a picture and has no name", () => {
    expect(nameless("const a = <button><CloseIcon aria-hidden=\"true\" /></button>;")).toEqual([1]);
    expect(nameless("const a = <button><Show when={x} fallback={<A />}><FillIcon /></Show></button>;")).toEqual([1]);
    expect(nameless("const a = <button aria-label=\"Close\"><CloseIcon /></button>;")).toEqual([]);
    expect(nameless("const a = <button><CloseIcon />Close</button>;")).toEqual([]);
    expect(nameless("const a = <button>{item.label}</button>;")).toEqual([]);
  });

  it("gives every picture-only button a name", () => {
    const files = readdirSync("src", { recursive: true, encoding: "utf8" })
      .filter((file) => /\.tsx$/.test(file) && !/\.test\.tsx$/.test(file));
    expect(files.length).toBeGreaterThan(40);
    expect(files.flatMap((file) => nameless(readFileSync(`src/${file}`, "utf8")).map((line) => `${file}:${line}`))).toEqual([]);
  });
});
