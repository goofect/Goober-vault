Example `.notes-app/` files that tests in `crates/core` load and validate.

## Appendix B — Example files

These files are normative test fixtures (D117) illustrating the schemas, predicates, views, layouts, keymaps, rules, migrations, and themes described in this specification.

### `.notes-app/schemas/item.schema.json`

```json
{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "$id": "item",
  "title": "Item",
  "type": "object",
  "required": ["type", "status"],
  "properties": {
    "type": {
      "type": "string",
      "const": "item",
      "x-notes": { "storage": "markdown", "placement": "frontmatter" }
    },
    "status": {
      "type": "string",
      "enum": ["backlog", "active", "blocked", "done"],
      "default": "backlog",
      "x-notes": { "storage": "markdown", "placement": "frontmatter", "merge": "override" }
    },
    "priority": {
      "type": "integer",
      "minimum": 1,
      "maximum": 5,
      "x-notes": { "storage": "markdown", "placement": "frontmatter", "widget": "rating", "prompt": true }
    },
    "parent": {
      "type": "string",
      "x-notes": {
        "kind": "link",
        "storage": "markdown",
        "placement": "frontmatter",
        "mirror": "subitems",
        "disambiguate_by": ["status"]
      }
    },
    "score": {
      "type": "number",
      "x-notes": { "storage": "app" }
    },
    "tags": {
      "type": "array",
      "items": { "type": "string" },
      "x-notes": { "storage": "markdown", "placement": "frontmatter", "merge": "union" }
    }
  },
  "x-notes": {
    "match": [
      { "property": "type", "equals": "item" }
    ],
    "children": "parent",
    "shapes": [
      {
        "requires_if": {
          "when": "property(\"status\") == \"blocked\"",
          "fields": ["parent"]
        }
      }
    ],
    "transitions": {
      "field": "status",
      "edges": [
        { "from": "backlog", "to": "active" },
        { "from": "active", "to": "blocked", "require_input": ["parent"] },
        { "from": "active", "to": "done", "guard": "task_count == 0 || task_progress == 1" }
      ]
    },
    "constructor": {
      "path": "Entries/{{slug}}.md",
      "properties": {
        "type": "item",
        "status": "backlog"
      },
      "body": "# {{title}}\n\n## Notes\n"
    }
  }
}
```

### `.notes-app/predicates.json`

```json
{
  "parent": {
    "inverse": "subitems",
    "acyclic": true,
    "cardinality": "one",
    "domain": ["item"],
    "range": ["item"]
  },
  "depends_on": {
    "inverse": "blocks",
    "transitive": true,
    "max_depth": 12,
    "acyclic": true,
    "domain": ["item"],
    "range": ["item"],
    "promote": [
      { "where": "property(\"role\") == \"dependencies\"" }
    ]
  }
}
```

### `.notes-app/tasks.json`

```json
[
  { "char": " ", "label": "Open", "counts": "open" },
  { "char": "/", "label": "In Progress", "counts": "open" },
  { "char": "x", "label": "Done", "counts": "complete" },
  { "char": "X", "label": "Done", "counts": "complete" },
  { "char": "-", "label": "Cancelled", "counts": "excluded" }
]
```

### `.notes-app/views/active-items.json`

```json
{
  "id": "active-items",
  "name": "Active Items",
  "kind": "board",
  "source": { "schema": "item" },
  "group_by": "status",
  "fields": [
    { "file": "name" },
    "priority",
    "parent",
    { "file": "modified" }
  ],
  "sort": [
    { "field": "priority", "dir": "asc" },
    { "field": { "file": "name" }, "dir": "asc" }
  ],
  "on_drop": { "set": "status" },
  "on_connect": { "predicate": "depends_on" },
  "rules": ["high-priority-accent"]
}
```

### `.notes-app/layouts/workbench.json`

```json
{
  "id": "workbench",
  "name": "Default Workbench",
  "root": {
    "type": "row",
    "weights": [0.65, 0.35],
    "children": [
      {
        "tabs": [
          { "kind": "editor" }
        ]
      },
      {
        "type": "column",
        "weights": [0.6, 0.4],
        "children": [
          {
            "tabs": [
              { "kind": "record", "follow_focus": true },
              { "kind": "tree", "follow_focus": true, "predicate": "parent" }
            ]
          },
          {
            "tabs": [
              { "kind": "diagnostics" },
              { "kind": "conflicts" }
            ]
          }
        ]
      }
    ]
  },
  "docks": {
    "left": {
      "tabs": [
        { "kind": "file_tree" },
        { "kind": "list", "source": { "schema": "item" } }
      ]
    }
  }
}
```

### `.notes-app/keymap.json`

```json
[
  { "key": "Mod-p", "command": "palette.open" },
  { "key": "Mod-Shift-e", "command": "block.extract_to_note", "when": "panel:editor" },
  { "key": "Mod-Shift-m", "command": "block.make_portable", "when": "panel:editor" },
  { "key": "Mod-Shift-f", "command": "inspector.fill_properties", "when": "panel:record" }
]
```

### `.notes-app/rules/item-rules.toml`

```toml
[[derive]]
id = "needs-attention"
when = "property(\"status\") == \"active\" && property(\"priority\") <= 2"
set = { needs_attention = true }

[[style]]
id = "high-priority-accent"
target = "card"
when = "property(\"priority\") == 1"
set = { accent = "var(--color-danger)", badge_text = "P1" }
```

### `.notes-app/migrations/rename-tied-to.json`

```json
{
  "id": "rename-tied-to",
  "description": "Rename tied_to predicate to depends_on and move score to app storage",
  "steps": [
    { "rename_predicate": { "from": "tied_to", "to": "depends_on" } },
    { "change_storage": { "field": "score", "from": "markdown", "to": "app" } }
  ]
}
```

### `.notes-app/contexts/neighborhood.json`

```json
{
  "id": "neighborhood",
  "name": "Neighborhood",
  "hops": [
    { "predicate": "parent", "dir": "outgoing", "depth": 2 },
    { "predicate": "depends_on", "dir": "outgoing", "depth": 1 }
  ],
  "include": {
    "fields": ["status", { "file": "path" }],
    "blocks": ["heading", "task"]
  },
  "max_chars": 6000,
  "format": "markdown"
}
```

### `.notes-app/extensions/example-ext/manifest.json`

```json
{
  "manifest_version": 1,
  "id": "example-ext",
  "name": "Example extension",
  "version": "1.0.0",
  "module": "module.wasm",
  "capabilities": ["read_notes", "propose_patches", "register_command", "register_exporter"],
  "entrypoints": [
    { "name": "run_alpha", "kind": "command", "title": "Run Alpha", "category": "Extensions", "when": "panel:editor && !dirty" },
    { "name": "export_bravo", "kind": "exporter", "title": "Export Bravo", "produces": "txt" }
  ],
  "limits": { "memory_mib": 16, "fuel": 2000000, "timeout_ms": 100 }
}
```

The command registers as `ext.example-ext.run_alpha`. This file is the `all-kinds` fixture's starting point (D117, D128).

### `.notes-app/themes/bindings.json` and `paper.tokens.json`

```json
{
  "default": "paper"
}
```

```json
{
  "id": "paper",
  "name": "Warm Paper",
  "tokens": {
    "--surface-canvas": "#faf8f5",
    "--surface-sidebar": "#f2efe9",
    "--ink-primary": "#1f1d1a",
    "--ink-muted": "#6e6960",
    "--color-accent": "#2b5b84",
    "--color-danger": "#b83a2d"
  }
}
```

A theme opts in to a native window material with one more entry, `"--window-material": "auto"` (D154). Without it the value is `none`.
