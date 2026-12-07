// What the rest of the app does when the open folder changes, registered by the app
// coordinator (index.tsx). Vault navigation asks for these steps without knowing who
// carries them out, so state/ does not depend on any feature's internals.

export interface VaultLifecycle {
  /** Before another folder opens: finish saving, so writes land in the vault they belong to. */
  beforeSwitch(): Promise<void>;
  /** After a folder opened: `root` is its path. */
  opened(root: string): Promise<void>;
}

let current: VaultLifecycle = {
  beforeSwitch: async () => {},
  opened: async () => {},
};

export function setVaultLifecycle(lifecycle: VaultLifecycle) {
  current = lifecycle;
}

export function vaultLifecycle(): VaultLifecycle {
  return current;
}
