use std::collections::{HashMap, HashSet};
use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use wasmtime::{
    Caller, Config, Engine, Extern, ExternType, FuncType, Linker, Module, ResourceLimiter, Store,
    StoreLimits, StoreLimitsBuilder, Trap, ValType,
};

use crate::{
    Capability, Entrypoint, EntrypointResult, ExtensionDiagnostic, ExtensionManifest,
    HostQuerySpec, HostRequestContext, HostRequestHandler, HostTraverseSpec,
    validate_entrypoint_payload, validate_entrypoint_result,
};

const MAX_ABI_BYTES: usize = 1_048_576;
const DEFAULT_MEMORY_MIB: u32 = 32;
const DEFAULT_FUEL: u32 = 5_000_000;
const DEFAULT_TIMEOUT_MS: u32 = 250;
/// Untaken diagnostics kept per invocation and per runtime, so a guest cannot grow host memory.
const MAX_DIAGNOSTICS: usize = 100;
struct StoreData {
    limits: StoreLimits,
    memory_bytes: usize,
    memory_limit_exceeded: bool,
    capabilities: HashSet<Capability>,
    host: Option<Arc<dyn HostRequestHandler>>,
    host_request_active: Arc<AtomicBool>,
    deadline: Instant,
    host_timed_out: bool,
    diagnostics: Vec<ExtensionDiagnostic>,
}

impl ResourceLimiter for StoreData {
    fn memory_growing(
        &mut self,
        current: usize,
        desired: usize,
        maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        if desired > self.memory_bytes {
            self.memory_limit_exceeded = true;
            return Err(wasmtime::Error::msg(
                "The extension exceeded its memory limit.",
            ));
        }
        ResourceLimiter::memory_growing(&mut self.limits, current, desired, maximum)
    }

    fn memory_grow_failed(&mut self, error: wasmtime::Error) -> wasmtime::Result<()> {
        self.memory_limit_exceeded = true;
        Err(error)
    }

    fn table_growing(
        &mut self,
        current: usize,
        desired: usize,
        maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        ResourceLimiter::table_growing(&mut self.limits, current, desired, maximum)
    }

    fn table_grow_failed(&mut self, error: wasmtime::Error) -> wasmtime::Result<()> {
        ResourceLimiter::table_grow_failed(&mut self.limits, error)
    }

    fn instances(&self) -> usize {
        ResourceLimiter::instances(&self.limits)
    }

    fn tables(&self) -> usize {
        ResourceLimiter::tables(&self.limits)
    }

    fn memories(&self) -> usize {
        ResourceLimiter::memories(&self.limits)
    }
}

/// A validated ABI v1 extension module. Each call gets an isolated Wasmtime store.
pub struct ExtensionRuntime {
    engine: Engine,
    module: Module,
    entrypoints: HashMap<String, String>,
    entrypoint_specs: HashMap<String, Entrypoint>,
    memory_bytes: usize,
    fuel: u64,
    timeout: Duration,
    invocation: Mutex<()>,
    host_request_active: Arc<AtomicBool>,
    capabilities: HashSet<Capability>,
    diagnostics: Mutex<Vec<ExtensionDiagnostic>>,
}

impl ExtensionRuntime {
    /// Compiles and validates a module against its parsed manifest.
    pub fn new(manifest: &ExtensionManifest, wasm: &[u8]) -> Result<Self, ExtensionDiagnostic> {
        Self::new_with_fuel_cap(manifest, wasm, None)
    }

    #[cfg(test)]
    pub(crate) fn new_with_test_fuel(
        manifest: &ExtensionManifest,
        wasm: &[u8],
        fuel: u64,
    ) -> Result<Self, ExtensionDiagnostic> {
        Self::new_with_fuel_cap(manifest, wasm, Some(fuel))
    }

