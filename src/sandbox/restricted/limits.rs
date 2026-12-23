//! Limits for admission, compilation and execution. Memory counters cover
//! guest storage. Host stacks, shared code, allocator overhead and virtual
//! address reservations are separate from these counters.

use crate::sandbox::{MAX_UNITS, MIN_HEAP};
use anyhow::{Result, ensure};
use std::fmt;
use std::time::{Duration, Instant};
use wasmtime::ResourceLimiter;

/// Limits for one compilation, including TypeScript checking when requested.
/// Each compilation has a fresh compiler store.
#[derive(Clone, Debug)]
pub struct CompileLimits {
    /// Compiler linear memory, including its initial pages. Defaults to 256 MiB.
    pub memory_bytes: usize,
    /// Wasmtime fuel for compiler Wasm. Defaults to 20 billion units.
    pub fuel: u64,
    /// Compiler execution deadline, checked at Wasm interruption points.
    /// Defaults to 10 seconds.
    pub timeout: Duration,
    /// Maximum emitted bytecode in bytes. Defaults to 4 MiB.
    pub bytecode_bytes: usize,
    /// Maximum diagnostic bytes copied from the compiler. Defaults to 16 KiB.
    pub diagnostic_bytes: usize,
    /// Maximum size of the UTF-8 source in bytes. Defaults to 256 KiB.
    pub source_bytes: usize,
    /// Cumulative work charged by compiler host calls. Defaults to 16 MiB.
    pub host_bytes: usize,
}

impl Default for CompileLimits {
    fn default() -> Self {
        Self {
            memory_bytes: 256 << 20,
            fuel: 20_000_000_000,
            timeout: Duration::from_secs(10),
            bytecode_bytes: 4 << 20,
            diagnostic_bytes: 16 << 10,
            source_bytes: 256 << 10,
            host_bytes: 16 << 20,
        }
    }
}

impl CompileLimits {
    /// Check the configuration. The compiler's initial memory and the input
    /// still have to fit within these limits at compile time.
    pub fn validate(&self) -> Result<()> {
        validate_execution(self.fuel, self.timeout)?;
        ensure!(self.memory_bytes > 0, "compiler memory must be positive");
        ensure!(self.source_bytes > 0, "source limit must be positive");
        ensure!(self.bytecode_bytes > 0, "bytecode limit must be positive");
        Ok(())
    }
}

/// Limits for one sandbox. Memory and table reservations last for the
/// store's lifetime. Initialization and each subsequent call get fresh
/// fuel, time, host work and console budgets.
///
/// Each store runs one runtime with at most eight memories and
/// eight tables. Guest storage limits exclude shared code, stacks, virtual
/// address space reservations, allocator overhead and host data structures.
#[derive(Clone, Debug)]
pub struct ExecutionLimits {
    /// Maximum GC heap capacity in bytes, including the nursery. The initial
    /// heap requires 2 MiB. Defaults to 4 MiB.
    pub gc_heap_bytes: usize,
    /// Maximum bytes in any one Wasm memory. The GC backing memory also
    /// obeys this limit. Defaults to 32 MiB.
    pub memory_bytes: usize,
    /// Total bytes reserved across all engine memories and the GC heap.
    /// Includes initial sizes and accepted growth, even if the OS later
    /// refuses an allocation. Defaults to 64 MiB.
    pub total_memory_bytes: usize,
    /// Total elements reserved across all runtime tables, including their
    /// initial sizes. Defaults to 100,000.
    pub table_elements: usize,
    /// Combined limit on WeakRef guards, weak-table publications and pending
    /// weak collection, finalizer and large-buffer notices. Wasmtime exposes
    /// no release hook for guards or publications, so they count for the
    /// store's lifetime. Notices free their slots when drained. Defaults to
    /// 16,384 records.
    pub weak_records: usize,
    /// Wasmtime fuel per turn. Defaults to 100 million units.
    pub fuel: u64,
    /// Wall-clock deadline per turn, checked at Wasm interruption points.
    /// Defaults to one second.
    pub timeout: Duration,
    /// Cumulative work charged by the host per turn, in bytes. Repeated
    /// operations count even when their buffers are reused. Defaults to 1 MiB.
    pub host_bytes: usize,
    /// Console bytes retained per turn. Writes past this limit still count
    /// toward host work. Zero discards all output. Defaults to 16 KiB.
    pub console_bytes: usize,
    /// Maximum UTF-16 code units per serialized JSON input or result.
    /// Defaults to the bridge maximum of 16,384.
    pub message_units: usize,
    /// Maximum nested JavaScript calls before a catchable RangeError.
    /// Defaults to 128. The Wasm stack may trap first for complex calls.
    pub call_depth: u32,
    /// Maximum jobs per microtask checkpoint. Defaults to 1,024.
    pub microtasks: u32,
}

