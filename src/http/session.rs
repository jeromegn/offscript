use super::{
    protocol::{self, BULK_THRESHOLD, Packet, RequestHead},
    trim,
};
use bytes::Bytes;
use anyhow::{Context, Result, ensure};
use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Instant,
};
use wasmtime::{
    ArrayRef, ArrayRefPre, AsContextMut, Global, Memory, Module, RootScope, Rooted,
    Store, TypedFunc, Val,
};

#[derive(Default, Debug, Clone, serde::Serialize)]
pub struct SessionMetrics {
    pub dispatches: u64,
    pub guest_nanoseconds: u64,
    pub host_calls: u64,
    pub application_host_calls: u64,
    pub boundary_bytes: u64,
    pub guest_copy_bytes: u64,
    pub gc_allocations: u64,
    pub number_allocations: u64,
    pub bulk_input_packets: u64,
    pub bulk_output_bodies: u64,
    pub bulk_copy_bytes: u64,
}
struct BulkTransfer {
    version: i32,
    dispatch: TypedFunc<Rooted<ArrayRef>, i32>,
    allocator: ArrayRefPre,
    head: Global,
    count: Global,
}
#[cfg(not(offscript_compact))]
#[derive(Clone, Copy, PartialEq)]
enum Tiering {
    Whole,
    WaitingForRequest,
    Running,
    Damaged,
}

pub struct Session {
    #[cfg(not(offscript_compact))]
    tiering: Tiering,
    instance: wasmtime::Instance,
    store: Store<crate::host::Host>,
    memory: Memory,
    dispatch: TypedFunc<i32, i32>,
    input: usize,
    output: usize,
    epoch_ticks: u64,
    calls: Arc<AtomicU64>,
    compact_packets: bool,
    copy_counter: Global,
    allocation_counter: Option<Global>,
    number_counter: Option<Global>,
    allocation_sites: Vec<(String, Global)>,
    allocation_factory_calls: Vec<(String, Global)>,
    allocation_type_names: std::collections::BTreeMap<u32, Vec<String>>,
    host_input_allocation_bytes: u64,
    input_packet: Vec<u8>,
    output_packet: Vec<u8>,
    bulk: Option<BulkTransfer>,
    // The last dispatch left no guest bulk output roots to release.
    bulk_clear: bool,
    pub metrics: SessionMetrics,
    pub(crate) idle_reclaims: u64,
    pub(crate) idle_discard_bytes: u64,
    pub(crate) idle_gc_ns: u64,
}
impl Session {
    pub(crate) fn enable_memory_details(&mut self) {
        self.store.enable_gc_diagnostics();
    }

    /// Read between dispatches. No guest execution, collection or heap walk.
    pub(crate) fn memory_details(&self) -> serde_json::Value {
        serde_json::json!({
            "engine": "wasm",
            "collector": match self.store.engine().get_collector() {
                Some(wasmtime::Collector::Copying) => "copying",
                Some(wasmtime::Collector::MarkCompact) => "mark-compact",
                Some(wasmtime::Collector::Generational) => "generational",
                _ => "other",
            },
            "gc_heap_base": self.store.gc_heap_base_address(),
            "gc_heap_capacity_bytes": self.store.gc_heap_capacity(),
            "gc_occupied_bytes": self.store.gc_heap_allocated_bytes(),
            "gc_space_ranges": self.store.gc_heap_space_ranges(),
            "gc_events": self.store.gc_heap_diagnostics().into_iter().collect::<std::collections::BTreeMap<_, _>>(),
            "linear_memory_base": self.memory.data_ptr(&self.store) as usize,
            "linear_memory_bytes": self.memory.data_size(&self.store),
            "input_packet_length_bytes": self.input_packet.len(),
            "input_packet_capacity_bytes": self.input_packet.capacity(),
            "output_packet_length_bytes": self.output_packet.len(),
            "output_packet_capacity_bytes": self.output_packet.capacity(),
            "host_input_allocation_bytes": self.host_input_allocation_bytes,
            "host_input_allocations": self.metrics.bulk_input_packets,
        })
    }

    pub(crate) fn enable_latency_gc(&mut self) {
        enable_latency_gc(&mut self.store);
    }

    pub(crate) fn set_gc_target_percent(&mut self, percent: Option<u8>) -> Result<()> {
        match percent {
            Some(percent) => self.store.set_gc_heap_target_utilization(percent),
            None => self
                .store
                .set_gc_heap_target_utilization_above(65, 8 * 1024 * 1024),
        }
        .map_err(|e| anyhow::anyhow!("{e:#}"))
    }

    pub(crate) fn reclaim_idle_memory(&mut self) -> Result<()> {
        #[cfg(all(target_os = "linux", not(offscript_compact)))]
        crate::runtime_cache::watch::release();
        let start = Instant::now();
        let discarded = trim::reclaim_gc_memory(&mut self.store,
            trim::TrimLevel::Full, 64 * 1024)?;
        self.idle_reclaims += 1;
        self.idle_discard_bytes += discarded as u64;
        self.idle_gc_ns += start.elapsed().as_nanos() as u64;
        Ok(())
    }
    pub fn trim_memory(&mut self, level: trim::TrimLevel) -> Result<trim::TrimReport> {
        let start = Instant::now();
        let mut report = trim::trim_memory(&mut self.store, self.instance, level)?;
        report.cache_bytes += self.input_packet.capacity() + self.output_packet.capacity();
        self.input_packet = Vec::new();
        self.output_packet = Vec::new();
        report.duration_micros = start.elapsed().as_micros().min(u64::MAX as u128) as u64;
        Ok(report)
    }

