Lane B: the command-line tool and collaboration.

Read roadmap section 8 W5 for CLI slices, 5.8 for migrations, and W7 for collaboration slices.

- The CLI links the core and adds no validation, query or patch path of its own. Never SQL, never a second writer, never a watcher from a one-shot command.
- Do not build a server or any connection to the running app: the roadmap does not ask for one.
- Every command has stable output, deterministic ordering and the documented exit codes.
- W7: collaboration is opt-in per vault and does nothing when off. No collaboration state in Markdown (D41). Remote updates go into CodeMirror with addToHistory false. Undo follows D108.
