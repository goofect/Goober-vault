# Contract fixtures for D128

Rule under test (frozen legacy text):

Extension manifests use a closed key set, a closed capability list, and `manifest_version` 1, and an extension module follows ABI v1: a core WASM module that exports `memory`, `alloc`, and one `(ptr, len) -> i64` function per entrypoint and imports only `notes_host.request`. An extension never runs until the user enables it on this device (`extensions-enabled.json`, outside the vault). Custom view renderers are reserved. The field tables, host requests, diagnostic codes, and fixture catalog are in `W4`.

Cases: not yet authored. Needed: manifest with an unknown key (rejected), unknown capability (rejected), `manifest_version` other than 1 (rejected), module importing anything but `notes_host.request` (rejected), and an enabled-state check that an extension never runs before the user enables it on this device.