    pub(crate) fn trace_gc_context(&mut self, requests: usize, fetches: usize) {
        self.store.set_gc_trace_context(Some((requests, fetches)));
    }
    pub(crate) fn collect_memory(&mut self) -> Result<serde_json::Value> {
        let before = self.store.gc_heap_allocated_bytes();
        let start = Instant::now();
        self.store
            .gc(None)
            .map_err(|e| anyhow::anyhow!("diagnostic GC: {e:#}"))?;
        let live = self.store.gc_heap_allocated_bytes();
        Ok(serde_json::json!({
            "allocated_before_gc_bytes": before,
            "live_after_gc_bytes": live,
            "gc_heap_capacity_bytes": self.store.gc_heap_capacity(),
            "linear_memory_bytes": self.memory.data_size(&self.store),
            "input_packet_capacity_bytes": self.input_packet.capacity(),
            "output_packet_capacity_bytes": self.output_packet.capacity(),
            "gc_microseconds": start.elapsed().as_micros() as u64,
            "gc_heap_base": self.store.gc_heap_base_address(),
            "linear_memory_base": self.memory.data_ptr(&self.store) as usize,
            "gc_type_names": self.allocation_type_names,
            "live_objects_by_type": self.store.gc_heap_object_statistics().map_err(|e| anyhow::anyhow!("{e:#}"))?,
            "host_input_allocation_bytes": self.host_input_allocation_bytes,
            "host_input_allocations": self.metrics.bulk_input_packets,
            "allocation_sites": self.allocation_sites.iter().map(|(name, global)|
                (name.clone(), global.get(&mut self.store).i64().unwrap() as u64)
            ).collect::<std::collections::BTreeMap<_, _>>(),
            "allocation_factory_calls": self.allocation_factory_calls.iter().map(|(name, global)|
                (name.clone(), global.get(&mut self.store).i64().unwrap() as u64)
            ).collect::<std::collections::BTreeMap<_, _>>(),
        }))
    }

    /// Allocated capacities, not live object bytes or resident OS pages.
    pub fn memory_capacities(&self) -> (u64, u64) {
        (
            self.store.gc_heap_capacity() as u64,
            self.memory.data_size(&self.store) as u64,
        )
    }

    pub fn new(module: &Module) -> Result<Self> {
        Self::with_timeout(module, std::time::Duration::from_secs(30))
    }
    pub(crate) fn with_timeout(module: &Module, timeout: std::time::Duration) -> Result<Self> {
        Self::with_options(module, timeout, true, true)
    }
    /// `count_host_calls` installs Wasmtime's call hook, which runs on every
    /// guest entry, exit and host call; only the metrics report its count.
    pub(crate) fn with_options(
        module: &Module,
        timeout: std::time::Duration,
        bulk_enabled: bool,
        count_host_calls: bool,
    ) -> Result<Self> {
        Self::with_application(module, None, timeout, bulk_enabled, count_host_calls)
    }

