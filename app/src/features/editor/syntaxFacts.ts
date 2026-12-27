// The facts the editor's parser finds in a note: links, tags, block IDs, headings and
// callouts. The core finds the same facts with comrak (crates/core/src/markdown.rs,
// `syntax_facts`), and both are tested against spec/obsidian-syntax.json, so the editor
// and the index cannot drift apart on what a note links to or is tagged with.

import { markdownLanguage } from "@codemirror/lang-markdown";
import { Text } from "@codemirror/state";
import type { SyntaxNode, Tree } from "@lezer/common";
import type { MarkdownParser } from "@lezer/markdown";
import { obsidianMarkdown } from "./markdownSyntax";
import { readFrontMatter } from "./properties";
import { splitRelation } from "./typedLink";

export type LinkKind = "wikilink" | "embed" | "markdown";

export interface SyntaxFacts {
  links: [LinkKind, string][];
  /** The relation and target of each `[[name:: target]]` link. */
  relations: [string, string][];
  tags: string[];
  blockIds: [string, string][];
  headings: [number, string][];
  callouts: string[];
}

const parser = (markdownLanguage.parser as MarkdownParser).configure(obsidianMarkdown);

/** A URL with a scheme (`https:`, `mailto:`), as opposed to a path in the vault. */
export function isExternal(url: string): boolean {
  const colon = url.indexOf(":");
  const slash = url.indexOf("/");
  return colon >= 0 && (slash < 0 || colon < slash);
}

const CALLOUT = /^\[!([A-Za-z0-9_-]+)\]/;

/** The kind of an addressable block, named as the core names it. */
function blockKind(node: SyntaxNode, source: string): string | null {
  const name = node.name;
  if (/^(ATX|Setext)Heading\d$/.test(name)) return "heading";
  switch (name) {
    case "Paragraph":
      return "paragraph";
    case "ListItem":
      return "list_item";
    case "BulletList":
    case "OrderedList":
      return "list";
    case "FencedCode":
    case "CodeBlock":
      return "code";
    case "Blockquote":
      return calloutType(node, source) ? "callout" : "quote";
    case "Table":
      return "table";
    case "HTMLBlock":
      return "html";
    case "HorizontalRule":
      return "rule";
    case "MathBlock":
      return "math";
    case "FootnoteDefinition":
      return "footnote";
    default:
      return null;
  }
}

/** Top-level blocks and list items can carry a block ID. */
function addressable(node: SyntaxNode, source: string): boolean {
  if (!blockKind(node, source)) return false;
  return node.name === "ListItem" || node.parent?.name === "Document";
}

function calloutType(quote: SyntaxNode, source: string): string | null {
  let depth = 0;
  for (let p: SyntaxNode | null = quote; p; p = p.parent) if (p.name === "Blockquote") depth++;
  let line = source.slice(quote.from, source.indexOf("\n", quote.from) >>> 0 || undefined);
  for (let i = 0; i < depth; i++) line = line.replace(/^[ \t]*>[ \t]?/, "");
  const m = CALLOUT.exec(line);
  return m ? m[1].toLowerCase() : null;
}

/** Inline text of a node with its markup left out, as the core's `inline_text`. */
function plainText(node: SyntaxNode, source: string): string {
  let out = "";
  let at = node.from;
  for (let c = node.firstChild; c; c = c.nextSibling) {
    out += source.slice(at, c.from);
    at = c.to;
    if (/Mark$/.test(c.name) || c.name === "BlockId" || c.name === "URL" || c.name === "LinkTitle" || c.name === "LinkLabel") continue;
    if (c.name === "WikilinkTarget" && c.parent?.getChild("WikilinkAlias")) continue;
    out += plainText(c, source);
  }
  return out + source.slice(at, node.to);
}

/** In the text of a link that goes somewhere. A bracketed "[#tag]" with no URL is not a
 *  link in Obsidian or comrak, though Lezer names it one. */
function inLink(node: SyntaxNode): boolean {
  for (let p = node.parent; p; p = p.parent) if ((p.name === "Link" || p.name === "Image") && p.getChild("URL")) return true;
  return false;
}

/** Where each tag starts in `source`, for text drawn apart from the document (table cells). */
export function tagStarts(source: string): Set<number> {
  const starts = new Set<number>();
  parser.parse(source).iterate({
    enter(ref) {
      if (ref.name === "Tag" && !inLink(ref.node)) starts.add(ref.from);
    },
  });
  return starts;
}

export function syntaxFacts(source: string, tree: Tree = parser.parse(source)): SyntaxFacts {
  const facts: SyntaxFacts = { links: [], relations: [], tags: [], blockIds: [], headings: [], callouts: [] };
  const fm = readFrontMatter(Text.of(source.split("\n")))?.end ?? 0;
  const text = (n: { from: number; to: number }) => source.slice(n.from, n.to);

  tree.iterate({
    enter(ref) {
      const node = ref.node;
      if (node.name === "Document") return;
      if (node.from < fm) return false;
      switch (node.name) {
        case "Wikilink":
        case "Embed": {
          const target = node.getChild("WikilinkTarget");
          if (target) facts.links.push([node.name === "Embed" ? "embed" : "wikilink", text(target).trim()]);
          const relation = node.getChild("WikilinkRelation");
          if (relation && target) facts.relations.push([splitRelation(text({ from: relation.from, to: target.to })).relation!, text(target).trim()]);
          return false;
        }
        case "Link":
        case "Image": {
          const url = node.getChild("URL");
          if (!url) return;
          const href = text(url).replace(/^<(.*)>$/, "$1");
          if (isExternal(href) || (node.name === "Link" && href.startsWith("#"))) return;
          facts.links.push([node.name === "Image" ? "embed" : "markdown", href]);
          return;
        }
        case "Tag":
          if (!inLink(node)) facts.tags.push(text(node).slice(1));
          return false;
        case "BlockId": {
          const para = node.parent;
          let owner: SyntaxNode | null = null;
          // Alone in its paragraph: it names the block just above.
          if (para?.name === "Paragraph" && /^\s*$/.test(source.slice(para.from, node.from)) && para.parent?.name === "Document") {
            owner = para.prevSibling;
          } else {
            for (let p = node.parent; p && !owner; p = p.parent) if (addressable(p, source)) owner = p;
          }
          const kind = owner && addressable(owner, source) ? blockKind(owner, source) : null;
          if (kind) facts.blockIds.push([text(node).slice(1), kind]);
          return false;
        }
        case "Blockquote": {
          const type = calloutType(node, source);
          if (type) facts.callouts.push(type);
          return;
        }
      }
      const heading = /^(?:ATX|Setext)Heading(\d)$/.exec(node.name);
      if (heading) facts.headings.push([Number(heading[1]), plainText(node, source).trim()]);
    },
  });
  return facts;
}
