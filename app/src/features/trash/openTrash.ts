/** Asks for the trash; the workspace's chunk opens it, so its list adds nothing at startup. */
export const openTrash = () => window.dispatchEvent(new Event("trash:open"));