impl Default for ExecutionLimits {
    fn default() -> Self {
        Self {
            gc_heap_bytes: 4 << 20,
            memory_bytes: 32 << 20,
            total_memory_bytes: 64 << 20,
            table_elements: 100_000,
            weak_records: 16_384,
            fuel: 100_000_000,
            timeout: Duration::from_secs(1),
            host_bytes: 1 << 20,
            console_bytes: 16 << 10,
            message_units: MAX_UNITS,
            call_depth: 128,
            microtasks: 1_024,
        }
    }
}

impl ExecutionLimits {
    /// Check the configuration. Small storage budgets can still prevent
    /// the runtime from starting. The tightest applicable limit wins.
    pub fn validate(&self) -> Result<()> {
        validate_execution(self.fuel, self.timeout)?;
        ensure!(
            self.gc_heap_bytes >= MIN_HEAP,
            "GC heap must be at least 2 MiB"
        );
        ensure!(self.memory_bytes > 0, "memory limit must be positive");
        ensure!(
            self.total_memory_bytes > 0,
            "total memory limit must be positive"
        );
        ensure!(self.table_elements > 0, "table limit must be positive");
        ensure!(
            (1..=MAX_UNITS).contains(&self.message_units),
            "message limit must be between 1 and {MAX_UNITS} UTF-16 code units"
        );
        let depth = super::WASM_STACK / crate::RECOMMENDED_STACK_PER_CALL;
        ensure!(
            (1..=depth).contains(&(self.call_depth as usize)),
            "call depth must be between 1 and {depth}"
        );
        ensure!(
            (1..=i32::MAX as u32).contains(&self.microtasks),
            "microtask limit must be between 1 and i32::MAX"
        );
        Ok(())
    }
}

fn validate_execution(fuel: u64, timeout: Duration) -> Result<()> {
    ensure!(fuel > 0, "fuel must be positive");
    ensure!(!timeout.is_zero(), "timeout must be positive");
    ensure!(
        Instant::now().checked_add(timeout).is_some(),
        "timeout is too large"
    );
    Ok(())
}

/// Admission ceilings shared by the handles to one restricted runtime.
/// A full slot pool rejects new work immediately.
#[derive(Clone, Debug)]
pub struct Capacity {
    /// Simultaneous compiler stores. Defaults to 2.
    pub compilers: usize,
    /// Live programs. Defaults to 256.
    pub programs: usize,
    /// Live sandbox stores. Defaults to 1,024.
    pub sandboxes: usize,
    /// Simultaneous turns, including initialization. Defaults to 16.
    pub turns: usize,
}

impl Default for Capacity {
    fn default() -> Self {
        Self {
            compilers: 2,
            programs: 256,
            sandboxes: 1_024,
            turns: 16,
        }
    }
}

impl Capacity {
    /// Require at least one slot in each pool.
    pub fn validate(&self) -> Result<()> {
        ensure!(self.compilers > 0, "compiler capacity must be positive");
        ensure!(self.programs > 0, "program capacity must be positive");
        ensure!(self.sandboxes > 0, "sandbox capacity must be positive");
        ensure!(self.turns > 0, "turn capacity must be positive");
        Ok(())
    }
}

/// Exhausted resource. Use `error.downcast_ref::<LimitError>()` to distinguish
/// these errors from guest exceptions and invalid configurations.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum LimitError {
    /// Input source size.
    Source,
    /// Dynamic compilation attempts per turn or per sandbox.
    EvalCompilations,
    /// Cumulative bytecode and source retained for dynamic evaluation.
    EvalBytes,
    /// Compiled bytecode size.
    Bytecode,
    /// Compiler diagnostic size.
    Diagnostics,
    /// Compiler linear memory.
    CompilerMemory,
    /// Wasm instruction budget.
    Fuel,
    /// Execution deadline.
    Timeout,
    /// Cumulative host work.
    HostWork,
    /// Sandbox memory, including its GC heap.
    Memory,
    /// Sandbox table elements.
    Table,
    /// Weak reference or finalizer records.
    WeakRecords,
    /// JSON input or result size.
    Message,
    /// Concurrent compilation slots.
    Compilers,
    /// Live program slots.
    Programs,
    /// Live sandbox slots.
    Sandboxes,
    /// Concurrent execution slots.
    Turns,
}

