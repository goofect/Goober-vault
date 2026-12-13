use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use wasmtime::{
    Caller, Config, Engine, Extern, ExternType, FuncType, Linker, Module, ResourceLimiter, Store,
    StoreLimits, StoreLimitsBuilder, Trap, ValType,
};

use crate::{ExtensionDiagnostic, ExtensionManifest};

const MAX_ABI_BYTES: usize = 1_048_576;
const DEFAULT_MEMORY_MIB: u32 = 32;
const DEFAULT_FUEL: u32 = 5_000_000;
const DEFAULT_TIMEOUT_MS: u32 = 250;
const HOST_REQUEST_ERROR: &[u8] =
    br#"{"error":{"code":"extension.bad_request","message":"Host requests are unavailable."}}"#;
const BAD_REQUEST_ERROR: &[u8] =
    br#"{"error":{"code":"extension.bad_request","message":"Host request is invalid or exceeds its size limit."}}"#;

struct StoreData {
    limits: StoreLimits,
    memory_bytes: usize,
    memory_limit_exceeded: bool,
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
    memory_bytes: usize,
    fuel: u64,
    timeout: Duration,
    invocation: Mutex<()>,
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

        Ok(Self {
            engine,
            module,
            entrypoints,
            memory_bytes,
            fuel,
            timeout: Duration::from_millis(u64::from(timeout_ms)),
            invocation: Mutex::new(()),
        })
    }

    /// Calls a manifest entrypoint with a UTF-8 JSON payload and returns its JSON result bytes.
    pub fn invoke(&self, entrypoint: &str, payload: &[u8]) -> Result<Vec<u8>, ExtensionDiagnostic> {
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
        self.invoke_in_fresh_store(export, payload)
    }

    fn invoke_in_fresh_store(
        &self,
        export: &str,
        payload: &[u8],
    ) -> Result<Vec<u8>, ExtensionDiagnostic> {
        let limits = StoreLimitsBuilder::new()
            .memory_size(self.memory_bytes)
            .table_elements(self.memory_bytes / std::mem::size_of::<usize>())
            .tables(1)
            .memories(1)
            .build();
        let mut store = Store::new(
            &self.engine,
            StoreData {
                limits,
                memory_bytes: self.memory_bytes,
                memory_limit_exceeded: false,
            },
        );
        store.limiter(|data| data);
        store
            .set_fuel(self.fuel)
            .map_err(|error| bad_module(format!("Could not configure the fuel limit: {error}")))?;
        store.set_epoch_deadline(1);

        let watchdog = EpochWatchdog::start(self.engine.clone(), self.timeout)?;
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
        let timed_out = watchdog.stop();
        finish_invocation(result, timed_out, store.data().memory_limit_exceeded)
    }
}

fn finish_invocation(
    result: Result<Vec<u8>, wasmtime::Error>,
    timed_out: bool,
    memory_limit_exceeded: bool,
) -> Result<Vec<u8>, ExtensionDiagnostic> {
    if timed_out && result.is_ok() {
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
        HOST_REQUEST_ERROR
    } else {
        BAD_REQUEST_ERROR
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
        memory.write(&mut caller, response_ptr, response)?;
    }
    Ok((((response_ptr as u64) << 32) | response.len() as u64) as i64)
}

struct EpochWatchdog {
    cancel: Sender<()>,
    worker: Option<JoinHandle<()>>,
    expired: Arc<AtomicBool>,
}

impl EpochWatchdog {
    fn start(engine: Engine, timeout: Duration) -> Result<Self, ExtensionDiagnostic> {
        let (cancel, wait) = mpsc::channel();
        let expired = Arc::new(AtomicBool::new(false));
        let thread_expired = Arc::clone(&expired);
        let worker = thread::Builder::new()
            .name("extension-watchdog".into())
            .spawn(move || {
                if wait.recv_timeout(timeout).is_err() {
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

    #[test]
    fn expired_watchdog_rejects_a_successful_wasm_result() {
        let diagnostic = finish_invocation(Ok(b"{}".to_vec()), true, false).unwrap_err();
        assert_eq!(diagnostic.code, "extension.timeout");
    }
}
