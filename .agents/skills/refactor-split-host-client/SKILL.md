---
name: refactor-split-host-client
description: Split app/src/host/index.ts into one module per feature that matches app/src-tauri/src/commands/, keeping index.ts exporting every name it exports today. Use for refactor slices on the UI's Host API client.
---

# Split the Host API client per feature

1. List the feature modules on the Rust side: `ls app/src-tauri/src/commands/`. Each `commands/<feature>.rs` gets a `app/src/host/<feature>.ts`.
2. Keep the shared machinery in one place: the event channel, the `generation` counter, `adopt`, `read`, `vaultChanged` and the close handling move to `app/src/host/core.ts` (or stay in `index.ts`). Feature modules import them from there. There must still be exactly one generation counter.
3. Move each `host.*` function to the module of the command it invokes. Keep its name, signature, comments and body.
4. `index.ts` re-exports every name: `export * from "./<feature>";` plus whatever object or namespace the screens use today (for example a `host` object assembled from the feature modules). Screens do not change their imports.
5. Check that nothing else changed: `git grep -n "from \"../host\"\|from \"../../host\"" app/src` gives the same list before and after; `npm run typecheck` and the host tests (`npx vitest run src/host`) pass from `app/`.

Do not rename a function, change an `invoke` command string, or change the generation logic in this slice.