    pub(crate) fn with_application(
        module: &Module,
        application: Option<&super::TieredApplication>,
        timeout: std::time::Duration,
        bulk_enabled: bool,
        count_host_calls: bool,
    ) -> Result<Self> {
        let epoch_ticks = (timeout.as_millis() / 10).max(1) as u64;
        let (mut store, instance) = match application {
            #[cfg(not(offscript_compact))]
            Some(app) => crate::host::initialize_tiered_http(app, epoch_ticks),
            #[cfg(offscript_compact)]
            Some(never) => match *never {},
            None => crate::host::initialize_with_deadline(module.engine(), module, false, epoch_ticks),
        }.map_err(|e| anyhow::anyhow!("{e:#}"))?;
        flush_logs(&mut store);
        let ready = instance
            .get_typed_func::<(), i32>(&mut store, "offscript.http.ready")
            .map_err(|e| anyhow::anyhow!("{e:#}"))?
            .call(&mut store, ())
            .map_err(|e| anyhow::anyhow!("HTTP startup: {e:#}"))?;
        ensure!(
            ready == 1,
            "serve() must register a handler before startup completes"
        );
        store.data_mut().import_calls = 0;
        let memory = instance
            .get_memory(&mut store, "memory")
            .context("HTTP guest memory")?;
        let input = memory.data_size(&store);
        let output = input + protocol::FRAME_CAPACITY;
        memory
            .grow(&mut store, (2 * protocol::FRAME_CAPACITY / 65536) as u64)
            .map_err(|e| anyhow::anyhow!("{e:#}"))?;
        for (name, value) in [("fs_http_in", input), ("fs_http_out", output)] {
            instance
                .get_global(&mut store, name)
                .context("HTTP global")?
                .set(&mut store, Val::I32(i32::try_from(value)?))
                .map_err(|e| anyhow::anyhow!("{e:#}"))?;
        }
        let dispatch = instance
            .get_typed_func(&mut store, "offscript.http.dispatch")
            .map_err(|e| anyhow::anyhow!("{e:#}"))?;
        let calls = Arc::new(AtomicU64::new(0));
        let compact_packets = instance
            .get_global(&mut store, "offscript.http.packet_version")
            .is_some_and(|g| g.get(&mut store).i32() == Some(2));
        let bulk_version = instance
            .get_global(&mut store, "fs_http_bulk_version")
            .and_then(|g| g.get(&mut store).i32());
        let bulk = if bulk_enabled && compact_packets && matches!(bulk_version, Some(1 | 2)) {
            let func = instance
                .get_func(&mut store, "offscript.http.dispatch_ref")
                .context("bulk HTTP dispatch")?;
            let ty = func
                .ty(&store)
                .params()
                .next()
                .context("bulk HTTP input type")?;
            let ty = ty
                .as_ref()
                .and_then(|r| r.heap_type().as_concrete_array())
                .context("bulk HTTP input must be a concrete GC array")?
                .clone();
            let transfer = BulkTransfer {
                version: bulk_version.unwrap(),
                dispatch: func.typed(&store).map_err(|e| anyhow::anyhow!("{e:#}"))?,
                allocator: ArrayRefPre::new(&mut store, ty),
                head: instance
                    .get_global(&mut store, "fs_http_bulk_head")
                    .context("bulk HTTP output roots")?,
                count: instance
                    .get_global(&mut store, "fs_http_bulk_count")
                    .context("bulk HTTP output count")?,
            };
            instance
                .get_global(&mut store, "fs_http_bulk_enabled")
                .context("bulk HTTP negotiation")?
                .set(&mut store, Val::I32(1))
                .map_err(|e| anyhow::anyhow!("{e:#}"))?;
            Some(transfer)
        } else {
            None
        };
        let copy_counter = instance
            .get_global(&mut store, "fs_http_guest_copies")
            .context("HTTP copy counter")?;
        let allocation_counter = instance.get_global(&mut store, "offscript.allocations");
        let number_counter = instance.get_global(&mut store, "offscript.number_allocations");
        let mut allocation_sites = Vec::new();
        let mut allocation_factory_calls = Vec::new();
        let mut allocation_type_names = std::collections::BTreeMap::<u32, Vec<String>>::new();
        // Only whole modules support allocation instrumentation. Do not
        // enumerate the thousands of linked runtime exports on each worker.
        if application.is_none() {
            for export in module.exports() {
                let name = export.name();
                if name.starts_with("offscript.allocsite|") {
                    allocation_sites.push((name.to_owned(), instance.get_global(&mut store, name).unwrap()));
                } else if name.starts_with("offscript.factorycall|") {
                    allocation_factory_calls.push((name.to_owned(), instance.get_global(&mut store, name).unwrap()));
                } else if let Some(label) = name.strip_prefix("offscript.alloctype|") {
                    let ty = instance.get_global(&mut store, name).unwrap().ty(&store);
                    let id = store.gc_heap_type_id(ty.content().as_ref().unwrap().heap_type()).unwrap();
                    allocation_type_names.entry(id).or_default().push(label.into());
                }
            }
        }
        if std::env::var_os("OFFSCRIPT_HTTP_GC_CENSUS").is_some() {
            eprintln!(
                "OFFSCRIPT_GC_TYPE_NAMES {}",
                serde_json::to_string(&allocation_type_names)?
            );
        }
        if count_host_calls {
            let hook_calls = calls.clone();
            store.call_hook(move |_, event| {
                if matches!(event, wasmtime::CallHook::CallingHost) {
                    hook_calls.fetch_add(1, Ordering::Relaxed);
                }
                Ok(())
            });
        }
        Ok(Self {
            #[cfg(not(offscript_compact))]
            tiering: if application.is_some() { Tiering::WaitingForRequest } else { Tiering::Whole },
            instance,
            store,
            memory,
            dispatch,
            input,
            output,
            epoch_ticks,
            calls,
            compact_packets,
            copy_counter,
            allocation_counter,
            number_counter,
            allocation_sites,
            allocation_factory_calls,
            allocation_type_names,
            host_input_allocation_bytes: 0,
            input_packet: Vec::new(),
            output_packet: Vec::new(),
            bulk,
            bulk_clear: false,
            metrics: SessionMetrics::default(),
            idle_reclaims: 0,
            idle_discard_bytes: 0,
            idle_gc_ns: 0,
        })
    }
    pub fn dispatch(&mut self, packet: &Packet) -> Result<Vec<Packet>> {
        let separate_body = if self.bulk.is_some() {
            packet.encode_compact_header_into(&mut self.input_packet)?;
            if self.input_packet.len() + packet.body.len() >= BULK_THRESHOLD {
                true
            } else {
                self.input_packet.extend_from_slice(&packet.body);
                false
            }
        } else if self.compact_packets {
            packet.encode_compact_into(&mut self.input_packet)?;
            false
        } else {
            self.input_packet = packet.encode()?;
            false
        };
        let result = self
            .dispatch_encoded(if separate_body { &packet.body } else { &[] }, None)
            .map(|output| match output {
                Dispatched::Commands(packets) => packets,
                Dispatched::Complete(_) => unreachable!("no fast response requested"),
            });
        self.finish(result, packet.kind == 1)
    }
    /// Dispatch an incoming request framed straight from the transport's
    /// head. With `fast`, a lone complete response is decoded directly into
    /// transport headers instead of command packets.
    pub(crate) fn dispatch_request(
        &mut self,
        id: u32,
        head: &RequestHead,
        body: &Bytes,
        complete: bool,
        fast: bool,
    ) -> Result<Dispatched> {
        if !self.compact_packets {
            let packets = self.dispatch(&head.packet(id, complete, body.clone()))?;
            return Ok(Dispatched::Commands(packets));
        }
        head.encode_compact_header_into(&mut self.input_packet, id, complete, body.len())?;
        let separate_body =
            self.bulk.is_some() && self.input_packet.len() + body.len() >= BULK_THRESHOLD;
        if !separate_body {
            self.input_packet.extend_from_slice(body);
        }
        let result =
            self.dispatch_encoded(if separate_body { body } else { &[] }, fast.then_some(id));
        self.finish(result, true)
    }
    fn finish<T>(&mut self, result: Result<T>, request: bool) -> Result<T> {
        // Both guest and temporary host roots must end at this boundary, even
        // after a trap or malformed output. Keeping them in Store's default
        // root scope would retain every request's buffers indefinitely. The
        // guest sets both globals only when it emits a bulk body.
        if let Some(bulk) = &self.bulk
            && !(result.is_ok() && self.bulk_clear)
        {
            bulk.head
                .set(&mut self.store, Val::AnyRef(None))
                .map_err(|e| anyhow::anyhow!("{e:#}"))?;
            bulk.count
                .set(&mut self.store, Val::I32(0))
                .map_err(|e| anyhow::anyhow!("{e:#}"))?;
        }
        self.bulk_clear = false;
        flush_logs(&mut self.store);
        self.metrics.application_host_calls = self.store.data().import_calls;
        self.metrics.host_calls = self.calls.load(Ordering::Relaxed);
        self.metrics.guest_copy_bytes =
            self.copy_counter.get(&mut self.store).i64().unwrap() as u64;
        if let Some(counter) = self.allocation_counter {
            // Host-created input arrays replace the Wasm allocation and must
            // remain visible in instrumented totals.
            self.metrics.gc_allocations = counter.get(&mut self.store).i64().unwrap() as u64
                + self.metrics.bulk_input_packets;
        }
        if let Some(counter) = self.number_counter {
            self.metrics.number_allocations = counter.get(&mut self.store).i64().unwrap() as u64;
        }
        #[cfg(offscript_compact)]
        let _ = request;
        #[cfg(not(offscript_compact))]
        if self.tiering != Tiering::Whole {
            if let Err(error) = crate::placed_data::intact(&mut self.store, self.memory) {
                // A truncated mapped script cannot be retried on this worker.
                // Reject the cancellation packet and future dispatches too.
                self.tiering = Tiering::Damaged;
                return Err(error);
            }
            // An install may also have trapped mid-turn at a dynamic
            // compilation callback. Ordinary request traps remain recoverable.
            if result.is_err() && crate::dynamic::http_install_failed(&self.store) {
                self.tiering = Tiering::Damaged;
                return result;
            }
            // Startup sends a synthetic timer packet. Let the first real
            // request run before we queue optimization. Between turns the
            // guest stack and packet roots are clear, even for a pending
            // async response. Only future calls use newly installed code.
            if result.is_ok() && (request || self.tiering == Tiering::Running) {
                self.tiering = Tiering::Running;
                if let Err(error) = crate::dynamic::promote_http_program(&mut self.store) {
                    self.tiering = Tiering::Damaged;
                    return Err(error);
                }
            }
        }
        result
    }
    fn dispatch_encoded(&mut self, body: &[u8], fast: Option<u32>) -> Result<Dispatched> {
        #[cfg(not(offscript_compact))]
        ensure!(self.tiering != Tiering::Damaged, "HTTP worker cannot resume after a failed link or damaged script");
        let bytes = &self.input_packet;
        let input_length = bytes.len() + body.len();
        let mut scope = RootScope::new(&mut self.store);
        let input = if let Some(bulk) = self
            .bulk
            .as_ref()
            .filter(|_| input_length >= BULK_THRESHOLD)
        {
            let array = ArrayRef::new_from_i8_slices(&mut scope, &bulk.allocator, &[bytes, body])
                .map_err(|e| anyhow::anyhow!("bulk HTTP input: {e:#}"))?;
            self.metrics.bulk_input_packets += 1;
            self.host_input_allocation_bytes += (input_length as u64 + 20 + 15) & !15;
            self.metrics.bulk_copy_bytes += input_length as u64;
            Some(array)
        } else {
            self.memory.write(&mut scope, self.input, bytes)?;
            None
        };
        scope.as_context_mut().set_epoch_deadline(self.epoch_ticks);
        let start = Instant::now();
        let result = match input {
            Some(input) => self.bulk.as_ref().unwrap().dispatch.call(&mut scope, input),
            None => self.dispatch.call(&mut scope, bytes.len() as i32),
        };
        self.metrics.guest_nanoseconds += start.elapsed().as_nanos() as u64;
        self.metrics.dispatches += 1;
        // Keep the typed trap for the worker's diagnostic. Guest logs are
        // flushed separately, including on failure, and never enter a reply.
        let size = usize::try_from(result.map_err(anyhow::Error::msg).context("HTTP guest")?)?;
        ensure!(size <= protocol::FRAME_CAPACITY, "HTTP output size");
        let count = if let Some(bulk) = &self.bulk {
            usize::try_from(
                bulk.count
                    .get(&mut scope)
                    .i32()
                    .context("bulk HTTP count type")?,
            )?
        } else {
            0
        };
        ensure!(count <= 1024, "HTTP command count limit");
        self.bulk_clear = count == 0;
        let mut copied = 0usize;
        if let Some(id) = fast
            && count <= 1
            && let Some(head) = protocol::complete_response(
                &self.memory.data(&scope)[self.output..self.output + size],
                id,
                count == 1,
            )
        {
            let body = match head.body {
                protocol::ResponseBody::Inline(at, length) => Some(Bytes::copy_from_slice(
                    &self.memory.data(&scope)[self.output + at..self.output + at + length],
                )),
                protocol::ResponseBody::Bulk(length) => {
                    let bodies = Self::bulk_bodies(self.bulk.as_ref().unwrap(), &mut scope, 1)?;
                    let (array, range) = &bodies[0];
                    if (range.end - range.start) as usize == length {
                        let body = array
                            .to_i8_vec_range(&mut scope, range.clone())
                            .map_err(|e| anyhow::anyhow!("bulk HTTP output: {e:#}"))?;
                        copied = length;
                        self.metrics.bulk_output_bodies += 1;
                        self.metrics.bulk_copy_bytes += length as u64;
                        Some(Bytes::from(body))
                    } else {
                        None
                    }
                }
            };
            if let Some(body) = body {
                self.metrics.boundary_bytes += (input_length + size - count * 4 + copied) as u64;
                return Ok(Dispatched::Complete(CompleteResponse {
                    status: head.status,
                    headers: head.headers,
                    body,
                }));
            }
        }
        let packets = if count == 0 {
            Packet::decode_all(&self.memory.data(&scope)[self.output..self.output + size])?
        } else {
            // Only the small envelope needs staging: borrowing linear memory
            // and mutably accessing Store's GC APIs cannot overlap in Rust.
            self.output_packet.clear();
            self.output_packet
                .extend_from_slice(&self.memory.data(&scope)[self.output..self.output + size]);
            let bodies = Self::bulk_bodies(self.bulk.as_ref().unwrap(), &mut scope, count)?;
            let mut used = 0usize;
            let packets = Packet::decode_with_bulk(&self.output_packet, |slot, length| {
                ensure!(
                    slot as usize == used && used < bodies.len(),
                    "Invalid bulk HTTP body index"
                );
                let (array, range) = &bodies[used];
                ensure!(
                    (range.end - range.start) as usize == length,
                    "Bulk HTTP body length mismatch"
                );
                let body = array
                    .to_i8_vec_range(&mut scope, range.clone())
                    .map_err(|e| anyhow::anyhow!("bulk HTTP output: {e:#}"))?;
                used += 1;
                copied += length;
                Ok(body)
            })?;
            ensure!(used == count, "Unused bulk HTTP bodies");
            self.metrics.bulk_output_bodies += count as u64;
            self.metrics.bulk_copy_bytes += copied as u64;
            packets
        };
        self.metrics.boundary_bytes += (input_length + size - count * 4 + copied) as u64;
        Ok(Dispatched::Commands(packets))
    }
    /// The guest's bulk output bodies, in emission order.
    fn bulk_bodies(
        bulk: &BulkTransfer,
        mut scope: &mut RootScope<&mut Store<crate::host::Host>>,
        count: usize,
    ) -> Result<Vec<(Rooted<ArrayRef>, std::ops::Range<u32>)>> {
        let mut head = bulk
            .head
            .get(&mut scope)
            .anyref()
            .context("bulk HTTP root type")?
            .copied();
        let mut bodies = Vec::with_capacity(count);
        while let Some(root) = head {
            ensure!(bodies.len() < count, "Invalid bulk HTTP body list");
            let node = root
                .as_struct(&scope)
                .map_err(|e| anyhow::anyhow!("{e:#}"))?
                .context("bulk HTTP body node")?;
            let value = node
                .field(&mut scope, 0)
                .map_err(|e| anyhow::anyhow!("{e:#}"))?;
            let array = value
                .anyref()
                .flatten()
                .context("bulk HTTP body reference")?
                .as_array(&scope)
                .map_err(|e| anyhow::anyhow!("{e:#}"))?
                .context("bulk HTTP body array")?;
            let range = if bulk.version == 1 {
                0..array.len(&scope).map_err(|e| anyhow::anyhow!("{e:#}"))?
            } else {
                let offset = node
                    .field(&mut scope, 2)
                    .map_err(|e| anyhow::anyhow!("{e:#}"))?
                    .i32()
                    .context("bulk HTTP offset type")? as u32;
                let length = node
                    .field(&mut scope, 3)
                    .map_err(|e| anyhow::anyhow!("{e:#}"))?
                    .i32()
                    .context("bulk HTTP length type")? as u32;
                offset
                    ..offset
                        .checked_add(length)
                        .context("bulk HTTP range overflow")?
            };
            bodies.push((array, range));
            head = node
                .field(&mut scope, 1)
                .map_err(|e| anyhow::anyhow!("{e:#}"))?
                .anyref()
                .context("bulk HTTP next type")?
                .copied();
        }
        ensure!(bodies.len() == count, "Missing bulk HTTP bodies");
        bodies.reverse();
        Ok(bodies)
    }
}

