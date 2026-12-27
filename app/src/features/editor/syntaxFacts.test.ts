// @vitest-environment node
import { describe, expect, it } from "vitest";
import spec from "../../../../spec/obsidian-syntax.json";
import { syntaxFacts } from "./syntaxFacts";

interface Case {
  name: string;
  markdown: string;
  links?: [string, string][];
  relations?: [string, string][];
  tags?: string[];
  block_ids?: [string, string][];
  headings?: [number, string][];
  callouts?: string[];
}

describe("the editor's parser meets the shared syntax spec", () => {
  for (const c of spec.cases as Case[]) {
    it(c.name, () => {
      const f = syntaxFacts(c.markdown);
      expect({
        links: f.links,
        relations: f.relations,
        tags: f.tags,
        block_ids: f.blockIds,
        headings: f.headings,
        callouts: f.callouts,
      }).toEqual({
        links: c.links ?? [],
        relations: c.relations ?? [],
        tags: c.tags ?? [],
        block_ids: c.block_ids ?? [],
        headings: c.headings ?? [],
        callouts: c.callouts ?? [],
      });
    });
  }
});