    fn new_with_fuel_cap(
        manifest: &ExtensionManifest,
        wasm: &[u8],
        test_fuel: Option<u64>,
    ) -> Result<Self, ExtensionDiagnostic> {
        let memory_mib = checked_limit(
            manifest
                .limits
                .as_ref()
                .and_then(|limits| limits.memory_mib),
            DEFAULT_MEMORY_MIB,
            "memory_mib",
        )?;
        let fuel = match manifest.limits.as_ref().and_then(|limits| limits.fuel) {
            Some(fuel) => u64::from(checked_limit(Some(fuel), DEFAULT_FUEL, "fuel")?),
            None => test_fuel.unwrap_or(u64::from(DEFAULT_FUEL)),
        };
        let timeout_ms = checked_limit(
            manifest
                .limits
                .as_ref()
                .and_then(|limits| limits.timeout_ms),
            DEFAULT_TIMEOUT_MS,
            "timeout_ms",
        )?;
        let memory_bytes = memory_mib as usize * 1_048_576;

        let mut config = Config::new();
        // Wasmtime charges bulk memory and table operations against fuel by size.
        config
            .consume_fuel(true)
            .epoch_interruption(true)
            .wasm_multi_memory(false)
            .wasm_memory64(false);
        let engine = Engine::new(&config)
            .map_err(|error| bad_module(format!("Could not create Wasmtime engine: {error}")))?;
        let module = Module::new(&engine, wasm)
            .map_err(|error| bad_module(format!("Module could not be compiled: {error}")))?;

        validate_imports(&module)?;
        validate_exports(&module, manifest, memory_bytes)?;

        let entrypoints = manifest
            .entrypoints
            .iter()
            .map(|entrypoint| (entrypoint.name.clone(), entrypoint.export.clone()))
            .collect();
        let entrypoint_specs = manifest
            .entrypoints
            .iter()
            .cloned()
            .map(|entrypoint| (entrypoint.name.clone(), entrypoint))
            .collect();
        Ok(Self {
            engine,
            module,
            entrypoints,
            entrypoint_specs,
            memory_bytes,
            fuel,
            timeout: Duration::from_millis(u64::from(timeout_ms)),
            invocation: Mutex::new(()),
            host_request_active: Arc::new(AtomicBool::new(false)),
            capabilities: manifest.capabilities.iter().copied().collect(),
            diagnostics: Mutex::new(Vec::new()),
        })
    }

    /// Calls a manifest entrypoint with a UTF-8 JSON payload and returns its JSON result bytes.
    pub fn invoke(&self, entrypoint: &str, payload: &[u8]) -> Result<Vec<u8>, ExtensionDiagnostic> {
        self.invoke_with_optional_host(entrypoint, payload, None)
    }

    /// Calls an entrypoint with the host operations available to `notes_host.request`.
    pub fn invoke_with_host(
        &self,
        entrypoint: &str,
        payload: &[u8],
        host: Arc<dyn HostRequestHandler>,
    ) -> Result<Vec<u8>, ExtensionDiagnostic> {
        self.invoke_with_optional_host(entrypoint, payload, Some(host))
    }

    /// Invokes an entrypoint and validates its JSON against the manifest-declared kind.
    pub fn invoke_entrypoint(
        &self,
        entrypoint: &str,
        payload: &[u8],
    ) -> Result<EntrypointResult, ExtensionDiagnostic> {
        self.invoke_entrypoint_with_optional_host(entrypoint, payload, None)
    }

    /// Invokes and validates an entrypoint while serving its declared host requests.
    pub fn invoke_entrypoint_with_host(
        &self,
        entrypoint: &str,
        payload: &[u8],
        host: Arc<dyn HostRequestHandler>,
    ) -> Result<EntrypointResult, ExtensionDiagnostic> {
        self.invoke_entrypoint_with_optional_host(entrypoint, payload, Some(host))
    }

    /// Takes diagnostics recorded during completed invocations.
    pub fn take_diagnostics(&self) -> Vec<ExtensionDiagnostic> {
        std::mem::take(
            &mut *self
                .diagnostics
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        )
    }

    fn invoke_with_optional_host(
        &self,
        entrypoint: &str,
        payload: &[u8],
        host: Option<Arc<dyn HostRequestHandler>>,
    ) -> Result<Vec<u8>, ExtensionDiagnostic> {
        if payload.len() > MAX_ABI_BYTES
            || serde_json::from_slice::<serde_json::Value>(payload).is_err()
        {
            return Err(bad_result(
                "Payload must be valid JSON within the 1 MiB limit.",
            ));
        }
        let export = self
            .entrypoints
            .get(entrypoint)
            .ok_or_else(|| bad_result("Invocation names an undeclared entrypoint."))?;
        let _invocation = self
            .invocation
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut capabilities = self.capabilities.clone();
        // An importer works from the file it is handed; it never reads the vault.
        if self
            .entrypoint_specs
            .get(entrypoint)
            .is_some_and(|spec| spec.kind == crate::EntrypointKind::Importer)
        {
            capabilities.remove(&Capability::ReadNotes);
            capabilities.remove(&Capability::ReadIndex);
        }
        let result = self.invoke_in_fresh_store(export, payload, host, capabilities)?;
        Ok(result)
    }

