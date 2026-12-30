// The macOS menu bar offers the app's own commands at the top of File and View. The items
// have no accelerators: the page owns the keys, and a vault may rebind them.
import { Menu, MenuItem, Submenu } from "@tauri-apps/api/menu";

const COMMANDS: Record<string, [id: string, text: string][]> = {
  File: [["new-note", "New Note"], ["open-folder", "Open Folder…"], ["note.open", "Go to Note…"], ["tab.close", "Close Note"]],
  View: [["palette.open", "Command Palette…"], ["settings.open", "Settings…"], ["toggle-sidebar", "Show or Hide Left Side"], ["toggle-theme", "Switch Light and Dark"]],
};

export async function installMenuBar(run: (id: string) => void) {
  const menu = await Menu.default();
  for (const submenu of await menu.items()) {
    if (!(submenu instanceof Submenu)) continue;
    const commands = COMMANDS[await submenu.text()];
    if (!commands) continue;
    await submenu.insert(await Promise.all(commands.map(([id, text]) => MenuItem.new({ id, text, action: () => run(id) }))), 0);
  }
  await menu.setAsAppMenu();
}
