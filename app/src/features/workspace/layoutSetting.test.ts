import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { LayoutDocument } from "../../host";

const hostMock = vi.hoisted(() => ({ layoutSaveText: vi.fn() }));
vi.mock("../../host", async (importOriginal) => {
  const real = await importOriginal<typeof import("../../host")>();
  return { ...real, host: { ...real.host, ...hostMock } };
});

import { setState, state } from "../../state/vault";
import { toggleNoteBar } from "./layoutSetting";

const named = (id: string) => ({ spec: { id }, hash: id }) as unknown as LayoutDocument;

beforeEach(() => setState({ vaultKey: "vault", readOnly: false, activeLayoutId: null, layoutRegistry: { layouts: [named("layout-9")], diagnostics: [] } }));
afterEach(() => setState({ vaultKey: null, activeLayoutId: null, layoutRegistry: null }));

it("puts a new layout where reading the folder again would", async () => {
  hostMock.layoutSaveText.mockImplementation(async ({ id }: { id: string }) => named(id));
  await toggleNoteBar();
  expect(state.activeLayoutId).toBe("layout-2");
  expect(state.layoutRegistry?.layouts.map((layout) => layout.spec.id)).toEqual(["layout-2", "layout-9"]);
});
