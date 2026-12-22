# UML views of the app

Diagrams of the app in UML notation, drawn in Mermaid so GitHub renders them and they
change in the same pull request as the code they describe. Each section names the files it
is drawn from; when those change, update the diagram. The prose behind them is in
`docs/architecture.md` and `docs/spec/`.

Mermaid has no package, component, deployment or activity diagram, so those are drawn as
flowcharts, with UML stereotypes (`«package»`, `«component»`, `«node»`) where they apply.
Tables are drawn as classes with a `«table»` stereotype.

The diagrams show what is on `main`. Built pieces are not always switched on: see
`docs/status.md` for each rule.

**Structure**

1. [Packages](#1-package-diagram-crates-and-core-modules)
2. [Components](#2-component-diagram-the-running-app)
3. [The vault session](#3-class-diagram-the-vault-session)
4. [Identity and catalog](#4-class-diagram-identity-and-catalog)
5. [Index: notes and properties](#5-class-diagram-index-tables-for-notes-and-properties)
6. [Index: relations and concepts](#6-class-diagram-index-tables-for-relations-and-concepts)
7. [Declared files](#7-class-diagram-what-a-vault-declares)
8. [Editor session](#8-class-diagram-the-editor-session)

**Behaviour**

9. [Saving a note](#9-sequence-diagram-saving-a-note)
10. [A change made outside the app](#10-sequence-diagram-a-change-made-outside-the-app)
11. [The index writer](#11-state-machine-the-index-writer-thread)
12. [The life of a block ID](#12-state-machine-the-life-of-a-block-id)
13. [Moving a block](#13-state-machine-a-journaled-block-move)
14. [From a link to a relation](#14-activity-diagram-from-a-link-to-a-relation)
15. [Shared editing](#15-sequence-diagram-shared-editing)
16. [Running an extension](#16-sequence-diagram-running-an-extension)

**Where it runs**

17. [Deployment](#17-deployment-diagram)

## 1. Package diagram: crates and core modules

Each arrow is a dependency («use»). Drawn from the `Cargo.toml` files, `crates/core/src/`
and `crates/core/tests/architecture.rs`. The test enforces three things: no dependency
cycle between top-level core modules, only `lib.rs` names `session`, and the domain modules
use only each other. The store and feature groups are a reading aid, not a strict order:
`index` uses `metadata`, `query` and `views`.

```mermaid
flowchart TB
    subgraph app["«package» app/"]
        ui["«package» app/src<br/>SolidJS renderer"]
        wasm["«package» app/wasm/comrak<br/>Comrak built to WASM"]
        host["«package» app/src-tauri<br/>notes-app (Host API)"]
    end
    cli["«package» crates/cli<br/>notes-cli"]
    ext["«package» crates/ext<br/>notes-ext (WASM extensions)"]
    lib["«package» crates/library<br/>notes-library (Encyclopedia Library)"]
    subgraph core["«package» crates/core: notes-core"]
        session["«layer» Session<br/>session, session/*"]
        features["«group» Features<br/>metadata, query, views, view_block, block_ops,<br/>ops, search, migrate, context, layouts, derivations,<br/>live, collab, concepts, transfer, theme,<br/>style_maker, semantic_export"]
        store["«group» Store<br/>vault, note, storage, catalog, index, drafts,<br/>lock, identity, matching, write_token"]
        domain["«layer» Domain (pure)<br/>markdown, source_offset, formula, predicates,<br/>rules, inference_rules, constructors, css, graph,<br/>keymap, index_keys, fingerprint, value_type,<br/>diagnostic, error, platform"]
    end
    ui -- "Host API (Tauri invoke)" --> host
    ui --> wasm
    host --> core
    host --> ext
    host --> lib
    cli --> core
    cli --> lib
    ext --> core
    lib --> core
    session --> features
    session --> store
    features <--> store
    features --> domain
    store --> domain
```

## 2. Component diagram: the running app

The renderer only talks to the host, and the core only talks back through `EventSink` and,
for the library, `LibrarySink`. Drawn from `app/src/host/`, `app/src-tauri/src/lib.rs` and
`app/src-tauri/src/commands/`.

```mermaid
flowchart LR
    subgraph renderer["«component» Renderer (WebView)"]
        screens["Screens<br/>features/*"]
        state["Vault state<br/>state/vault.ts"]
        editors["Editor sessions<br/>features/editor/registry.ts"]
        client["Host client<br/>host/index.ts, host/api/*"]
        transport["Transport<br/>host/transport.ts"]
        screens --> state --> client
        screens --> editors --> client
        client --> transport
    end
    subgraph tauri["«component» Host (Rust)"]
        commands["Commands<br/>src-tauri/src/commands/*"]
        appstate["AppState<br/>active vault, generation, library"]
        forward["Event forwarder<br/>(Tauri channels)"]
        commands --> appstate
    end
    subgraph corec["«component» notes-core"]
        facade["VaultSession (facade)"]
        sink(("EventSink"))
    end
    extc["«component» notes-ext<br/>ExtensionRuntime"]
    libc["«component» notes-library<br/>Library"]
    transport -- "invoke(command)" --> commands
    commands --> facade
    commands --> extc
    commands --> libc
    extc -- "SessionHost" --> facade
    facade -- "publish(VaultEvent)" --> sink
    sink -. "realized by" .- forward
    libc -- "LibraryEvent" --> forward
    forward -- "{ generation, event }" --> transport
```

## 3. Class diagram: the vault session

`*--` is composition (the part lives and dies with the whole), `o--` aggregation (shared or
replaceable), `..|>` realization, `..>` a dependency. Rust has no inheritance; polymorphism
comes from traits and closed enums. Drawn from `crates/core/src/session.rs` and `session/`.

```mermaid
classDiagram
    direction LR
    class VaultSession {
        -shared: Arc~Shared~
        -jobs: SyncSender~Job~
        -worker: JoinHandle
        -watcher: SessionWatcher
        -live: Map of key to LiveSession
        +open(root, index_dir, on_events) VaultSession
        +save_note(path, text, base) SaveOutcome
        +save_note_edits(path, batches, base) SaveOutcome
        +query_subscribe(request) QuerySubscription
        +plan_block_move(...) BlockMovePlan
        +rename(from, to) RenameReport
        +collab_open(key, revision) CollabSync
    }
    class Shared {
        -root: PathBuf
        -save_lock: Mutex
        -move_gate: Mutex
        -published: RwLock
        -touched: Set of paths
        -needs_reconcile: bool
        -read_only: bool
    }
    class EventSink {
        <<trait>>
        +publish(events)
    }
    class Catalog {
        identity and app values
    }
    class Vault {
        tree snapshot
    }
    class IndexReader {
        read-only SQLite connection
    }
    class Index {
        the one SQLite writer
    }
    class MoveReports {
        +publish(report) bool
    }
    class QuerySubscriptions {
        +insert(id, request, rows)
        +replace_rows(id, rows) RowChanges
    }
    class LiveSession {
        -path: String
        -doc: LiveDoc
        -collab: YrsSessionBinding
    }
    class Job {
        <<enumeration>>
        Changed
        Saved
        Reconcile
        Rebuild
        Barrier
        WriterLock
        BlockMoveSweep
        Stop
    }
    VaultSession "1" *-- "1" Shared
    VaultSession "1" *-- "0..*" LiveSession : one per open editor
    VaultSession ..> Job : sends to the writer thread
    Job ..> Index : run by the writer thread
    Shared "1" *-- "1" MoveReports
    Shared "1" *-- "1" QuerySubscriptions
    Shared "1" *-- "1" IndexReader
    Shared "1" o-- "1" Catalog
    Shared "1" o-- "1" Vault : current snapshot
    Shared "1" o-- "1" EventSink : sink
```

## 4. Class diagram: identity and catalog

Block and note IDs live in the catalog, never in Markdown unless the person asks for a
`^anchor`. The catalog is an append-only event log per device, synced with the vault. Drawn
from `crates/core/src/catalog.rs`, `catalog/` and `fingerprint.rs`; the rules are the `IDN`
ones (`docs/spec/identity-and-catalog.md`).

```mermaid
classDiagram
    direction LR
    class Catalog {
        +ensure_note_identity(path) String
        +mint_identity(fingerprint) String
        +resolve_identity(id) String
        +confirm_identity_relink(...)
        +set_identity_link(a, b, linked)
    }
    class CatalogEvent {
        +format_version: u32
        +event_id: String
        +device_id: String
        +sequence: u64
        +lamport: u64
        +kind: String
        +entity: String
        +payload: JSON
    }
    class CatalogCheckpoint {
        +vector_clock
        +lamport: u64
        +retirements
        +covered: event IDs
        +state: CatalogEvent list
    }
    class DeviceState {
        «outside the vault»
        +device_id: String
        +last_sequence: u64
    }
    class Unbound {
        «outside the vault»
        +block_id: String
        +fingerprint: String
        +seen
    }
    class NoteIdentity {
        +id: String
        +path: String
        +content_hash: String
        +orphaned: bool
    }
    class RevisionRecord {
        «revision.record»
        +note_id: String
        +path: String
        +text: hash of exact text
        +parents
        +made: Made
    }
    class RecordedBlock {
        +block_id: String
        +ordinal: u32
        +anchor: String
        +excerpt: up to 120 characters
    }
    class BlockFingerprint {
        +path: String
        +heading_path: List
        +kind: String
        +content_hash: String
        +occurrence_rank: u32
    }
    class Made {
        <<enumeration>>
        Observed
        App
        Confirmed
    }
    class IdentityLink {
        «identity.link / unlink»
        +ids: two IDs
        +linked: bool
    }
    Catalog "1" o-- "0..*" CatalogEvent : replays
    Catalog "1" o-- "0..*" CatalogCheckpoint : snapshots
    Catalog "1" *-- "1" DeviceState
    Catalog "1" *-- "0..*" Unbound : device only
    CatalogEvent ..> NoteIdentity : note.identity.*
    CatalogEvent ..> RevisionRecord : payload
    CatalogEvent ..> IdentityLink : payload
    RevisionRecord "1" *-- "1..*" RecordedBlock
    RevisionRecord --> Made
    RevisionRecord --> NoteIdentity : of one note
    RecordedBlock "1" *-- "1" BlockFingerprint
```

## 5. Class diagram: index tables for notes and properties

`index.sqlite` is derived and always rebuildable. These are the main tables of the live
schema in `crates/core/src/index/sqlite_setup.rs`, with their key columns only. The live
schema differs from `docs/contracts/schema.sql` in the ways ADR A014 lists.

```mermaid
classDiagram
    direction LR
    class files {
        «table»
        file_id
        path
        hash
        title
        frontmatter_json
    }
    class blocks {
        «table»
        block_id
        file_id
        parent_id
        kind
        byte_start
        byte_end
        anchor
    }
    class scopes {
        «table»
        scope_id
        file_id
        scope_kind: file or block
    }
    class properties {
        «table»
        key
        origin
        value_type
        value_text
        conflict
    }
    class field_rules {
        «table»
        file_id
        key
        merge_mode
        storage
    }
    class schema_matches {
        «table»
        file_id
        schema_id
    }
    class effective_properties {
        «view»
        value after inheritance
    }
    class links {
        «table»
        source_file_id
        target_raw
        kind
    }
    class tags {
        «table»
    }
    class aliases {
        «table»
    }
    class tasks {
        «table»
        block_id
        done
    }
    class diagnostics {
        «table»
        severity
        code
    }
    class note_fts {
        «virtual table»
        full-text search
    }
    files "1" *-- "0..*" blocks
    blocks "0..1" o-- "0..*" blocks : parent
    files "1" *-- "1..*" scopes
    blocks "1" -- "1" scopes
    scopes "1" *-- "0..*" properties
    files "1" *-- "0..*" field_rules
    files "1" *-- "0..*" schema_matches
    properties ..> effective_properties
    field_rules ..> effective_properties : how values merge
    files "1" *-- "0..*" links : link targets resolve when read
    files "1" *-- "0..*" tags
    files "1" *-- "0..*" aliases
    blocks "1" -- "0..1" tasks
    files "1" o-- "0..*" diagnostics
    files "1" -- "1" note_fts
```

## 6. Class diagram: index tables for relations and concepts

Also from `sqlite_setup.rs`. `relation_edges` holds what the Markdown states;
`cache_inferred_edges` holds what the declared algebra and rules add.

```mermaid
classDiagram
    direction LR
    class scopes {
        «table»
        scope_id
        file_id
    }
    class relation_edges {
        «table»
        assertion_key
        predicate
        source_file_id
        source_scope_id
        target_raw
        target_file_id
        origin: authored, promoted, both
    }
    class assertion_qualifiers {
        «table»
        assertion_key
        edge_id
        key
        value_type
        target_entity_id
        origin
    }
    class entities {
        «table»
        entity_id
        entity_kind
        scheme_id
        status
    }
    class entity_redirects {
        «table»
        old_entity_id
        new_entity_id
        kind
    }
    class schemes {
        «table»
        scheme_id
        title
        origin: vault or pack
    }
    class concept_labels {
        «table»
        label
        lang
        kind
    }
    class cache_inferred_edges {
        «table»
        predicate
        source_entity_id
        target_entity_id
        depth
        rule_kind
        derivation_json
    }
    scopes "1" *-- "0..*" relation_edges : stated in
    relation_edges "1" *-- "0..*" assertion_qualifiers : from Markdown
    entities "0..1" <-- "0..*" assertion_qualifiers : link value
    entities "1" <-- "0..*" cache_inferred_edges : source and target
    entities "1" *-- "0..*" concept_labels
    entities "1" -- "0..*" entity_redirects
    schemes "1" o-- "0..*" entities : concepts
    relation_edges ..> cache_inferred_edges : input
```

## 7. Class diagram: what a vault declares

No note type, property, relation, view or layout is named in code (INV-OPEN-01). They are
files under `.notes-app/`. Drawn from `layouts.rs`, `views.rs`, `predicates.rs`,
`inference_rules.rs`, `derivations.rs`, `rules.rs`, `keymap.rs` and `metadata/`.

```mermaid
classDiagram
    direction LR
    class Schema {
        «schemas/*.schema.json»
        fields, storage, merge
        constructors
    }
    class PredicateDefinition {
        «predicates.json»
        inverse, symmetric, transitive
        domain, range
        promote, sub_property_of
        cardinality, cycle_policy
    }
    class DeriveEdge {
        «rules/*.toml»
        id, predicate
        steps, when
    }
    class DerivationRule {
        «rules/*.toml»
        computed values
    }
    class VisualRule {
        «rules/*.toml»
        style
    }
    class SavedViewSpec {
        «views/*.json»
        id, name, kind
        source, fields, sort
        on_drop, on_connect, lens
    }
    class LayoutSpec {
        «layouts/*.json»
        format, id, name
    }
    class LayoutDock {
        side, size, hidden
    }
    class LayoutNode {
        <<enumeration>>
        Split
        Tabs
        Placeholder
    }
    class LayoutPanelEntry {
        <<enumeration>>
        FileTree
        Diagnostics
        Editor
        Record
        List
        Table
        Board
        Tree
        Canvas
        Placeholder
    }
    class Scheme {
        «schemes/*.json, concepts/*.ndjson»
        title, concepts
    }
    class Keymap {
        «keymap.json»
        chord, command, when
    }
    LayoutSpec "1" *-- "1" LayoutNode : root
    LayoutSpec "1" *-- "0..*" LayoutDock
    LayoutDock "1" *-- "1" LayoutNode : root
    LayoutNode "1" o-- "0..*" LayoutNode : split children
    LayoutNode "1" o-- "0..*" LayoutPanelEntry : tabs
    LayoutPanelEntry ..> SavedViewSpec : canvas shows a graph view
    SavedViewSpec ..> PredicateDefinition : tree and graph edges
    SavedViewSpec ..> VisualRule : rules
    PredicateDefinition ..> Schema : domain and range
    DeriveEdge ..> PredicateDefinition : produces
    DerivationRule ..> Schema : fills fields
```

## 8. Class diagram: the editor session

One session per open note, shared by every pane that shows it. The core keeps a second,
live parse of the same text, so Rust stays the owner of structure. Drawn from
`app/src/features/editor/` and `crates/core/src/live.rs`.

```mermaid
classDiagram
    direction LR
    class Registry {
        «registry.ts»
        +acquireSession(...)
        +dispatchToEditors(event)
    }
    class EditorSession {
        -state: EditorState
        -base: Revision
        -pendingEdits: SourceEdit batches
        +status
        +path
    }
    class EditorBuffer {
        one CodeMirror view
    }
    class LiveSync {
        +reset(source)
        +push(edits)
        +flush()
    }
    class SharedNote {
        +state: CollabState
        +pull()
        +materialize()
    }
    class DraftStore {
        drafts.sqlite, through the host
    }
    class LiveDoc {
        «Rust»
        -map: SourceOffsetMap
        -revision: u32
    }
    Registry "1" *-- "0..*" EditorSession
    Registry --> DraftStore : parked unsaved text
    EditorSession "1" o-- "1..*" EditorBuffer : panes
    EditorSession "1" *-- "0..1" LiveSync
    EditorSession "1" *-- "0..1" SharedNote
    LiveSync ..> LiveDoc : Host API, coalesced edits
    SharedNote --> LiveSync
```

## 9. Sequence diagram: saving a note

From `features/editor/session.ts`, `commands/editor.rs` and `session/edits.rs`. The editor
sends the edits it made when it tracked them all, and the whole text otherwise. A stale
base revision returns `Conflict` and writes nothing. A catalog problem after the write is
reported and never turned into a failed save.

```mermaid
sequenceDiagram
    autonumber
    actor Person
    participant UI as EditorSession
    participant Host as note_save / note_save_edits
    participant S as VaultSession
    participant V as Vault (files)
    participant C as Catalog
    participant W as Writer thread
    Person->>UI: types, autosave or Save
    UI->>Host: invoke(path, edits or text, base)
    Host->>S: save_note_edits or save_note
    S->>S: take save_lock, mark path touched
    S->>V: save_note(path, text, base)
    alt base matches the file on disk
        V-->>S: Saved (new revision)
        S->>C: carry block IDs to the new text, record the revision
        S-)W: Job Saved
        S-->>UI: Saved
        W->>W: coalesce (120 ms, at most 1 s)
        W->>W: parse touched notes, write index
        W->>W: publish index and snapshot together
        W-)UI: events (generation, event)
    else file changed since base
        V-->>S: Conflict (disk revision)
        S-->>UI: Conflict, shown in three-way compare
    end
```

## 10. Sequence diagram: a change made outside the app

A sync tool or another editor writes the file. The app never writes it back on its own.
Block IDs move to the new text only where there is one possible answer (REQ-IDN-20). Drawn
from `session.rs`, `index/sync_pass.rs`, `index/identity_evidence.rs` and `catalog/`.

```mermaid
sequenceDiagram
    autonumber
    participant X as Another program
    participant V as Vault folder
    participant Wa as Watcher
    participant W as Writer thread
    participant C as Catalog
    participant I as index.sqlite
    participant UI as Renderer
    actor Person
    X->>V: writes note.md
    V-)Wa: file event
    Wa-)W: Job Changed
    W->>V: walk, hash touched notes
    W->>C: recorded revision for this exact text?
    alt text equals a recorded revision
        C-->>W: restore those IDs
    else one possible match (anchor, whole section, single alignment)
        W->>C: carry the IDs
    else more than one answer, and an app value or canvas card uses the ID
        W-->>UI: identity review
        Person->>UI: picks a candidate, or dismisses
        UI->>C: relink
    end
    W->>I: write derived rows
    W-)UI: file_changed, index_updated
    alt note open with unsaved edits
        UI->>Person: conflict, three-way compare
    else note open and clean
        UI->>UI: reload the editor
    end
```

## 11. State machine: the index writer thread

From `run_worker`, `take_job` and `Shared::pass` in `session.rs`. One thread owns the SQLite
writer, so there is never more than one pass at a time. A read-only vault has no writer
thread; an in-process updater keeps an in-memory index instead.

```mermaid
stateDiagram-v2
    [*] --> Idle: open (initial sync done)
    Idle --> Coalescing: a job arrives, or a block move is due
    Idle --> Idle: 30 s quiet, WAL checkpoint
    Coalescing --> Coalescing: another job within 120 ms
    Coalescing --> Locked: a WriterLock job was queued
    Locked --> Pass: note write finished
    Coalescing --> Pass: queue quiet, or 1 s passed
    state Pass {
        [*] --> Choose
        Choose --> Changed: touched and resized notes
        Choose --> Full: queue overflowed or watcher rescan
        Choose --> Rebuild: Rebuild requested
        Changed --> Commit
        Full --> Commit
        Rebuild --> Commit
        Commit --> Busy: SQLite busy
        Busy --> Commit: retry after 100, 200, 300 ms
    }
    Pass --> Publish: committed
    Pass --> Failed: still busy, or error
    Failed --> Idle: IndexFailed event, next pass is full
    Publish --> Moves: barriers answered, subscriptions refreshed
    Moves --> Idle: due block moves resumed or swept
    Idle --> [*]: Stop
```

## 12. State machine: the life of a block ID

From `catalog/block_identities.rs`, `catalog/unbound.rs`, `catalog/links.rs` and
`index/identity_evidence.rs`. Indexing does not mint an ID for every block (REQ-IDN-24).

```mermaid
stateDiagram-v2
    [*] --> Handle: block read without an ID
    Handle --> Handle: note text changes, a new handle
    Handle --> Bound: something durable needs an ID (random UUID)
    Bound --> Bound: app edit, or one possible match on disk
    Bound --> Unbound: this device saw the block vanish
    Unbound --> Bound: same text returns, or a record restores it
    Unbound --> Review: an app value or canvas card uses the ID
    Review --> Bound: the person confirms a candidate
    Review --> Dismissed: the person dismisses
    Dismissed --> Review: the candidates change
    Bound --> Joined: two devices named one block
    Joined --> Bound: the person undoes the link
```

A handle (`provisional:v3:…`) is good only for the text it was read from. While two IDs are
joined, every device shows the smallest one, and clashing values show as conflicts.

## 13. State machine: a journaled block move

From `crates/core/src/block_ops.rs`. The plan is a dry run. The journal lives outside the
vault, so a crash or a stale note is finished later instead of losing text. Writing the
destination is the commit point.

```mermaid
stateDiagram-v2
    [*] --> Planned: plan_block_move (writes nothing)
    Planned --> Refused: a note changed since the plan
    Planned --> Journaled: commit, journal saved
    Journaled --> Refused: destination cannot be written
    Journaled --> Destination: destination written (commit point)
    Destination --> Referrers: links to the block rewritten
    Referrers --> Removed: block removed from the source
    Removed --> Identified: ID moved in the catalog
    Identified --> Swept: links found later rewritten
    Swept --> Completed: journal deleted
    Destination --> Incomplete: a note changed or a write failed
    Referrers --> Incomplete
    Removed --> Incomplete
    Incomplete --> Destination: resume, retried with backoff
    Incomplete --> Completed: Finish, after the person confirms
    Incomplete --> Dismissed: Dismiss keeps both copies
    Dismissed --> [*]
    Refused --> [*]
    Completed --> [*]
```

## 14. Activity diagram: from a link to a relation

How writing turns into typed edges, inferred edges and what the person sees. From
`index/note_write.rs`, `index/inferred.rs`, `index/qualifiers.rs`, `predicates.rs` and
`inference_rules.rs`; the rules are the `ONT` ones.

```mermaid
flowchart TB
    write["Markdown: [[B]], relation:: [[B]],<br/>front matter links, child bullets"]
    declared["Declared: predicates.json,<br/>rules/*.toml"]
    pass["Index pass parses the note"]
    typed{"Typed, or under a<br/>promote heading?"}
    plain["links<br/>backlinks, hover, graph edge"]
    edges["relation_edges<br/>authored, promoted or both"]
    quals["assertion_qualifiers<br/>by assertion_key"]
    checks["Domain, range and shape checks<br/>diagnostics only, never block a save"]
    infer["Inverse, symmetric, transitive,<br/>sub_property_of, derive_edge"]
    cache["cache_inferred_edges<br/>with depth and derivation trace"]
    show["Record panel, tree and graph views (lens),<br/>graph export, extension graph.traverse"]
    write --> pass
    declared --> pass
    pass --> plain
    pass --> typed
    typed -- "no" --> plain
    typed -- "yes" --> edges
    edges --> quals
    edges --> checks
    edges --> infer
    declared --> infer
    infer --> cache
    edges --> show
    cache --> show
```

## 15. Sequence diagram: shared editing

Only for notes that `.notes-app/collab.json` shares. There is no server: the person's sync
provider moves the files. From `collab.rs`, `session/collab.rs` and
`features/editor/collab.ts`.

```mermaid
sequenceDiagram
    autonumber
    participant EA as Editor A
    participant A as Core on device A
    participant F as Synced folder
    participant B as Core on device B
    participant EB as Editor B
    EA->>A: live_edit (typing)
    A->>F: append update to yrs/note/device-A/
    EA->>A: collab_materialize
    A->>F: take the lease, write note.md (revision-checked)
    F-)B: files arrive, watcher event
    EB->>B: collab_pull
    B->>F: read each device's contiguous updates
    alt logs complete
        B-->>EB: edit batches, applied without undo history
    else a gap or a bad hash
        B-->>EB: Waiting, retry with backoff
    end
    Note over A,B: If note.md has bytes no device materialized, writing pauses and the editor shows a three-way compare.
```

## 16. Sequence diagram: running an extension

Extensions are WebAssembly modules with no file or network access; `notes_host.request` is
their only import. From `crates/ext/` and `app/src-tauri/src/extensions.rs`.

```mermaid
sequenceDiagram
    autonumber
    actor Person
    participant UI as Command palette
    participant H as Host
    participant R as ExtensionRuntime
    participant M as WASM module
    participant S as VaultSession
    Person->>UI: runs an enabled command
    UI->>H: extension_run_command
    H->>R: invoke_entrypoint_with_host
    R->>M: call, with fuel, memory and time limits
    M->>R: notes_host.request (read, query, traverse)
    R->>S: SessionHost
    S-->>M: result
    M-->>H: result with proposed patches
    H-->>UI: shows the patches
    Person->>UI: confirms
    UI->>H: extension_apply_patches
    H->>S: revision-checked save, refused over an unsaved draft
```

## 17. Deployment diagram

From `docs/spec/storage-and-sync.md` and `crates/core/src/storage.rs`. Databases never live
inside the vault (REQ-STO-01, INV-IDX-02).

```mermaid
flowchart TB
    subgraph machine["«device» The person's computer"]
        subgraph proc["«execution environment» App process"]
            webview["«artifact» Renderer bundle + Comrak WASM<br/>(WebView)"]
            hostbin["«artifact» Tauri host + notes-core + notes-library"]
            wasm["«artifact» Extension modules<br/>(Wasmtime, no WASI)"]
        end
        cli["«artifact» notes (CLI)"]
        subgraph vault["«node» Vault folder (may be synced)"]
            md["Markdown notes and attachments"]
            appdir[".notes-app/<br/>vault.json, schemas, predicates, rules, views,<br/>layouts, themes, schemes, concepts, extensions,<br/>catalog events, yrs logs, materializations"]
        end
        subgraph appdata["«node» Per-user app data (never synced)"]
            pervault["vaults/(vault id)/<br/>index.sqlite, drafts.sqlite, device.json,<br/>journals, workspace state"]
            shared["sync.json, vaults.json,<br/>vocab packs, library indexes"]
        end
    end
    works["«node» Reference works<br/>(folders and EPUBs, read only)"]
    webview -- "Host API" --> hostbin
    hostbin --> wasm
    hostbin --> md
    hostbin --> appdir
    hostbin --> pervault
    hostbin --> shared
    hostbin --> works
    cli --> md
    cli --> appdir
    cli --> pervault
```