    fn invoke_entrypoint_with_optional_host(
        &self,
        entrypoint: &str,
        payload: &[u8],
        host: Option<Arc<dyn HostRequestHandler>>,
    ) -> Result<EntrypointResult, ExtensionDiagnostic> {
        let spec = self
            .entrypoint_specs
            .get(entrypoint)
            .ok_or_else(|| bad_result("Invocation names an undeclared entrypoint."))?;
        validate_entrypoint_payload(spec, payload)?;
        let bytes = self.invoke_with_optional_host(entrypoint, payload, host)?;
        let capabilities = self.capabilities.iter().copied().collect::<Vec<_>>();
        validate_entrypoint_result(spec, &capabilities, &bytes)
    }

    fn invoke_in_fresh_store(
        &self,
        export: &str,
        payload: &[u8],
        host: Option<Arc<dyn HostRequestHandler>>,
        capabilities: HashSet<Capability>,
    ) -> Result<Vec<u8>, ExtensionDiagnostic> {
        let limits = StoreLimitsBuilder::new()
            .memory_size(self.memory_bytes)
            .table_elements(self.memory_bytes / std::mem::size_of::<usize>())
            .tables(1)
            .memories(1)
            .build();
        let deadline = Instant::now() + self.timeout;
        let mut store = Store::new(
            &self.engine,
            StoreData {
                limits,
                memory_bytes: self.memory_bytes,
                memory_limit_exceeded: false,
                capabilities,
                host,
                host_request_active: Arc::clone(&self.host_request_active),
                deadline,
                host_timed_out: false,
                diagnostics: Vec::new(),
            },
        );
        store.limiter(|data| data);
        store
            .set_fuel(self.fuel)
            .map_err(|error| bad_module(format!("Could not configure the fuel limit: {error}")))?;
        store.set_epoch_deadline(1);

        let watchdog = EpochWatchdog::start(self.engine.clone(), deadline)?;
        let result = (|| -> Result<Vec<u8>, wasmtime::Error> {
            let mut linker = Linker::new(&self.engine);
            linker.func_wrap("notes_host", "request", host_request)?;
            let instance = linker.instantiate(&mut store, &self.module)?;
            let memory = instance
                .get_memory(&mut store, "memory")
                .ok_or_else(|| wasmtime::Error::msg("The module has no exported memory."))?;
            let alloc = instance.get_typed_func::<i32, i32>(&mut store, "alloc")?;
            let payload_ptr = alloc.call(&mut store, payload.len() as i32)? as u32 as usize;
            let payload_end = payload_ptr
                .checked_add(payload.len())
                .filter(|end| *end <= memory.data_size(&store))
                .ok_or_else(|| {
                    wasmtime::Error::msg("The allocator returned an invalid payload range.")
                })?;
            if payload_end > payload_ptr {
                memory.write(&mut store, payload_ptr, payload)?;
            }

            let entrypoint = instance.get_typed_func::<(i32, i32), i64>(&mut store, export)?;
            let packed = entrypoint.call(
                &mut store,
                (payload_ptr as u32 as i32, payload.len() as i32),
            )? as u64;
            if packed == 0 {
                return Ok(b"{}".to_vec());
            }

            let result_ptr = (packed >> 32) as u32 as usize;
            let result_len = packed as u32 as usize;
            if result_len > MAX_ABI_BYTES {
                return Err(wasmtime::Error::msg("The result exceeds the 1 MiB limit."));
            }
            let result_end = result_ptr
                .checked_add(result_len)
                .filter(|end| *end <= memory.data_size(&store))
                .ok_or_else(|| {
                    wasmtime::Error::msg("The result points outside exported memory.")
                })?;
            let mut result = vec![0; result_len];
            if result_end > result_ptr {
                memory.read(&store, result_ptr, &mut result)?;
            }
            serde_json::from_slice::<serde_json::Value>(&result)
                .map_err(|_| wasmtime::Error::msg("The result is not valid UTF-8 JSON."))?;
            Ok(result)
        })();
        {
            let mut diagnostics = self
                .diagnostics
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            diagnostics.append(&mut store.data_mut().diagnostics);
            diagnostics.truncate(MAX_DIAGNOSTICS);
        }
        let timed_out = watchdog.stop();
        finish_invocation(
            result,
            timed_out,
            store.data().host_timed_out,
            store.data().memory_limit_exceeded,
        )
    }
}

fn finish_invocation(
    result: Result<Vec<u8>, wasmtime::Error>,
    timed_out: bool,
    host_timed_out: bool,
    memory_limit_exceeded: bool,
) -> Result<Vec<u8>, ExtensionDiagnostic> {
    if host_timed_out || (timed_out && result.is_ok()) {
        return Err(diagnostic(
            "extension.timeout",
            "The extension exceeded its wall-clock limit.",
        ));
    }
    result.map_err(|error| invocation_diagnostic(error, timed_out, memory_limit_exceeded))
}