pub(crate) struct CompleteResponse {
    pub status: u16,
    pub headers: hyper::HeaderMap,
    pub body: Bytes,
}
pub(crate) enum Dispatched {
    Complete(CompleteResponse),
    Commands(Vec<Packet>),
}

/// Shorter collection pauses for one server worker's Store
/// The CLI rejects this option in builds without the Wasmtime policy.
pub(super) fn enable_latency_gc<T>(store: &mut Store<T>) {
    #[cfg(offscript_latency_gc)]
    store.set_gc_latency_policy(true);
    #[cfg(not(offscript_latency_gc))]
    {
        let _ = store;
        unreachable!("latency GC was not built");
    }
}

fn flush_logs(store: &mut Store<crate::host::Host>) {
    if !store.data().stdout.is_empty() {
        eprint!("{}", String::from_utf8_lossy(&store.data().stdout));
        store.data_mut().stdout.clear();
    }
}

#[cfg(all(test, not(offscript_compact)))]
mod tests {
    use super::*;
    use serde_json::json;
    use std::time::Duration;

    fn packet(action: u32, body: Vec<u8>) -> Packet {
        Packet::new(1, action, 0, json!({}), body)
    }

    #[test]
    fn incoming_request_fields_survive_interleaved_compact_and_legacy_packets() {
        let module = super::super::prepared::compile_application(
            r#"
            var cancelled = '';
            serve(function (request) {
                if (request.url === 'http://test/hold') {
                    request.signal.onabort = function () { cancelled += 'x'; };
                    return new Promise(function () {});
                }
                if (request.url === 'http://test/check') {
                    // Response must see a replacement even after warm global reads.
                    var previous = Headers, calls = 0, reply;
                    globalThis.Headers = function (init) { calls++; return new previous(init); };
                    try { reply = new Response(cancelled + '|' + request.signal.aborted); }
                    finally { globalThis.Headers = previous; }
                    if (calls !== 1) throw new Error('stale Headers constructor');
                    return reply;
                }
                if (!(request instanceof Request) || request.bodyUsed || request.body.locked)
                    throw new Error('invalid request body');
                var headers = request.headers, signal = request.signal;
                return request.text().then(function (text) {
                    if (!request.bodyUsed || headers !== request.headers || signal !== request.signal || signal.aborted)
                        throw new Error('lost request state');
                    return new Response([request.method, request.url, headers.get('x-test'),
                                         text.length, text.charAt(0)].join('|'));
                });
            });
            "#,
            false,
        ).unwrap().module;
        for (compact, bulk) in [(false, false), (true, false), (true, true)] {
            let mut session =
                Session::with_options(&module, Duration::from_secs(30), bulk, false).unwrap();
            session.compact_packets = compact;
            let start = |id, complete, url, body: Vec<u8>| {
                Packet::new(
                    1,
                    id,
                    complete,
                    json!({"url": url, "method": "POST", "headers": [["X-Test", " one "], ["x-test", "two"]]}),
                    body,
                )
            };
            let check = |packets: Vec<Packet>, id, expected: &str| {
                assert_eq!(packets.len(), 1);
                let packet = &packets[0];
                assert_eq!((packet.kind, packet.id, packet.aux), (1, id, 200));
                assert_eq!(packet.body.as_ref(), expected.as_bytes());
            };
            // The first request is waiting while the second completes. Cover an
            // id outside the i31 range and both packet transport sizes.
            let waiting = (1 << 30) + 2;
            let pull = session
                .dispatch(&start(waiting, 0, "http://test/slow", vec![]))
                .unwrap();
            assert_eq!((pull[0].kind, pull[0].id), (3, waiting));
            // This request outlives the first request and a fast response.
            let hold = waiting + 1;
            assert!(session
                .dispatch(&start(hold, 1, "http://test/hold", vec![]))
                .unwrap()
                .is_empty());
            let ready = session
                .dispatch(&start(4, 1, "http://test/fast", vec![b'x'; 4096]))
                .unwrap();
            check(ready, 4, "POST|http://test/fast|one, two|4096|x");
            let next = session
                .dispatch(&Packet::new(3, waiting, 0, json!({}), vec![b'y'; 7]))
                .unwrap();
            assert_eq!((next[0].kind, next[0].id), (3, waiting));
            let done = session
                .dispatch(&Packet::new(4, waiting, 0, json!({}), vec![]))
                .unwrap();
            check(done, waiting, "POST|http://test/slow|one, two|7|y");
            let status = || start(4, 1, "http://test/check", vec![]);
            check(session.dispatch(&status()).unwrap(), 4, "|false");
            let cancel = Packet::new(7, hold, 0, json!({}), vec![]);
            assert!(session.dispatch(&cancel).unwrap().is_empty());
            assert!(session.dispatch(&cancel).unwrap().is_empty());
            check(session.dispatch(&status()).unwrap(), 4, "x|false");
            // Reuse the id after the overlap drains and exercise direct cancellation.
            assert!(session
                .dispatch(&start(hold, 1, "http://test/hold", vec![]))
                .unwrap()
                .is_empty());
            assert!(session.dispatch(&cancel).unwrap().is_empty());
            check(session.dispatch(&status()).unwrap(), 4, "xx|false");
        }
    }

