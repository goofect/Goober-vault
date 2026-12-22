// Calls about joined block IDs. Not spread into `host`: only the lazily loaded list uses
// them, so they stay out of the entry bundle.

import { invoke } from "@tauri-apps/api/core";
import { read } from "../transport";
import type { IdentityLink } from "../types";

export const identityLinksApi = {
  list: () => read<IdentityLink[]>("identity_links"),
  set: (a: string, b: string, linked: boolean) => invoke<void>("identity_set_link", { a, b, linked }),
};