fn checked_limit(
    configured: Option<u32>,
    default: u32,
    name: &str,
) -> Result<u32, ExtensionDiagnostic> {
    match configured {
        Some(value) if (1..=default).contains(&value) => Ok(value),
        Some(_) => Err(diagnostic(
            "extension.manifest_invalid",
            format!("limits.{name} is outside its allowed range."),
        )),
        None => Ok(default),
    }
}

fn validate_imports(module: &Module) -> Result<(), ExtensionDiagnostic> {
    for import in module.imports() {
        let valid_request = import.module() == "notes_host"
            && import.name() == "request"
            && matches!(import.ty(), ExternType::Func(ref ty) if function_has_signature(ty, &[ValType::I32, ValType::I32], &[ValType::I64]));
        if !valid_request {
            return Err(bad_module(format!(
                "Unsupported module import '{}.{}'.",
                import.module(),
                import.name()
            )));
        }
    }
    Ok(())
}

fn validate_exports(
    module: &Module,
    manifest: &ExtensionManifest,
    memory_limit: usize,
) -> Result<(), ExtensionDiagnostic> {
    let exports = module
        .exports()
        .map(|export| (export.name().to_owned(), export.ty()))
        .collect::<HashMap<_, _>>();
    let memory = match exports.get("memory") {
        Some(ExternType::Memory(memory)) if !memory.is_64() && !memory.is_shared() => memory,
        _ => {
            return Err(bad_module(
                "The module must export 32-bit memory as 'memory'.".into(),
            ));
        }
    };
    if memory
        .minimum()
        .checked_mul(memory.page_size())
        .is_none_or(|bytes| bytes > memory_limit as u64)
    {
        return Err(diagnostic(
            "extension.memory",
            "The module's initial memory exceeds its configured limit.",
        ));
    }
    if !matches!(exports.get("alloc"), Some(ExternType::Func(ty)) if function_has_signature(ty, &[ValType::I32], &[ValType::I32]))
    {
        return Err(bad_module(
            "The module must export alloc(i32) -> i32.".into(),
        ));
    }
    for entrypoint in &manifest.entrypoints {
        if !matches!(exports.get(&entrypoint.export), Some(ExternType::Func(ty)) if function_has_signature(ty, &[ValType::I32, ValType::I32], &[ValType::I64]))
        {
            return Err(bad_module(format!(
                "Entrypoint '{}' must export a function with signature (i32, i32) -> i64.",
                entrypoint.name
            )));
        }
    }
    Ok(())
}

fn function_has_signature(function: &FuncType, params: &[ValType], results: &[ValType]) -> bool {
    let matches = |actual: Vec<ValType>, expected: &[ValType]| {
        actual.len() == expected.len()
            && actual
                .iter()
                .zip(expected)
                .all(|(actual, expected)| ValType::eq(actual, expected))
    };
    matches(function.params().collect(), params) && matches(function.results().collect(), results)
}

fn host_request(mut caller: Caller<'_, StoreData>, ptr: i32, len: i32) -> wasmtime::Result<i64> {
    let memory = caller
        .get_export("memory")
        .and_then(Extern::into_memory)
        .ok_or_else(|| wasmtime::Error::msg("The module has no exported memory."))?;
    let request_valid = len >= 0
        && (len as usize) <= MAX_ABI_BYTES
        && (ptr as u32 as usize)
            .checked_add(len as usize)
            .is_some_and(|end| end <= memory.data_size(&caller));
    let response = if request_valid {
        let start = ptr as u32 as usize;
        let end = start + len as usize;
        let request = memory.data(&caller)[start..end].to_vec();
        respond_to_request(caller.data_mut(), &request)
    } else {
        bad_request_response(
            caller.data_mut(),
            "The host request points outside guest memory or exceeds 1 MiB.",
        )
    };
    let alloc = caller
        .get_export("alloc")
        .and_then(Extern::into_func)
        .ok_or_else(|| wasmtime::Error::msg("The module has no allocator export."))?
        .typed::<i32, i32>(&caller)?;
    let response_ptr = alloc.call(&mut caller, response.len() as i32)? as u32 as usize;
    let response_end = response_ptr
        .checked_add(response.len())
        .filter(|end| *end <= memory.data_size(&caller))
        .ok_or_else(|| wasmtime::Error::msg("The allocator returned an invalid response range."))?;
    if response_end > response_ptr {
        memory.write(&mut caller, response_ptr, &response)?;
    }
    Ok((((response_ptr as u64) << 32) | response.len() as u64) as i64)
}