    #[test]
    fn request_text_decodes_utf8_across_bulk_and_malformed_sequences() {
        let module = super::super::prepared::compile_application(
            r#"
            serve(function (request) {
                return request.text().then(function (text) {
                    return new Response(text);
                });
            });
            "#,
            false,
        )
        .unwrap()
        .module;

        let mut bodies = vec![
            vec![],
            b"\xef\xbb\xbf".to_vec(),
            b"\xef\xbb\xbf\xef\xbb\xbftext".to_vec(),
            b"a\xc0\x80\xc2x\xe0\x80\x80\xf4\x90\x80\x80".to_vec(),
            b"\xf0\x9f\x9a".to_vec(),
            "é".repeat(2048).into_bytes(),
            "Ā☀🚀".repeat(512).into_bytes(),
        ];
        for n in [15, 16, 17, 31, 32, 33, 511, 1022, 1023, 1024, 4093] {
            for middle in ["é".as_bytes(), "🚀".as_bytes(), b"\xed\xa0\x80", b"\xe0\xa0"] {
                let mut bytes = vec![b'x'; n];
                bytes.extend_from_slice(middle);
                bytes.extend(std::iter::repeat_n(b'y', n + 1));
                bodies.push(bytes);
            }
        }
        for n in [2, 4, 8, 12, 15] {
            for tail in ["é".as_bytes(), "☀".as_bytes(), "😀".as_bytes(), b"\xf5"] {
                let mut run = vec![b'x'; n];
                run.extend_from_slice(tail);
                bodies.push(run.repeat(32));
            }
        }
        for bulk in [false, true] {
            let mut session =
                Session::with_options(&module, Duration::from_secs(30), bulk, true).unwrap();
            for (i, input) in bodies.iter().enumerate() {
                let request = Packet::new(
                    1,
                    i as u32 + 1,
                    1,
                    json!({"url": "http://test/text", "method": "POST", "headers": []}),
                    input.clone(),
                );
                let copies = session.metrics.guest_copy_bytes;
                let replies = session.dispatch(&request).unwrap();
                assert_eq!(replies.len(), 1);
                assert_eq!(replies[0].aux, 200);
                if !bulk {
                    let minimum = session.input_packet.len() + replies[0].body.len();
                    assert!(session.metrics.guest_copy_bytes - copies >= minimum as u64);
                }
                let bytes = input.strip_prefix(b"\xef\xbb\xbf").unwrap_or(input);
                assert_eq!(
                    replies[0].body.as_ref(),
                    String::from_utf8_lossy(bytes).as_bytes(),
                    "case {i}, bulk={bulk}"
                );
            }
        }
    }