impl fmt::Display for LimitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let resource = match self {
            Self::Source => "source size",
            Self::EvalCompilations => "dynamic compilation count",
            Self::EvalBytes => "dynamic code storage",
            Self::Bytecode => "bytecode size",
            Self::Diagnostics => "compiler diagnostic size",
            Self::CompilerMemory => "compiler memory",
            Self::Fuel => "Wasm fuel",
            Self::Timeout => "execution time",
            Self::HostWork => "host work",
            Self::Memory => "sandbox memory",
            Self::Table => "table elements",
            Self::WeakRecords => "weak reference and finalizer records",
            Self::Message => "JSON message size",
            Self::Compilers => "concurrent compilation",
            Self::Programs => "live program count",
            Self::Sandboxes => "live sandbox count",
            Self::Turns => "concurrent turn count",
        };
        write!(f, "{resource} limit exceeded")
    }
}

impl std::error::Error for LimitError {}

struct Counter {
    limit: usize,
    used: usize,
}

impl Counter {
    fn new(limit: usize) -> Self {
        Self { limit, used: 0 }
    }

    fn charge(&mut self, amount: usize) -> bool {
        if amount > self.limit - self.used {
            return false;
        }
        self.used += amount;
        true
    }

    // Wasmtime reports initial allocation as growth from zero. Its failure
    // callbacks can also fire *without* a matching growth request (e.g. type
    // overflow). Never refund the last reservation on such a callback.
    fn grow(&mut self, current: usize, desired: usize, maximum: Option<usize>) -> bool {
        maximum.is_none_or(|max| desired <= max)
            && desired
                .checked_sub(current)
                .is_some_and(|delta| self.charge(delta))
    }
}

pub(in crate::sandbox) struct Budget {
    pub(in crate::sandbox) published: bool,
    per_memory: usize,
    memories: Counter,
    tables: Counter,
    host: Counter,
    denied: Option<LimitError>,
}

impl Budget {
    pub(super) fn new(limits: &ExecutionLimits) -> Self {
        Self {
            published: false,
            per_memory: limits.memory_bytes,
            memories: Counter::new(limits.total_memory_bytes),
            tables: Counter::new(limits.table_elements),
            host: Counter::new(limits.host_bytes),
            denied: None,
        }
    }

    pub(super) fn begin_turn(&mut self) {
        self.host.used = 0;
        self.denied = None;
    }

    pub(in crate::sandbox) fn charge(&mut self, bytes: usize) -> wasmtime::Result<()> {
        if !self.host.charge(bytes) {
            self.denied = Some(LimitError::HostWork);
            return Err(LimitError::HostWork.into());
        }
        Ok(())
    }

    pub(super) fn charged(&self) -> usize {
        self.host.used
    }

    pub(super) fn deny_weak_records(&mut self) -> wasmtime::Error {
        self.denied = Some(LimitError::WeakRecords);
        LimitError::WeakRecords.into()
    }

    pub(super) fn memory_bytes(&self) -> usize {
        self.memories.used
    }

    // A failed growth can be recovered by the guest, e.g. by putting an
    // ArrayBuffer in GC storage. A denial alone does not invalidate a turn.
    pub(super) fn denied(&self) -> Option<LimitError> {
        self.denied
    }
}

impl ResourceLimiter for Budget {
    fn memory_growing(
        &mut self,
        current: usize,
        desired: usize,
        maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        if desired > self.per_memory || !self.memories.grow(current, desired, maximum) {
            self.denied = Some(LimitError::Memory);
            return Ok(false);
        }
        Ok(true)
    }

    fn table_growing(
        &mut self,
        current: usize,
        desired: usize,
        maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        if !self.tables.grow(current, desired, maximum) {
            self.denied = Some(LimitError::Table);
            return Ok(false);
        }
        Ok(true)
    }

