// @vitest-environment jsdom
import { afterEach, describe, expect, it } from "vitest";
import { focusNextPart } from "./regions";

afterEach(() => document.body.replaceChildren());

const focused = () => (document.activeElement as HTMLElement).id;

describe("moving between the parts of the window", () => {
  it("visits each space, dock and the status bar, both ways, and returns to where you were", () => {
    document.body.innerHTML = `
      <div data-part="space"><div role="tree" tabindex="0" id="tree"></div></div>
      <div data-part="space"><button id="bar">b</button><div class="cm-content" tabindex="0" id="text"></div></div>
      <div data-part="space" hidden><button id="hidden">h</button></div>
      <div data-part="space">nothing to focus</div>
      <div data-part="dock"><button id="strip">s</button><button id="second">t</button></div>
      <footer data-part="statusbar"><button id="status">s</button></footer>`;
    const walk = (step: 1 | -1) => { focusNextPart(step); return focused(); };
    expect([walk(1), walk(1), walk(1), walk(1), walk(1)]).toEqual(["tree", "text", "strip", "status", "tree"]);
    expect(walk(-1)).toBe("status");
    document.getElementById("second")!.focus();
    walk(1);
    expect(walk(-1)).toBe("second");
  });

  it("uses the sidebar and the note when the window declares no spaces", () => {
    document.body.innerHTML = `
      <nav data-part="sidebar"><button id="files">f</button></nav>
      <div data-part="editor"><div class="cm-content" tabindex="0" id="text"></div></div>
      <footer data-part="statusbar"><button id="status">s</button></footer>`;
    focusNextPart(1);
    expect(focused()).toBe("files");
    focusNextPart(1);
    expect(focused()).toBe("text");
  });

  it("prefers the content of a part to the buttons above it", () => {
    document.body.innerHTML = `
      <div data-part="space"><button aria-selected="true" id="tool">t</button><button tabindex="0" id="tab">v</button><div role="tree" tabindex="0" id="tree"></div></div>
      <div data-part="dock"><button id="drag">d</button><input id="field"></div>`;
    focusNextPart(1);
    expect(focused()).toBe("tree");
    focusNextPart(1);
    expect(focused()).toBe("field");
  });
});