    #[test]
    fn mixed_width_response_ropes_preserve_surrogate_boundaries() {
        let module = super::super::prepared::compile_application(
            r#"
            var prefix = 'a'.repeat(2049), suffix = 'z'.repeat(2049);
            function halves(a, b) {
                var left = prefix + String.fromCharCode(a);
                var right = String.fromCharCode(b) + suffix;
                return left + right;
            }
            serve(function (request) {
                if (request.url === 'http://test/split')
                    return new Response(halves(0xd83d, 0xde80));
                if (request.url === 'http://test/lone')
                    return new Response(halves(0xdc00, 0xd800));
                if (request.url === 'http://test/slice') {
                    var wide = String.fromCharCode(1, 0x100, 0x7ff, 0x800, 0xd83d, 0xde80, 2);
                    return new Response(prefix + wide.slice(1, 6) + suffix);
                }
                return new Response(prefix + 'áθ☀🚀' + suffix);
            });
            "#,
            false,
        )
        .unwrap()
        .module;
        for bulk in [false, true] {
            let mut session =
                Session::with_options(&module, Duration::from_secs(30), bulk, false).unwrap();
            for (path, middle) in [
                ("literal", "áθ☀🚀"),
                ("split", "🚀"),
                ("lone", "\u{fffd}\u{fffd}"),
                ("slice", "Ā\u{07ff}\u{0800}🚀"),
                ("literal", "áθ☀🚀"),
            ] {
                let packet = Packet::new(
                    1,
                    2,
                    1,
                    json!({
                        "url": format!("http://test/{path}"), "method": "GET", "headers": []
                    }),
                    vec![],
                );
                let replies = session.dispatch(&packet).unwrap();
                assert_eq!(replies.len(), 1);
                assert_eq!(replies[0].aux, 200);
                let expected = format!("{}{middle}{}", "a".repeat(2049), "z".repeat(2049));
                assert_eq!(
                    replies[0].body.as_ref(),
                    expected.as_bytes(),
                    "{path}, bulk={bulk}"
                );
            }
        }
    }