    // A published script adds one instance importing the fixed runtime.
    fn instances(&self) -> usize {
        1 + usize::from(self.published)
    }
    fn memories(&self) -> usize {
        8
    }
    fn tables(&self) -> usize {
        8
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn configuration_guards_the_runtime_abi() {
        let mut compiler = CompileLimits::default();
        compiler.validate().unwrap();
        compiler.timeout = Duration::ZERO;
        assert!(compiler.validate().is_err());
        let mut capacity = Capacity::default();
        capacity.validate().unwrap();
        capacity.turns = 0;
        assert!(capacity.validate().is_err());

        let mut execution = ExecutionLimits::default();
        execution.validate().unwrap();
        execution.message_units = MAX_UNITS + 1;
        assert!(execution.validate().is_err());
        execution.message_units = 1;
        execution.call_depth = 0;
        assert!(execution.validate().is_err());
        execution.call_depth = 1;
        execution.microtasks = 0;
        assert!(execution.validate().is_err());
        execution.microtasks = u32::MAX;
        assert!(execution.validate().is_err());
        execution.microtasks = 1;
        execution.console_bytes = 0;
        execution.validate().unwrap();
    }

    #[test]
    fn heap_and_linear_memory_share_a_store_budget() -> wasmtime::Result<()> {
        use wasmtime::{Collector, Config, Engine, Memory, MemoryType, Store};

        const PAGE: usize = 65536;
        let limits = ExecutionLimits {
            total_memory_bytes: 2 * MIN_HEAP + 2 * PAGE,
            ..Default::default()
        };
        let mut config = Config::new();
        config
            .collector(Collector::Generational)
            .wasm_gc(true)
            .gc_heap_initial_size(MIN_HEAP as u64);
        let engine = Engine::new(&config)?;
        let mut store = Store::new(&engine, Budget::new(&limits));
        store.limiter(|budget| budget);
        store.gc_heap_grow(1)?;
        let heap = store.gc_heap_capacity();
        assert!(heap > MIN_HEAP);
        assert_eq!(store.data().memory_bytes(), heap);
        let memory = Memory::new(&mut store, MemoryType::new(1, None))?;
        assert_eq!(store.data().memory_bytes(), heap + PAGE);
        let available = (limits.total_memory_bytes - heap - PAGE) / PAGE;
        assert!(memory.grow(&mut store, available as u64 + 1).is_err());
        assert_eq!(store.data().denied(), Some(LimitError::Memory));
        memory.grow(&mut store, available as u64)?;
        assert_eq!(store.data().memory_bytes(), limits.total_memory_bytes);
        store.data_mut().begin_turn();
        assert!(store.data().denied().is_none());
        assert!(store.gc_heap_grow(1).is_err());
        assert_eq!(store.data().memory_bytes(), limits.total_memory_bytes);
        Ok(())
    }

    #[test]
    fn growth_denials_charge_nothing_and_cannot_refund_old_storage() -> wasmtime::Result<()> {
        let mut budget = Budget::new(&ExecutionLimits {
            memory_bytes: 10,
            total_memory_bytes: 12,
            table_elements: 8,
            ..Default::default()
        });
        assert!(budget.memory_growing(0, 6, None)?);
        assert!(!budget.memory_growing(6, 11, None)?);
        assert!(!budget.memory_growing(6, 8, Some(7))?);
        assert!(budget.memory_growing(6, 9, None)?);
        budget.memory_grow_failed(wasmtime::format_err!("type overflow"))?;
        assert_eq!(budget.memory_bytes(), 9);
        assert!(!budget.memory_growing(0, 4, None)?);
        assert!(budget.memory_growing(0, 3, None)?);
        assert_eq!(budget.memory_bytes(), 12);

        assert!(budget.table_growing(0, 4, Some(5))?);
        assert!(!budget.table_growing(4, 6, Some(5))?);
        assert!(budget.table_growing(4, 5, Some(5))?);
        budget.table_grow_failed(wasmtime::format_err!("size overflow"))?;
        budget.begin_turn();
        assert!(!budget.table_growing(0, 4, None)?);
        assert_eq!(budget.denied(), Some(LimitError::Table));
        assert!(budget.table_growing(0, 3, None)?);
        assert!(!budget.table_growing(3, 2, None)?);
        assert!(!budget.table_growing(3, 4, None)?);
        Ok(())
    }

    #[test]
    fn host_work_is_checked_without_overflow_and_renews_each_turn() {
        let mut budget = Budget::new(&ExecutionLimits {
            host_bytes: 10,
            ..Default::default()
        });
        budget.charge(3).unwrap();
        budget.charge(7).unwrap();
        let error = budget.charge(usize::MAX).unwrap_err();
        assert_eq!(
            error.downcast_ref::<LimitError>(),
            Some(&LimitError::HostWork)
        );
        assert_eq!(budget.charged(), 10);
        budget.begin_turn();
        assert_eq!(budget.charged(), 0);
        assert_eq!(budget.denied(), None);
        budget.charge(10).unwrap();
    }
}
