// @vitest-environment node
import { markdown, markdownLanguage } from "@codemirror/lang-markdown";
import { ensureSyntaxTree } from "@codemirror/language";
import { EditorState } from "@codemirror/state";
import { beforeEach, describe, expect, it } from "vitest";
import { previewOf } from "./livePreview";
import { obsidianMarkdown } from "./markdownSyntax";
import { cleaned, openingAttributes, requestClean, resetSanitizeCache } from "./sanitize";

/** Stands in for the Rust sanitiser: drops `on…` attributes. */
const calls: string[][] = [];
const fake = async (fragments: string[]) => {
  calls.push(fragments);
  return fragments.map((f) => f.replace(/\s+on\w+="[^"]*"/g, ""));
};

function spanAttributes(doc: string) {
  const state = EditorState.create({ doc, extensions: [markdown({ base: markdownLanguage, extensions: obsidianMarkdown })] });
  ensureSyntaxTree(state, doc.length, 5000);
  const out: Record<string, string>[] = [];
  previewOf(state, []).between(0, doc.length, (_f, _t, deco) => {
    if (deco.spec.tagName === "span") out.push(deco.spec.attributes);
  });
  return out;
}

describe("sanitised note HTML", () => {
  beforeEach(() => {
    resetSanitizeCache();
    calls.length = 0;
  });

  it("asks the host once per tick and caches the answers", async () => {
    const got: (string | null)[] = [];
    requestClean(fake, "<b onclick=\"x\">a</b>", (h) => got.push(h));
    requestClean(fake, "<i>b</i>", (h) => got.push(h));
    requestClean(fake, "<i>b</i>", (h) => got.push(h));
    await new Promise((r) => setTimeout(r, 0));
    expect(calls).toEqual([["<b onclick=\"x\">a</b>", "<i>b</i>"]]);
    expect(got).toEqual(["<b>a</b>", "<i>b</i>", "<i>b</i>"]);
    expect(cleaned("<i>b</i>")).toBe("<i>b</i>");
  });

  it("answers null when the host fails", async () => {
    let got: string | null | undefined;
    requestClean(() => Promise.reject(new Error("no")), "<b>a</b>", (h) => (got = h));
    await new Promise((r) => setTimeout(r, 0));
    expect(got).toBeNull();
    expect(cleaned("<b>a</b>")).toBeUndefined();
  });

  it("reads the cleaned opening tag's attributes", () => {
    expect(openingAttributes('<span style="color:red" title="a &amp; &quot;b&quot;"></span>', "span")).toEqual({ style: "color:red", title: 'a & "b"' });
    expect(openingAttributes("", "span")).toEqual({});
  });

  it("draws inline tags without attributes until they are cleaned, then with the cleaned ones", async () => {
    const doc = '<span style="color:red" onclick="x">red</span>';
    expect(spanAttributes(doc)[0]).toEqual({ class: "cm-lp-html cm-lp-html-span" });
    requestClean(fake, '<span style="color:red" onclick="x"></span>', () => {});
    await new Promise((r) => setTimeout(r, 0));
    expect(spanAttributes(doc)[0]).toEqual({ style: "color:red", class: "cm-lp-html cm-lp-html-span" });
  });
});