enum HostRequest {
    NoteRead(String),
    QueryRun { spec: HostQuerySpec, limit: u32 },
    OntologySchemes,
    OntologyPredicates,
    GraphTraverse(HostTraverseSpec),
}

fn respond_to_request(data: &mut StoreData, request: &[u8]) -> Vec<u8> {
    let request = match parse_host_request(request) {
        Ok(request) => request,
        Err(message) => return bad_request_response(data, message),
    };
    let required = match request {
        HostRequest::NoteRead(_) => Capability::ReadNotes,
        HostRequest::QueryRun { .. }
        | HostRequest::OntologySchemes
        | HostRequest::OntologyPredicates
        | HostRequest::GraphTraverse(_) => Capability::ReadIndex,
    };
    if !data.capabilities.contains(&required) {
        return error_response(
            data,
            "extension.capability_denied",
            format!(
                "The extension lacks the '{}' capability.",
                required.as_str()
            ),
        );
    }

    let Some(host) = data.host.as_ref().map(Arc::clone) else {
        return bad_request_response(data, "Host request handling is unavailable.");
    };
    if data.deadline <= Instant::now() {
        data.host_timed_out = true;
        return error_response(
            data,
            "extension.timeout",
            "The extension exceeded its wall-clock limit.",
        );
    }
    let Some(worker_guard) = HostRequestWorkerGuard::acquire(Arc::clone(&data.host_request_active))
    else {
        return bad_request_response(data, "A previous host request is still running.");
    };
    let context = HostRequestContext::new();
    let worker_context = context.clone();
    let (response_tx, response_rx) = mpsc::sync_channel(1);
    let spawned = thread::Builder::new()
        .name("extension-host-request".into())
        .spawn(move || {
            let _worker_guard = worker_guard;
            let _ = response_tx.send(run_host_request(host.as_ref(), request, &worker_context));
        });
    let worker = match spawned {
        Ok(worker) => worker,
        Err(_) => return bad_request_response(data, "The host request could not be started."),
    };
    wait_for_host_response(data, context, response_rx, worker, data.deadline)
}

struct HostRequestWorkerGuard(Arc<AtomicBool>);

impl HostRequestWorkerGuard {
    fn acquire(active: Arc<AtomicBool>) -> Option<Self> {
        active
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .ok()
            .map(|_| Self(active))
    }
}

impl Drop for HostRequestWorkerGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

fn wait_for_host_response(
    data: &mut StoreData,
    context: HostRequestContext,
    response_rx: mpsc::Receiver<Result<Vec<u8>, String>>,
    worker: JoinHandle<()>,
    deadline: Instant,
) -> Vec<u8> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        data.host_timed_out = true;
        context.cancel();
        drop(worker);
        return error_response(
            data,
            "extension.timeout",
            "The extension exceeded its wall-clock limit.",
        );
    }
    match response_rx.recv_timeout(remaining) {
        Ok(result) => {
            let worker_panicked = worker.join().is_err();
            if Instant::now() >= deadline {
                data.host_timed_out = true;
                error_response(
                    data,
                    "extension.timeout",
                    "The extension exceeded its wall-clock limit.",
                )
            } else if worker_panicked {
                bad_request_response(data, "The host could not complete the request.")
            } else {
                match result {
                    Ok(response) => response,
                    Err(_) => {
                        bad_request_response(data, "The host could not complete the request.")
                    }
                }
            }
        }
        Err(mpsc::RecvTimeoutError::Timeout) => {
            data.host_timed_out = true;
            context.cancel();
            drop(worker);
            error_response(
                data,
                "extension.timeout",
                "The extension exceeded its wall-clock limit.",
            )
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            let _ = worker.join();
            bad_request_response(data, "The host could not complete the request.")
        }
    }
}

fn run_host_request(
    host: &dyn HostRequestHandler,
    request: HostRequest,
    context: &HostRequestContext,
) -> Result<Vec<u8>, String> {
    let mut response = BoundedResponse::new(MAX_ABI_BYTES);
    match request {
        HostRequest::NoteRead(note) => host.note_read(&note, context, &mut response)?,
        HostRequest::QueryRun { spec, limit } => {
            host.query_run(spec, limit, context, &mut response)?
        }
        HostRequest::OntologySchemes => host.ontology_get_schemes(context, &mut response)?,
        HostRequest::OntologyPredicates => host.ontology_get_predicates(context, &mut response)?,
        HostRequest::GraphTraverse(spec) => host.graph_traverse(spec, context, &mut response)?,
    }
    Ok(response.bytes)
}

