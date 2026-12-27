import { describe, expect, it, vi } from "vitest";

const api = vi.hoisted(() => {
  class Submenu {
    insert = vi.fn(async (_items: { id: string; action: () => void }[], _position: number) => {});
    constructor(private title: string) {}
    text = async () => this.title;
  }
  const menus = [new Submenu("File"), new Submenu("Edit"), new Submenu("View")];
  return { Submenu, menus, setAsAppMenu: vi.fn(async () => null) };
});
vi.mock("@tauri-apps/api/menu", () => ({
  Submenu: api.Submenu,
  Menu: { default: async () => ({ items: async () => api.menus, setAsAppMenu: api.setAsAppMenu }) },
  MenuItem: { new: async (options: unknown) => options },
}));

import { commands } from "../../commands";
import { installMenuBar } from "./menuBar";

describe("the menu bar", () => {
  it("puts real commands at the top of File and View and leaves the rest", async () => {
    const run = vi.fn();
    await installMenuBar(run);
    const [file, edit, view] = api.menus;
    expect(edit.insert).not.toHaveBeenCalled();
    const items = [file, view].flatMap((menu) => menu.insert.mock.calls[0]![0]);
    for (const item of items) expect(commands.map((command) => command.id)).toContain(item.id);
    items[0]!.action();
    expect(run).toHaveBeenCalledWith(items[0]!.id);
    expect(api.setAsAppMenu).toHaveBeenCalledOnce();
  });
});
