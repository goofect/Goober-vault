Lane B: the command-line tool, headless tools and collaboration.

Read roadmap section 8 W5 for CLI slices, 5.8 for migrations, and W7 for collaboration slices.

- The CLI goes through the same Host APIs as the app. Never SQL, never a second writer, never a second watcher from a one-shot command.
- App running: delegate over local OS-user-scoped IPC; a dirty note returns `session_dirty` and changes nothing. App closed: writes take the exclusive per-vault lock; reads use read-only connections and a shared lock.
- Every command has a stable machine-readable output with a schema, a human format, deterministic ordering and the documented exit codes.
- The MCP server is off by default, stdio or local socket only, read-only.
- W7: collaboration is opt-in per vault and does nothing when off. No collaboration state in Markdown (D41). Remote updates go into CodeMirror with addToHistory false. Undo in collaboration mode (D108) is undecided: if a slice needs that answer, stop and say so.