    #[test]
    fn bulk_packets_preserve_snapshots_retention_limits_and_root_cleanup() {
        let module = super::super::prepared::compile_application_with_gc_heap(
            r#"
            serve(function () { return new Response('unused'); });
            var kept = null;
            function emitBytes(kind, bytes) {
                __fsEmit(kind, 7, 0, undefined, bytes);
            }
            __fsEvent = function (data) {
                var action = __native.u32(data, 4);
                if (action === 2) { emitBytes(102, kept); return; }
                if (action === 3) { kept = null; return; }
                var n = __native.bytes_length(data) - 24;
                var bytes = __fsView(data, 24, n);
                if (action === 5) {
                    for (var i=0; i<3; i++) emitBytes(105, bytes);
                    return;
                }
                var part = n > 8 ? bytes.slice(3, n - 5) : bytes;
                if (action === 6) {
                    var alias = part.slice(1, part.byteLength - 1);
                    emitBytes(106, part);
                    __native.bytes_copy(part._data, part._offset + 1, part._data, part._offset, part.byteLength - 1);
                    emitBytes(107, part);
                    alias.set(0, 99);
                    emitBytes(108, part);
                    kept = alias;
                    return;
                }
                kept = part;
                emitBytes(100, part);
                if (part.byteLength) part.set(0, part.get(0) ^ 255);
                emitBytes(101, part);
                if (action === 4) __native.bytes_get(data, 2147483647);
            };
        "#,
            false,
            Some(2 * 1024 * 1024),
        )
        .unwrap()
        .module;
        for bulk in [false, true] {
            let mut session =
                Session::with_options(&module, Duration::from_secs(30), bulk, true).unwrap();
            let initial = session.collect_memory().unwrap()["live_after_gc_bytes"]
                .as_u64()
                .unwrap();
            for size in [0, 1, 7, 8, 4095, 4096, 4104, 65537, 262145] {
                let data: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
                let mut expected = if size > 8 {
                    data[3..size - 5].to_vec()
                } else {
                    data.clone()
                };
                let replies = session.dispatch(&packet(1, data)).unwrap();
                assert_eq!(replies.len(), 2);
                assert_eq!(replies[0].kind, 100);
                assert_eq!(replies[0].body, expected, "bulk={bulk}, size={size}");
                if !expected.is_empty() {
                    expected[0] ^= 255;
                }
                assert_eq!(replies[1].kind, 101);
                assert_eq!(replies[1].body, expected);
                session.collect_memory().unwrap();
                assert_eq!(
                    session.dispatch(&packet(2, vec![])).unwrap()[0].body,
                    expected
                );
                session.dispatch(&packet(3, vec![])).unwrap();
            }
            let data: Vec<u8> = (0..8192).map(|i| (i % 251) as u8).collect();
            let mut expected = data[3..data.len() - 5].to_vec();
            let replies = session.dispatch(&packet(6, data)).unwrap();
            assert_eq!(replies.len(), 3);
            assert_eq!(replies[0].body, expected);
            let last = expected.len() - 1;
            expected.copy_within(..last, 1);
            assert_eq!(replies[1].body, expected);
            expected[1] = 99;
            assert_eq!(replies[2].body, expected);
            session.collect_memory().unwrap();
            assert_eq!(
                session.dispatch(&packet(2, vec![])).unwrap()[0].body,
                expected[1..expected.len() - 1]
            );
            session.dispatch(&packet(3, vec![])).unwrap();
            // Churn enough large inputs/outputs to expose accidentally retained
            // Store roots or the guest's output list, including trap cleanup.
            let data: Vec<u8> = (0..65547).map(|i| (i % 253) as u8).collect();
            for i in 0..80 {
                let result =
                    session.dispatch(&packet(if i % 4 == 0 { 4 } else { 1 }, data.clone()));
                assert_eq!(result.is_err(), i % 4 == 0);
                session.dispatch(&packet(3, vec![])).unwrap();
            }
            let settled = session.collect_memory().unwrap()["live_after_gc_bytes"]
                .as_u64()
                .unwrap();
            assert!(
                settled < initial + 65536,
                "bulk={bulk}: initial {initial}, settled {settled}"
            );
            for _ in 0..3 {
                assert_eq!(
                    session.collect_memory().unwrap()["live_after_gc_bytes"]
                        .as_u64()
                        .unwrap(),
                    settled
                );
            }
            // Descriptor frames must still enforce the original logical 2 MiB
            // output limit, even though the physical frame is only a few bytes.
            assert!(session.dispatch(&packet(5, vec![17; 1024 * 1024])).is_err());
            session.dispatch(&packet(3, vec![])).unwrap();
            assert!(
                session.collect_memory().unwrap()["live_after_gc_bytes"]
                    .as_u64()
                    .unwrap()
                    < initial + 65536
            );
            let replies = session.dispatch(&packet(1, vec![1; 32])).unwrap();
            assert_eq!(replies[0].body, vec![1; 24]);
            assert_eq!(session.metrics.bulk_input_packets > 0, bulk);
            assert_eq!(session.metrics.bulk_output_bodies > 0, bulk);
            assert_eq!(session.metrics.application_host_calls, 0);
        }
    }

