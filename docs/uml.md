# UML views of the app

Diagrams of the architecture in UML notation, drawn in Mermaid so GitHub renders them
and they change in the same pull request as the code they describe. Each diagram names
the files it is drawn from; when those change, update the diagram. The prose behind them
is in `docs/architecture.md`.

Mermaid has no package, component or deployment diagram, so those three are drawn as
flowcharts with UML stereotypes (`«package»`, `«component»`, `«node»`) in the labels.

## Package diagram: crates and core layers

Each arrow is a dependency («use»). Layers inside `notes-core` depend only downward;
`crates/core/tests/architecture.rs` fails if that stops being true.

```mermaid
flowchart TB
    subgraph app["«package» app/"]
        ui["«package» app/src<br/>SolidJS renderer"]
        host["«package» app/src-tauri<br/>notes-app (Host API)"]
    end
    cli["«package» crates/cli<br/>notes-cli"]
    ext["«package» crates/ext<br/>notes-ext (WASM runtime)"]
    subgraph core["«package» crates/core — notes-core"]
        session["«layer» Session<br/>session, session/*"]
        features["«layer» Features<br/>metadata, query, views, block_ops,<br/>ops, search, migrate, context, layouts"]
        store["«layer» Store<br/>vault, note, storage, catalog,<br/>index, drafts, lock, identity"]
        domain["«layer» Domain<br/>markdown, source_offset, formula,<br/>predicates, rules, fingerprint,<br/>value_type, diagnostic, error, platform"]
    end
    ui -- "Host API (Tauri invoke)" --> host
    host --> session
    host --> ext
    cli --> session
    cli --> store
    ext --> core
    session --> features
    features --> store
    store --> domain
    features --> domain
```

## Component diagram: one request through the app

Provided interfaces are the lollipops' names on the arrows. The renderer only ever
talks to `host`, and the core only ever talks back through `EventSink`.

```mermaid
flowchart LR
    subgraph renderer["«component» Renderer (WebView)"]
        screens["Screens<br/>features/*"]
        client["host client<br/>host/index.ts"]
        apis["Feature APIs<br/>host/api/*.ts"]
        transport["Transport<br/>host/transport.ts"]
        screens --> client --> apis --> transport
    end
    subgraph tauri["«component» Host (Rust)"]
        commands["Commands<br/>src-tauri/src/commands/*.rs"]
        state["AppState<br/>active vault, generation"]
        channel["Event forwarder<br/>(closure over the Tauri channels)"]
        commands --> state
    end
    subgraph corec["«component» notes-core"]
        facade["VaultSession<br/>(facade)"]
        sink(("EventSink"))
    end
    transport -- "invoke(command)" --> commands
    commands -- "method call" --> facade
    facade -- "publish(events)" --> sink
    sink -. "realized by" .- channel
    channel -- "{ generation, event }" --> transport
```

## Class diagram: the session and its parts

`*--` is composition (the part lives and dies with the whole), `o--` aggregation (shared
or replaceable), `..|>` realization of an interface, `..>` a dependency. Rust has no
inheritance; polymorphism comes from traits (`EventSink`) and closed enums (`Job`).

```mermaid
classDiagram
    direction LR
    class VaultSession {
        -shared: Arc~Shared~
        -jobs: SyncSender~Job~
        -worker: JoinHandle
        -live: Mutex~Map~String, LiveSession~~
        +opened: SyncReport
        +open(root, data_dir, sink) VaultSession
        +save_note(path, text, base) SaveOutcome
        +query_subscribe(request) QuerySubscription
        +plan_block_move(...) BlockMovePlan
        +rename(from, to) RenameReport
    }
    class Shared {
        -root: PathBuf
        -vault: RwLock~Arc~Vault~~
        -reader: Mutex~IndexReader~
        -save_lock: Mutex
        -published: RwLock
        -read_only: bool
    }
    class EventSink {
        <<trait>>
        +publish(events: Vec~VaultEvent~)
    }
    class Closure {
        Fn(Vec~VaultEvent~)
        host: forward to Tauri channels
        CLI and tests: collect or ignore
    }
    class MoveReports {
        -reports: Mutex~Map~String, BlockMoveReport~~
        +get(move_id) BlockMoveReport
        +catalog_pending(move_id) bool
        +remember(report)
        +publish(report) bool
        +forget(move_id)
    }
    class QuerySubscriptions {
        -subscriptions: Mutex~Map~String, Subscription~~
        +insert(id, request, rows)
        +remove(id) bool
        +requests() List
        +replace_rows(id, rows) RowChanges
        +move_day(previous, today) bool
    }
    class Catalog {
        append-only events per device
    }
    class Vault {
        tree snapshot
    }
    class IndexReader {
        read-only SQLite connection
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
    VaultSession ..> Job : sends to writer thread
    Shared "1" *-- "1" MoveReports
    Shared "1" *-- "1" QuerySubscriptions
    Shared "1" *-- "1" IndexReader
    Shared "1" o-- "1" Catalog
    Shared "1" o-- "1" Vault : current snapshot
    Shared "1" o-- "1" EventSink : sink
    Closure ..|> EventSink
```