struct BoundedResponse {
    bytes: Vec<u8>,
    limit: usize,
}

impl BoundedResponse {
    fn new(limit: usize) -> Self {
        Self {
            bytes: Vec::with_capacity(limit),
            limit,
        }
    }
}

impl Write for BoundedResponse {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > self.limit.saturating_sub(self.bytes.len()) {
            return Err(io::Error::other(
                "The host response exceeds the 1 MiB limit.",
            ));
        }
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn parse_host_request(bytes: &[u8]) -> Result<HostRequest, String> {
    let request: serde_json::Value = serde_json::from_slice(bytes)
        .map_err(|error| format!("The host request is not valid JSON: {error}"))?;
    let object = request
        .as_object()
        .ok_or_else(|| "The host request must be a JSON object.".to_owned())?;
    match object.get("op").and_then(serde_json::Value::as_str) {
        Some("note.read")
            if object
                .keys()
                .all(|key| ["op", "note"].contains(&key.as_str())) =>
        {
            let note = object
                .get("note")
                .and_then(serde_json::Value::as_str)
                .filter(|note| !note.trim().is_empty())
                .ok_or_else(|| {
                    "note.read requires a non-empty note path or entity ID.".to_owned()
                })?;
            Ok(HostRequest::NoteRead(note.to_owned()))
        }
        Some("query.run")
            if object
                .keys()
                .all(|key| ["op", "spec", "limit"].contains(&key.as_str())) =>
        {
            let spec = parse_query_spec(
                object
                    .get("spec")
                    .cloned()
                    .ok_or_else(|| "query.run requires a typed spec.".to_owned())?,
            )?;
            let limit = match object.get("limit") {
                None => 1000,
                Some(limit) => limit
                    .as_u64()
                    .filter(|limit| (1..=1000).contains(limit))
                    .ok_or_else(|| "query.run limit must be from 1 to 1,000.".to_owned())?
                    as u32,
            };
            Ok(HostRequest::QueryRun { spec, limit })
        }
        Some("ontology.get_schemes") if object.len() == 1 => Ok(HostRequest::OntologySchemes),
        Some("ontology.get_predicates") if object.len() == 1 => Ok(HostRequest::OntologyPredicates),
        Some("graph.traverse")
            if object.keys().all(|key| {
                [
                    "op",
                    "start",
                    "predicate",
                    "direction",
                    "max_depth",
                    "limit",
                    "include_inferred",
                ]
                .contains(&key.as_str())
            }) =>
        {
            parse_traverse(object).map(HostRequest::GraphTraverse)
        }
        Some(_) => Err("The host request operation or its fields are invalid.".into()),
        None => Err("The host request requires a string op.".into()),
    }
}

fn parse_traverse(
    object: &serde_json::Map<String, serde_json::Value>,
) -> Result<HostTraverseSpec, String> {
    let text = |key: &str| {
        object
            .get(key)
            .and_then(serde_json::Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .map(str::to_owned)
            .ok_or_else(|| format!("graph.traverse requires a non-empty {key}."))
    };
    let incoming = match object.get("direction").map(serde_json::Value::as_str) {
        None | Some(Some("outgoing")) => false,
        Some(Some("incoming")) => true,
        Some(_) => return Err("graph.traverse direction must be outgoing or incoming.".into()),
    };
    let max_depth = match object.get("max_depth") {
        None => None,
        Some(depth) => Some(
            depth
                .as_u64()
                .filter(|depth| (1..=32).contains(depth))
                .ok_or_else(|| "graph.traverse max_depth must be from 1 to 32.".to_owned())?
                as u8,
        ),
    };
    let limit = match object.get("limit") {
        None => 1000,
        Some(limit) => limit
            .as_u64()
            .filter(|limit| (1..=1000).contains(limit))
            .ok_or_else(|| "graph.traverse limit must be from 1 to 1,000.".to_owned())?
            as u32,
    };
    let include_inferred = match object.get("include_inferred") {
        None => true,
        Some(value) => value
            .as_bool()
            .ok_or_else(|| "graph.traverse include_inferred must be a boolean.".to_owned())?,
    };
    Ok(HostTraverseSpec {
        start: text("start")?,
        predicate: text("predicate")?,
        incoming,
        max_depth,
        limit,
        include_inferred,
    })
}

fn parse_query_spec(value: serde_json::Value) -> Result<HostQuerySpec, String> {
    if let Some(object) = value.as_object()
        && object.contains_key("view")
    {
        if object.len() != 1 {
            return Err("A saved view reference may contain only its view ID.".into());
        }
        let id = object
            .get("view")
            .and_then(serde_json::Value::as_str)
            .filter(|id| !id.trim().is_empty())
            .ok_or_else(|| "A saved view reference needs a non-empty view ID.".to_owned())?;
        return Ok(HostQuerySpec::SavedView(id.to_owned()));
    }
    if contains_sql_key(&value) {
        return Err("SQL is not accepted by query.run.".into());
    }
    let view: notes_core::views::SavedViewSpec = serde_json::from_value(value)
        .map_err(|error| format!("query.run spec is not a typed view: {error}"))?;
    view.validate()
        .map_err(|error| format!("query.run view is invalid: {error}"))?;
    Ok(HostQuerySpec::Inline(Box::new(view)))
}

fn contains_sql_key(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::Object(object) => {
            object.keys().any(|key| key.eq_ignore_ascii_case("sql"))
                || object.values().any(contains_sql_key)
        }
        serde_json::Value::Array(values) => values.iter().any(contains_sql_key),
        _ => false,
    }
}

fn bad_request_response(data: &mut StoreData, message: impl Into<String>) -> Vec<u8> {
    error_response(data, "extension.bad_request", message)
}

fn error_response(data: &mut StoreData, code: &str, message: impl Into<String>) -> Vec<u8> {
    let message = message.into().chars().take(1024).collect::<String>();
    if data.diagnostics.len() < MAX_DIAGNOSTICS {
        data.diagnostics.push(ExtensionDiagnostic {
            code: code.to_owned(),
            message: message.clone(),
        });
    }
    serde_json::to_vec(&serde_json::json!({
        "error": { "code": code, "message": message }
    }))
    .expect("host error response is serializable")
}

struct EpochWatchdog {
    cancel: Sender<()>,
    worker: Option<JoinHandle<()>>,
    expired: Arc<AtomicBool>,
}

impl EpochWatchdog {
    fn start(engine: Engine, deadline: Instant) -> Result<Self, ExtensionDiagnostic> {
        let (cancel, wait) = mpsc::channel();
        let expired = Arc::new(AtomicBool::new(false));
        let thread_expired = Arc::clone(&expired);
        let worker = thread::Builder::new()
            .name("extension-watchdog".into())
            .spawn(move || {
                if wait
                    .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                    .is_err()
                {
                    thread_expired.store(true, Ordering::SeqCst);
                    engine.increment_epoch();
                }
            })
            .map_err(|error| {
                diagnostic(
                    "extension.timeout",
                    format!("Could not start the extension watchdog: {error}"),
                )
            })?;
        Ok(Self {
            cancel,
            worker: Some(worker),
            expired,
        })
    }