    #[test]
    fn bulk_version_one_compiled_modules_keep_working() {
        // Recreate the original ABI (whole copied array, two-field list node)
        // without committing a generated module or depending on an old binary.
        fn replace_form(wat: &mut String, prefix: &str, replacement: &str) {
            let start = wat.find(prefix).unwrap();
            let mut depth = 0;
            let end = wat[start..]
                .char_indices()
                .find_map(|(at, c)| {
                    if c == '(' {
                        depth += 1;
                    }
                    if c == ')' {
                        depth -= 1;
                    }
                    (depth == 0).then_some(start + at + 1)
                })
                .unwrap();
            wat.replace_range(start..end, replacement);
        }
        let artifact = super::super::guest::compile(
            r#"
            serve(function () { return new Response('unused'); });
            __fsEvent = function (data) {
                var n = __native.bytes_length(data) - 24;
                __fsEmit(100, 7, 0, undefined, __fsView(data, 24, n));
            };
        "#,
        )
        .unwrap();
        let mut wat = artifact.wat;
        replace_form(
            &mut wat,
            "(type $fs_http_bulk_body",
            "(type $fs_http_bulk_body (struct (field $bytes (ref $fs_http_bytes)) (field $next (ref null $fs_http_bulk_body))))",
        );
        replace_form(
            &mut wat,
            "(global $fs_http_bulk_version",
            "(global $fs_http_bulk_version i32 (i32.const 1))",
        );
        replace_form(
            &mut wat,
            "(func $fs_http_bulk_snapshot",
            r#"
            (func $fs_http_bulk_snapshot (param $source anyref) (param $offset i32) (param $length i32) (result i32)
                (local $bytes (ref null $fs_http_bytes)) (local $copy (ref null $fs_http_bytes)) (local $slot i32)
                global.get $fs_http_bulk_count local.set $slot
                local.get $source call $fs_http_bytes_read local.set $bytes
                local.get $length array.new_default $fs_http_bytes local.set $copy
                local.get $copy ref.as_non_null i32.const 0 local.get $bytes ref.as_non_null local.get $offset local.get $length array.copy $fs_http_bytes $fs_http_bytes
                local.get $copy ref.as_non_null global.get $fs_http_bulk_head struct.new $fs_http_bulk_body global.set $fs_http_bulk_head
                local.get $slot i32.const 1 i32.add global.set $fs_http_bulk_count
                local.get $slot)
        "#,
        );
        let module = wasmtime::Module::new(
            &super::super::prepared::engine().unwrap(),
            wat::parse_str(wat).unwrap(),
        )
        .unwrap();
        let mut session = Session::with_options(&module, Duration::from_secs(30), true, true).unwrap();
        assert_eq!(session.bulk.as_ref().unwrap().version, 1);
        let input = vec![173; 8193];
        let replies = session.dispatch(&packet(1, input.clone())).unwrap();
        assert_eq!(replies[0].body, input);
        assert_eq!(session.metrics.bulk_output_bodies, 1);
    }

    #[test]
    #[cfg(offscript_latency_gc)]
    fn latency_gc_applies_to_one_session() {
        let module = super::super::prepared::compile_application(
            "serve(function () { return new Response('unused'); });", false
        ).unwrap().module;
        if module.engine().get_collector() != Some(wasmtime::Collector::Generational) {
            return;
        }
        let session = || Session::with_options(&module, Duration::from_secs(30), true, true).unwrap();
        let (mut enabled, ordinary) = (session(), session());
        enabled.enable_latency_gc();
        let reports = |session: &Session| session.memory_details()["gc_events"]
            .get("nursery_marks").is_some();
        assert!(reports(&enabled));
        assert!(!reports(&ordinary));
    }

    #[test]
    fn bulk_input_allocations_remain_in_diagnostic_totals() {
        let module = super::super::prepared::compile_application(
            "serve(function () { return new Response('unused'); }); __fsEvent = function (data) {};", true
        ).unwrap().module;
        let mut totals = Vec::new();
        for bulk in [false, true] {
            let mut session =
                Session::with_options(&module, Duration::from_secs(30), bulk, true).unwrap();
            let input = packet(1, vec![35; 8192]);
            session.dispatch(&input).unwrap();
            let before = session.metrics.gc_allocations;
            session.dispatch(&input).unwrap();
            totals.push(session.metrics.gc_allocations - before);
            assert_eq!(session.metrics.bulk_input_packets, if bulk { 2 } else { 0 });
        }
        assert_eq!(totals[0], totals[1]);
        assert!(totals[0] > 0);
    }
}