## Sequence diagram: saving a note

From `host/api/editor.ts` (`noteSave`), `commands/editor.rs` (`note_save`) and
`session/edits.rs` (`save_note`). A stale base revision returns `Conflict` and writes
nothing; a catalog problem after the write is reported, never turned into a failed save.

```mermaid
sequenceDiagram
    autonumber
    actor Person
    participant UI as Editor (renderer)
    participant Host as note_save (host)
    participant S as VaultSession
    participant V as Vault (files)
    participant W as Writer thread
    participant Sink as EventSink
    Person->>UI: edits, then save
    UI->>Host: invoke("note_save", path, text, base)
    Host->>S: save_note(path, text, base)
    S->>S: take save_lock, mark path touched
    S->>V: save_note(path, text, base)
    alt base matches the file on disk
        V-->>S: Saved { revision }
        S->>S: preserve block identities in catalog
        S-)W: Job::Saved
        S-->>Host: Saved { revision }
        Host-->>UI: Saved
        W->>W: coalesce (120 ms, at most 1 s)
        W->>W: hash touched paths, parse, write index
        W->>W: publish index + snapshot together
        W->>Sink: publish([IndexUpdated, ...])
        Sink-->>UI: { generation, event }
    else file changed since base
        V-->>S: Conflict { disk }
        S-->>Host: Conflict { disk }
        Host-->>UI: Conflict, shown in three-way compare
    end
```

## State machine diagram: the index writer thread

From `run_worker` and `take_job` in `session.rs`. One thread owns the SQLite writer, so
there is never more than one pass at a time.

```mermaid
stateDiagram-v2
    [*] --> Idle: open (initial sync done)
    Idle --> Coalescing: Changed / Saved / Reconcile / Rebuild
    Idle --> Idle: 30 s quiet / WAL checkpoint
    Coalescing --> Coalescing: another job within 120 ms
    Coalescing --> Pass: queue quiet or 1 s passed
    state Pass {
        [*] --> Choose
        Choose --> Incremental: only touched paths
        Choose --> FullReconcile: queue overflowed or watcher rescan
        Choose --> Rebuild: Rebuild requested
        Incremental --> Commit
        FullReconcile --> Commit
        Rebuild --> Commit
        Commit --> Busy: SQLite busy
        Busy --> Commit: retry after 100, 200, 300 ms
    }
    Pass --> Publish: committed
    Pass --> Failed: still busy or error
    Failed --> Idle: IndexFailed event, next pass is a full reconcile
    Publish --> Idle: events sent, query subscriptions refreshed
    Idle --> [*]: Stop
```

## Deployment diagram: where things run and live

```mermaid
flowchart TB
    subgraph machine["«device» The person's computer"]
        subgraph proc["«execution environment» App process"]
            webview["«artifact» Renderer bundle<br/>(WebView)"]
            hostbin["«artifact» Tauri host + notes-core"]
            wasm["«artifact» Extension modules<br/>(Wasmtime, no WASI)"]
        end
        subgraph vault["«node» Vault folder (may be synced)"]
            md["Markdown notes"]
            appdir[".notes-app/<br/>schemas, views, layouts,<br/>catalog events, themes, extensions"]
        end
        subgraph appdata["«node» Per-user app data (never synced)"]
            index["index.sqlite (rebuildable)"]
            drafts["drafts.sqlite"]
            journal["rename journals, device ID,<br/>sync.json, workspace state"]
        end
    end
    hostbin --> md
    hostbin --> appdir
    hostbin --> index
    hostbin --> drafts
    hostbin --> journal
    hostbin --> wasm
    webview -- "Host API" --> hostbin
```
