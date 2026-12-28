// @vitest-environment jsdom
import { render } from "solid-js/web";
import { describe, expect, it, vi } from "vitest";

vi.mock("../../host", () => ({ host: {}, errorText: String }));

const { CanvasCard } = await import("./CanvasCard");
const { flushEditors } = await import("../editor/registry");

describe("a text card being written", () => {
  it("is saved when the app flushes before quitting", async () => {
    const onSaveText = vi.fn(async () => true);
    const root = document.body.appendChild(document.createElement("div"));
    const noop = () => {};
    const dispose = render(() => <CanvasCard
      node={{ id: "a", type: "text", text: "old", x: 0, y: 0, width: 100, height: 100 } as never}
      styleForNode={() => ({}) as never} styleTagsForNode={() => undefined}
      left={0} top={0} viewState={{}} vaultKey="v" vaultRoot="/v" canConnect={false} connectionActive={false}
      connectingFrom={false} writing={false} removing={false} dragOffset={null}
      onStartConnect={noop} onStartPointerConnect={noop} onConnectTo={noop}
      onStartMove={noop} onMoveKey={noop} onRemove={noop} onSaveText={onSaveText}
    />, root);
    root.querySelector("pre")!.dispatchEvent(new MouseEvent("dblclick", { bubbles: true }));
    const box = root.querySelector("textarea")!;
    box.value = "new";
    box.dispatchEvent(new InputEvent("input", { bubbles: true }));
    // A blur already saving: the flush waits for it instead of reporting a failure.
    box.dispatchEvent(new FocusEvent("blur"));
    await flushEditors();
    expect(onSaveText).toHaveBeenCalledTimes(1);
    expect(onSaveText).toHaveBeenCalledWith("new");
    dispose();
  });
});
