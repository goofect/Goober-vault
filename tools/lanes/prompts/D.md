Lane D: the extension runtime and declarative slots.

Read roadmap section 8 W4 and D49.

- Runtime and limits come before any extension UI, and each limit ships with its misbehavior test.
- Capabilities are declared in the manifest, default-deny, approved by the person, stored per plugin, revocable, and never synced with the vault.
- Plugins get no raw filesystem, SQL, DOM or shared JavaScript heap, and no network. They reach data only through capability-granted Host APIs, each call with a timeout.
- One shared Engine, a disposable Store per plugin, epoch interruption for CPU limits, memory and host-call rate limits.
- Slots render only vetted SolidJS primitives inside host-owned size limits. A malformed or oversized message fails closed and is reported against the plugin.
- Every failure leaves the window, index and vault intact.
Lane D: WebAssembly extensions (roadmap W4).

Your sandbox has no network. wasmtime 51.0.1 and its dependencies are already in the Cargo package cache: add it with that version and build with --offline.