    fn stop(mut self) -> bool {
        self.cancel_worker();
        self.expired.load(Ordering::SeqCst)
    }

    fn cancel_worker(&mut self) {
        let _ = self.cancel.send(());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Drop for EpochWatchdog {
    fn drop(&mut self) {
        self.cancel_worker();
    }
}

fn invocation_diagnostic(
    error: wasmtime::Error,
    timed_out: bool,
    memory_limit_exceeded: bool,
) -> ExtensionDiagnostic {
    if memory_limit_exceeded {
        return diagnostic(
            "extension.memory",
            "The extension exceeded its memory limit.",
        );
    }
    if let Some(trap) = error.downcast_ref::<Trap>() {
        match trap {
            Trap::OutOfFuel => {
                return diagnostic("extension.fuel", "The extension exhausted its fuel limit.");
            }
            Trap::Interrupt if timed_out => {
                return diagnostic(
                    "extension.timeout",
                    "The extension exceeded its wall-clock limit.",
                );
            }
            _ => return diagnostic("extension.trap", "The extension trapped during invocation."),
        }
    }
    bad_result(format!("The extension invocation failed: {error}"))
}

fn bad_module(message: String) -> ExtensionDiagnostic {
    diagnostic("extension.bad_module", message)
}

fn bad_result(message: impl Into<String>) -> ExtensionDiagnostic {
    diagnostic("extension.bad_result", message.into())
}

fn diagnostic(code: &str, message: impl Into<String>) -> ExtensionDiagnostic {
    ExtensionDiagnostic {
        code: code.to_owned(),
        message: message.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::finish_invocation;
    use super::{
        BoundedResponse, Capability, HostRequestContext, MAX_ABI_BYTES, StoreData,
        StoreLimitsBuilder, wait_for_host_response,
    };
    use serde_json::Value;
    use std::collections::HashSet;
    use std::io::Write;
    use std::sync::mpsc;
    use std::sync::{Arc, atomic::AtomicBool};
    use std::thread;
    use std::time::{Duration, Instant};

    #[test]
    fn host_response_buffer_stops_at_one_mib() {
        let mut response = BoundedResponse::new(MAX_ABI_BYTES);
        response
            .write_all(&vec![b'x'; MAX_ABI_BYTES - 1])
            .expect("write up to the response budget");

        assert!(response.write_all(b"xx").is_err());
        assert_eq!(response.bytes.len(), MAX_ABI_BYTES - 1);
        assert!(response.bytes.capacity() <= MAX_ABI_BYTES);
    }

    #[test]
    fn expired_watchdog_rejects_a_successful_wasm_result() {
        let diagnostic = finish_invocation(Ok(b"{}".to_vec()), true, false, false).unwrap_err();
        assert_eq!(diagnostic.code, "extension.timeout");
    }

    #[test]
    fn timed_out_host_request_does_not_wait_for_a_cancellation_ignoring_worker() {
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let (finished_tx, finished_rx) = mpsc::channel();
        let context = HostRequestContext::new();
        let (response_tx, response_rx) = mpsc::sync_channel(1);
        let worker = thread::spawn(move || {
            started_tx.send(()).expect("report started host work");
            // Bounded, so a wait that joins the worker fails the test instead of hanging it.
            let _ = release_rx.recv_timeout(Duration::from_secs(5));
            let _ = response_tx.send(Ok(Vec::new()));
            finished_tx.send(()).expect("report finished host work");
        });
        started_rx
            .recv_timeout(Duration::from_millis(100))
            .expect("host request started");

        let mut data = StoreData {
            limits: StoreLimitsBuilder::new().build(),
            memory_bytes: 0,
            memory_limit_exceeded: false,
            capabilities: HashSet::from([Capability::ReadNotes]),
            host: None,
            host_request_active: Arc::new(AtomicBool::new(false)),
            deadline: Instant::now(),
            host_timed_out: false,
            diagnostics: Vec::new(),
        };
        let response = wait_for_host_response(
            &mut data,
            context.clone(),
            response_rx,
            worker,
            Instant::now(),
        );
        assert!(
            finished_rx.try_recv().is_err(),
            "the timed-out host request waited for its worker"
        );
        release_tx.send(()).expect("release blocked host work");
        finished_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("detached host worker completed");

        let response: Value = serde_json::from_slice(&response).expect("valid timeout response");
        assert_eq!(response["error"]["code"], "extension.timeout");
        assert_eq!(data.diagnostics[0].code, "extension.timeout");
        assert!(data.host_timed_out);
        assert!(context.is_cancelled());
    }

    #[test]
    fn expired_host_request_deadline_after_spawn_cancels_the_request() {
        let deadline = Instant::now();
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let (finished_tx, finished_rx) = mpsc::channel();
        let context = HostRequestContext::new();
        let worker_context = context.clone();
        let (response_tx, response_rx) = mpsc::sync_channel(1);
        let worker = thread::spawn(move || {
            started_tx.send(()).expect("report host worker startup");
            let _ = release_rx.recv_timeout(Duration::from_secs(1));
            finished_tx.send(()).expect("report finished host work");
        });
        started_rx
            .recv_timeout(Duration::from_secs(1))
            .expect("host worker started");
        response_tx
            .send(Ok(Vec::new()))
            .expect("queue a completed host response");
        let mut data = StoreData {
            limits: StoreLimitsBuilder::new().build(),
            memory_bytes: 0,
            memory_limit_exceeded: false,
            capabilities: HashSet::from([Capability::ReadNotes]),
            host: None,
            host_request_active: Arc::new(AtomicBool::new(false)),
            deadline,
            host_timed_out: false,
            diagnostics: Vec::new(),
        };

        let response =
            wait_for_host_response(&mut data, context.clone(), response_rx, worker, deadline);
        assert!(
            finished_rx.try_recv().is_err(),
            "the expired request must detach its worker"
        );
        release_tx.send(()).expect("release detached host work");
        finished_rx.recv().expect("host worker completed");

        let response: Value = serde_json::from_slice(&response).expect("valid timeout response");
        assert_eq!(response["error"]["code"], "extension.timeout");
        assert_eq!(data.diagnostics[0].code, "extension.timeout");
        assert!(data.host_timed_out);
        assert!(worker_context.is_cancelled());
    }
}
