//! Warm `L0` snapshot builder & runner helpers for `--node-compat` ES module
//! graphs (`compile_graph_linked_with_options` + `JavascriptOptions { node_compat: true, .. }`).
//!
//! The `--node-compat` Script runtime is shared by every tenant in Slot 0,
//! next to the lazy engines (regex, normalizer, Temporal, Intl) and the
//! FSI1/FSTZ1 data blobs. A linked tenant unit (Slot 1) imports that runtime.
//!
//! - [`NodeL0Template::capture`] boots the runtime once and captures the
//!   shared generic `L0`. The guest links every runtime import
//!   (`offscript:node`, `offscript:js`, WASI, ...) during that boot.
//!   [`NodeL0Template::runtime_imports`] lists what was linked, and
//!   [`NodeL0Template::check_unit_links`] checks a unit's runtime imports
//!   against the runtime's exports before anything boots.
//! - [`NodeL0Template::capture_tenant`] restores `L0` with a tenant unit and
//!   runs `$init` to `HC_READY_FOR_REQUEST`. That evaluates the ES module
//!   graph, so the bundle's modules and its `node:` built-ins are compiled
//!   here, once, by an attached [`DynamicCompilerBackend`]. The result is a
//!   sparse `L1` delta ([`NodeTenant`]). Requests served from `L1` (and every
//!   `reset_to_template` / hot-swap back to it) need no compiler and no
//!   `HC_HOST_CALL`.
//! - [`NodeL0Template::spawn_shell`] / [`NodeL0Template::hot_swap`] map
//!   tenants onto pooled shells that share the single `L0` `memfd`
//!   ([`VmShellPool::hot_swap_layered`]).
//! - [`NodeL0Template::bare_metal_pack`] packs the same Slot 0 inputs and a
//!   tenant unit into an `OFFSBM01` [`BareMetalPack`] for bare-metal boots.
//! - [`ProcessDynamicBackend`] serves `HOST_OP_DYNAMIC_*` from a sidecar
//!   process. The compiler lives in the root `offscript` crate, which this
//!   crate cannot depend on.

use crate::bare_image::BareMetalPack;
use crate::dynamic_host::DynamicCompilerBackend;
use crate::nvme_emu::NvmeEmulator;
use crate::pool::{HotSwapStats, SharedKvmContext, TenantApp, VmShellPool};
use crate::snapshot::{MaterializedSnapshot, SnapshotLayer, WarmVm};
use crate::{RunRequest, UnikernelImage, precompile_for_unikernel};
use anyhow::{Context, Result, bail, ensure};
use kvm_ioctls::Kvm;
use offscript_unikernel_abi::*;
use std::io::{Read, Write};
use std::sync::Arc;
use std::time::Instant;

/// `offscript vm`'s defaults for the shared `--node-compat` `L0`.
pub const NODE_GC_HEAP_BYTES: u64 = 2 << 20;
pub const NODE_SLOT3_BYTES: usize = 24 << 20;
/// The linked unit's entry (`compile_script_unit_with_options`).
pub const NODE_UNIT_EXPORT: &str = "wasi:cli/run@0.2.1#run";

/// Slot 0 inputs of a `--node-compat` `L0`. `runtime` is the node-compat
/// Script runtime as `.wasm` (precompiled here) or unikernel `.cwasm`;
/// `engines` are the `[regex, normalizer, temporal, intl]` `.cwasm`s.
#[derive(Clone, Copy)]
pub struct NodeL0Assets<'a> {
    pub runtime: &'a [u8],
    pub engines: [Option<&'a [u8]>; 4],
    pub intl_data: Option<&'a [u8]>,
    pub tz_data: Option<&'a [u8]>,
    pub host_cap_flags: u32,
    pub gc_heap_bytes: u64,
    pub slot3_bytes: usize,
}

impl<'a> NodeL0Assets<'a> {
    pub fn new(runtime: &'a [u8]) -> Self {
        Self {
            runtime,
            engines: [None; 4],
            intl_data: None,
            tz_data: None,
            host_cap_flags: HOST_CAP_ALL,
            gc_heap_bytes: NODE_GC_HEAP_BYTES,
            slot3_bytes: NODE_SLOT3_BYTES,
        }
    }
}

/// A `.wasm` (`\0asm`) input is precompiled for the guest; anything else is
/// taken as a unikernel `.cwasm` and borrowed.
fn guest_cwasm<'b>(bytes: &'b [u8], gc_heap_bytes: u64) -> Result<std::borrow::Cow<'b, [u8]>> {
    if is_wasm(bytes) {
        Ok(precompile_for_unikernel(bytes, gc_heap_bytes)?.into())
    } else {
        Ok(bytes.into())
    }
}

fn is_wasm(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\0asm")
}

/// The captured shared `--node-compat` `L0`.
pub struct NodeL0Template {
    pub kernel: UnikernelImage,
    pub l0_layer: SnapshotLayer,
    pub l0: MaterializedSnapshot,
    /// `(module, name)` of every runtime import the guest linked at `L0`
    /// boot (empty when the runtime was given as `.cwasm`).
    pub runtime_imports: Vec<(String, String)>,
    /// The runtime's export names, sorted (empty for a `.cwasm` runtime).
    pub runtime_exports: Vec<String>,
    pub gc_heap_bytes: u64,
    pub slot3_bytes: usize,
    pub capture_micros: u64,
}

/// [`NodeL0Template::check_unit_links`]: a unit's imports from the runtime.
#[derive(Debug, Default)]
pub struct UnitLinkReport {
    /// The unit's import module naming the runtime (`offscript:<id>`).
    pub runtime_module: Option<String>,
    pub runtime_imports: usize,
    /// Runtime imports the runtime does not export (must be empty).
    pub missing: Vec<String>,
}

impl NodeL0Template {
    /// Pack Slot 0 (`elf` + runtime + engines + data) and capture `L0`.
    pub fn capture(kvm: &Kvm, elf: &[u8], assets: &NodeL0Assets<'_>) -> Result<Self> {
        let t = Instant::now();
        let (runtime_imports, runtime_exports) = if is_wasm(assets.runtime) {
            let mut exports: Vec<String> = wasm_exports(assets.runtime)?.into_iter().map(|(n, _)| n).collect();
            exports.sort_unstable();
            let imports = wasm_imports(assets.runtime)?.into_iter().map(|(m, n, _)| (m, n)).collect();
            (imports, exports)
        } else {
            (Vec::new(), Vec::new())
        };
        let runtime = guest_cwasm(assets.runtime, assets.gc_heap_bytes).context("precompiling the node runtime")?;
        let kernel = UnikernelImage::load_elf_with_capabilities(
            elf,
            Some(&runtime),
            assets.engines,
            assets.intl_data,
            assets.tz_data,
            assets.host_cap_flags,
        )
        .context("packing Slot 0 (kernel + node runtime + engines)")?;
        drop(runtime);
        let l0_layer = WarmVm::capture_l0_base(kvm, &kernel, assets.slot3_bytes, assets.gc_heap_bytes)
            .context("booting the node runtime to the L0 checkpoint")?;
        let l0 = MaterializedSnapshot::from_layers(&l0_layer, &[])?;
        Ok(Self {
            kernel,
            l0_layer,
            l0,
            runtime_imports,
            runtime_exports,
            gc_heap_bytes: assets.gc_heap_bytes,
            slot3_bytes: assets.slot3_bytes,
            capture_micros: t.elapsed().as_micros() as u64,
        })
    }

    /// Check a linked unit's (`.wasm`) imports of the runtime against the
    /// runtime's exports. Needs both as `.wasm`.
    pub fn check_unit_links(&self, unit_wasm: &[u8]) -> Result<UnitLinkReport> {
        ensure!(is_wasm(unit_wasm), "check_unit_links needs the unit as .wasm");
        ensure!(!self.runtime_exports.is_empty(), "check_unit_links needs a .wasm runtime");
        // Host modules are linked by the guest itself; the runtime is the
        // remaining module the unit imports most from.
        let host = |m: &str| m.starts_with("wasi") || matches!(m, "offscript:js" | "offscript:node");
        let imports = wasm_imports(unit_wasm)?;
        let mut counts = std::collections::BTreeMap::<&str, usize>::new();
        for (module, _, _) in imports.iter().filter(|(m, _, _)| !host(m)) {
            *counts.entry(module).or_default() += 1;
        }
        let Some((&module, &n)) = counts.iter().max_by_key(|(_, n)| **n) else {
            return Ok(UnitLinkReport::default());
        };
        let missing = imports
            .iter()
            .filter(|(m, name, _)| m == module && self.runtime_exports.binary_search(name).is_err())
            .map(|(_, name, _)| name.clone())
            .collect();
        Ok(UnitLinkReport { runtime_module: Some(module.to_owned()), runtime_imports: n, missing })
    }

    /// A run request for linked units on this `L0`.
    pub fn request(&self) -> RunRequest<'static> {
        RunRequest {
            export_name: NODE_UNIT_EXPORT,
            call_kind: CALL_OFFSCRIPT_RUN,
            gc_heap_initial_bytes: self.gc_heap_bytes,
            slot3_size_bytes: self.slot3_bytes,
            ..Default::default()
        }
    }

    /// Restore `L0` with `unit` (`.wasm` or `.cwasm`) in Slot 1.
    pub fn boot(&self, kvm: &Kvm, unit_cwasm: &[u8], rng_seed: [u64; 4]) -> Result<WarmVm> {
        WarmVm::restore_from_layers(kvm, &self.kernel, &self.l0, &[], Some(unit_cwasm), rng_seed, 1)
    }

    /// Capture tenant `name`'s `L1`: restore `L0` with the unit, attach the
    /// compiler and NVMe controller, and run `$init` (the module graph's
    /// evaluation) to `HC_READY_FOR_REQUEST`.
    pub fn capture_tenant(&self, kvm: &Kvm, name: &str, unit: &[u8], setup: TenantSetup) -> Result<NodeTenant> {
        let t = Instant::now();
        let unit_cwasm = guest_cwasm(unit, self.gc_heap_bytes)?.into_owned();
        // `$init` may draw random values that every instance of this `L1`
        // then shares; they must not be predictable.
        let mut vm = self.boot(kvm, &unit_cwasm, crate::fresh_rng_seed())?;
        if let Some(backend) = setup.backend {
            vm.set_dynamic_backend(Some(backend));
        }
        if let Some(nvme) = setup.nvme {
            vm.attach_nvme(nvme);
        }
        if let Some(wasi) = setup.wasi {
            vm.set_wasi_config(wasi);
        }
        let (l1, init_console) = vm
            .run_to_l1_checkpoint(&self.request(), self.l0.base_l0_hash, setup.request_loop)
            .with_context(|| format!("running tenant {name}'s $init to its L1 checkpoint"))?;
        let capture_host_calls = vm.host_call_count();
        let nvme = vm.detach_nvme()?;
        let app = Arc::new(TenantApp::from_cwasm_and_l1(name, &unit_cwasm, &self.l0_layer, l1)?);
        Ok(NodeTenant {
            app,
            init_console,
            capture_host_calls,
            capture_micros: t.elapsed().as_micros() as u64,
            nvme,
        })
    }

    /// A pooled shell mapping the shared `L0` `memfd` with `tenant`'s `L1`
    /// scattered on top (cross-tenant [`Self::hot_swap`] stays zero-`mmap`).
    /// The shell keeps the template's `resume_generation` (its drivers stay
    /// bound); the guest reseeds because `rng_seed` differs from the one the
    /// `L1` recorded: give every shell its own ([`crate::fresh_rng_seed`]).
    pub fn spawn_shell(&self, ctx: &SharedKvmContext, tenant: &NodeTenant, rng_seed: [u64; 4]) -> Result<WarmVm> {
        WarmVm::restore_pooled(
            ctx.kvm(),
            ctx.cpuid(),
            &self.kernel,
            &self.l0,
            &[&tenant.app.l1_layer],
            Some(tenant.app.slot1_target()),
            rng_seed,
            1,
        )
    }

    /// Hot-swap `vm` to `tenant` (a delta reset when it already hosts it).
    /// An attached NVMe disk follows ([`Self::rebind_nvme`]); its time is
    /// not part of [`HotSwapStats::swap_micros`].
    pub fn hot_swap(&self, vm: &mut WarmVm, tenant: &NodeTenant, rng_seed: [u64; 4]) -> Result<HotSwapStats> {
        let stats = VmShellPool::hot_swap_layered(vm, &self.l0, &tenant.app, rng_seed)?;
        Self::rebind_nvme(vm, tenant)?;
        Ok(stats)
    }

    /// Rewind `vm` to `tenant`'s `L1` for its next turn: RAM and vCPU
    /// ([`WarmVm::reset_to_template`]), and an attached NVMe controller back
    /// to its `L1` state (the disk keeps its data unless it can rewind).
    pub fn reset(vm: &mut WarmVm, tenant: &NodeTenant, rng_seed: [u64; 4]) -> Result<usize> {
        let pages = vm.reset_to_template(&tenant.app.l1_template, rng_seed)?;
        if vm.nvme_template().is_none() {
            Self::rebind_nvme(vm, tenant)?;
        }
        Ok(pages)
    }

    /// Put `vm`'s attached disk under the NVMe controller state `tenant`'s
    /// `L1` was captured with. The guest driver in that `L1` (probed during
    /// `$init`, when WASI preopens are listed) owns queues at that state's
    /// head/tail positions; a disk shared by tenants moves without copying
    /// its contents (the emulator's [`crate::nvme_emu::NvmeEmuStats`] restart).
    /// `Ok(false)`: no disk attached, or an `L1` captured without NVMe (its
    /// guest found none and will not look again).
    pub fn rebind_nvme(vm: &mut WarmVm, tenant: &NodeTenant) -> Result<bool> {
        if vm.nvme().is_none() || tenant.app.l1_layer.nvme_snapshot().is_none() {
            return Ok(false);
        }
        let emu = vm.detach_nvme()?.expect("attached");
        let batch = emu.max_read_batch();
        vm.attach_restored_nvme(emu.into_disk(), &[&tenant.app.l1_layer])?;
        vm.nvme_mut().expect("attached").set_max_read_batch(batch);
        Ok(true)
    }

    /// `OFFSBM01` pack of the same Slot 0 inputs plus `unit_cwasm` (borrowed,
    /// no copies): `crates/unikernel/src/bare_metal.rs` boots it without a VMM.
    pub fn bare_metal_pack<'a>(&self, assets: &NodeL0Assets<'a>, unit_cwasm: &'a [u8]) -> Result<BareMetalPack<'a>> {
        ensure!(!is_wasm(assets.runtime) && !is_wasm(unit_cwasm), "bare-metal packs carry .cwasm images");
        let mut pack = BareMetalPack::new(unit_cwasm)
            .with_runtime_cwasm(assets.runtime)
            .with_call(CALL_OFFSCRIPT_RUN, NODE_UNIT_EXPORT)?
            .with_gc_heap_initial_bytes(self.gc_heap_bytes)
            .with_host_cap_flags(assets.host_cap_flags);
        for (i, engine) in assets.engines.iter().enumerate() {
            if let Some(engine) = engine {
                pack = pack.with_engine_cwasm(i, *engine)?;
            }
        }
        if let Some(intl) = assets.intl_data {
            pack = pack.with_intl_data(intl);
        }
        if let Some(tz) = assets.tz_data {
            pack = pack.with_tz_data(tz);
        }
        Ok(pack)
    }
}

/// What [`NodeL0Template::capture_tenant`] attaches for `$init`.
#[derive(Default)]
pub struct TenantSetup {
    /// Compiles the bundle's modules (linked units compile them at `$init`).
    pub backend: Option<Box<dyn DynamicCompilerBackend>>,
    /// Detached again after capture ([`NodeTenant::nvme`]).
    pub nvme: Option<NvmeEmulator>,
    pub wasi: Option<crate::wasi_host::WasiConfig>,
    /// `FLAG_REQUEST_LOOP`: the app serves `__es.module_host(100, ..)` turns.
    pub request_loop: bool,
}

/// A tenant's `L1` on a [`NodeL0Template`].
pub struct NodeTenant {
    pub app: Arc<TenantApp>,
    pub init_console: String,
    /// `HC_HOST_CALL`s spent during `$init` (module compilation).
    pub capture_host_calls: u64,
    pub capture_micros: u64,
    /// The NVMe controller attached for `$init`, if any.
    pub nvme: Option<NvmeEmulator>,
}

impl NodeTenant {
    pub fn l1_pages(&self) -> usize {
        self.app.l1_layer.pages.len()
    }
}

// ---------------------------------------------------------------------------
// Sidecar compiler
// ---------------------------------------------------------------------------

/// Frame tags of the [`ProcessDynamicBackend`] protocol.
pub const PROCESS_BACKEND_CALL: u8 = 1;
pub const PROCESS_BACKEND_RESET: u8 = 2;

/// A [`DynamicCompilerBackend`] served by a child process over its
/// stdin/stdout, for hosts that cannot link the compiler.
///
/// Request frame: `tag:u8`, then for [`PROCESS_BACKEND_CALL`] the 48-byte
/// `#[repr(C)]` [`HostCallRequest`], `len:u32` LE and `len` request bytes.
/// Response frame: the 32-byte [`HostCallResponse`], `len:u32` LE and
/// `len` payload bytes. [`PROCESS_BACKEND_RESET`] has no body and no reply.
/// A failed exchange answers status `-5` (`EIO`) and drops the child.
pub struct ProcessDynamicBackend {
    child: Option<std::process::Child>,
    calls: u64,
}

impl ProcessDynamicBackend {
    pub fn spawn(mut command: std::process::Command) -> Result<Self> {
        let child = command
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .context("spawning the dynamic compiler process")?;
        Ok(Self { child: Some(child), calls: 0 })
    }

    pub fn calls(&self) -> u64 {
        self.calls
    }

    fn exchange(&mut self, req: &HostCallRequest, req_bytes: &[u8]) -> Result<(HostCallResponse, Vec<u8>)> {
        let child = self.child.as_mut().context("dynamic compiler process exited")?;
        let stdin = child.stdin.as_mut().context("compiler stdin")?;
        let len = u32::try_from(req_bytes.len())?;
        let mut head = [0u8; 1 + 48 + 4];
        head[0] = PROCESS_BACKEND_CALL;
        head[1..49].copy_from_slice(pod_bytes(req));
        head[49..].copy_from_slice(&len.to_le_bytes());
        stdin.write_all(&head)?;
        stdin.write_all(req_bytes)?;
        stdin.flush()?;
        let stdout = child.stdout.as_mut().context("compiler stdout")?;
        let mut resp = HostCallResponse::default();
        let mut tail = [0u8; 32 + 4];
        stdout.read_exact(&mut tail)?;
        pod_bytes_mut(&mut resp).copy_from_slice(&tail[..32]);
        let n = u32::from_le_bytes(tail[32..].try_into()?) as usize;
        ensure!(n <= 256 << 20, "dynamic compiler response too large ({n} B)");
        let mut payload = vec![0u8; n];
        stdout.read_exact(&mut payload)?;
        Ok((resp, payload))
    }
}

impl DynamicCompilerBackend for ProcessDynamicBackend {
    fn handle_dynamic_call(&mut self, req: &HostCallRequest, req_bytes: &[u8]) -> (HostCallResponse, Vec<u8>) {
        self.calls += 1;
        match self.exchange(req, req_bytes) {
            Ok(r) => r,
            Err(_) => {
                if let Some(mut child) = self.child.take() {
                    let _ = child.kill();
                    let _ = child.wait();
                }
                (HostCallResponse { status: -5, ..Default::default() }, Vec::new())
            }
        }
    }

    fn reset_vm_state(&mut self) {
        if let Some(stdin) = self.child.as_mut().and_then(|c| c.stdin.as_mut()) {
            let _ = stdin.write_all(&[PROCESS_BACKEND_RESET]).and_then(|()| stdin.flush());
        }
    }
}

impl Drop for ProcessDynamicBackend {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            drop(child.stdin.take());
            let _ = child.wait();
        }
    }
}

fn pod_bytes<T: Copy>(v: &T) -> &[u8] {
    // SAFETY: only used on the `#[repr(C)]`, padding-free ABI structs above.
    unsafe { std::slice::from_raw_parts((v as *const T).cast::<u8>(), size_of::<T>()) }
}

fn pod_bytes_mut<T: Copy>(v: &mut T) -> &mut [u8] {
    // SAFETY: as `pod_bytes`; every bit pattern is a valid value of them.
    unsafe { std::slice::from_raw_parts_mut((v as *mut T).cast::<u8>(), size_of::<T>()) }
}

// ---------------------------------------------------------------------------
// Minimal Wasm import/export section reader
// ---------------------------------------------------------------------------

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn byte(&mut self) -> Result<u8> {
        let b = *self.bytes.get(self.at).context("truncated Wasm module")?;
        self.at += 1;
        Ok(b)
    }

    fn leb(&mut self) -> Result<u64> {
        let (mut value, mut shift) = (0u64, 0u32);
        loop {
            let b = self.byte()?;
            ensure!(shift < 64, "overlong LEB128");
            value |= u64::from(b & 0x7f) << shift;
            shift += 7;
            if b & 0x80 == 0 {
                return Ok(value);
            }
        }
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self.at.checked_add(n).filter(|&e| e <= self.bytes.len()).context("truncated Wasm module")?;
        let s = &self.bytes[self.at..end];
        self.at = end;
        Ok(s)
    }

    fn name(&mut self) -> Result<String> {
        let n = self.leb()? as usize;
        Ok(String::from_utf8_lossy(self.take(n)?).into_owned())
    }

    /// A value/reference type: one byte, or `0x63`/`0x64` plus a heap type.
    fn val_type(&mut self) -> Result<()> {
        if matches!(self.byte()?, 0x63 | 0x64) {
            self.leb()?;
        }
        Ok(())
    }

    fn limits(&mut self) -> Result<()> {
        let flags = self.byte()?;
        self.leb()?;
        if flags & 1 != 0 {
            self.leb()?;
        }
        Ok(())
    }
}

/// The payload of every section with id `id`.
fn sections(wasm: &[u8], id: u8) -> Result<Vec<&[u8]>> {
    ensure!(is_wasm(wasm) && wasm.len() >= 8, "not a Wasm module");
    let mut r = Reader { bytes: wasm, at: 8 };
    let mut out = Vec::new();
    while r.at < wasm.len() {
        let sid = r.byte()?;
        let len = r.leb()? as usize;
        let body = r.take(len)?;
        if sid == id {
            out.push(body);
        }
    }
    Ok(out)
}

/// `(module, name, kind)` of every import.
pub fn wasm_imports(wasm: &[u8]) -> Result<Vec<(String, String, u8)>> {
    let mut out = Vec::new();
    for body in sections(wasm, 2)? {
        let mut r = Reader { bytes: body, at: 0 };
        for _ in 0..r.leb()? {
            let (module, name) = (r.name()?, r.name()?);
            let kind = r.byte()?;
            match kind {
                0 => {
                    r.leb()?;
                }
                1 => {
                    r.val_type()?;
                    r.limits()?;
                }
                2 => r.limits()?,
                3 => {
                    r.val_type()?;
                    r.byte()?;
                }
                4 => {
                    r.byte()?;
                    r.leb()?;
                }
                k => bail!("unknown import kind {k:#x}"),
            }
            out.push((module, name, kind));
        }
    }
    Ok(out)
}

/// `(name, kind)` of every export.
pub fn wasm_exports(wasm: &[u8]) -> Result<Vec<(String, u8)>> {
    let mut out = Vec::new();
    for body in sections(wasm, 7)? {
        let mut r = Reader { bytes: body, at: 0 };
        for _ in 0..r.leb()? {
            let name = r.name()?;
            let kind = r.byte()?;
            r.leb()?;
            out.push((name, kind));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_imports_and_exports_including_gc_reference_types() {
        // (type $a (array (mut i8))) (type (func (param i32)))
        // (import "offscript:rt" "f" (func (type 1)))
        // (import "offscript:rt" "t" (table 1 2 (ref null $a)))
        // (import "wasi_snapshot_preview1" "m" (memory 1))
        // (import "offscript:rt" "g" (global (mut (ref null $a))))
        // (export "run" (func 0)) (export "memory" (memory 0))
        fn name(s: &str) -> Vec<u8> {
            [&[s.len() as u8][..], s.as_bytes()].concat()
        }
        fn section(id: u8, body: Vec<u8>) -> Vec<u8> {
            [vec![id, body.len() as u8], body].concat()
        }
        let rt = name("offscript:rt");
        let imports = [
            vec![4],
            [rt.clone(), name("f"), vec![0, 1]].concat(),
            [rt.clone(), name("t"), vec![1, 0x63, 0, 1, 1, 2]].concat(),
            [name("wasi_snapshot_preview1"), name("m"), vec![2, 0, 1]].concat(),
            [rt, name("g"), vec![3, 0x63, 0, 1]].concat(),
        ]
        .concat();
        let exports = [vec![2], name("run"), vec![0, 0], name("memory"), vec![2, 0]].concat();
        let wasm = [
            b"\0asm\x01\0\0\0".to_vec(),
            section(1, vec![2, 0x5e, 0x78, 1, 0x60, 1, 0x7f, 0]),
            section(2, imports),
            section(7, exports),
        ]
        .concat();
        let imports = wasm_imports(&wasm).unwrap();
        assert_eq!(
            imports.iter().map(|(m, n, k)| (m.as_str(), n.as_str(), *k)).collect::<Vec<_>>(),
            [("offscript:rt", "f", 0), ("offscript:rt", "t", 1), ("wasi_snapshot_preview1", "m", 2), ("offscript:rt", "g", 3)]
        );
        assert_eq!(wasm_exports(&wasm).unwrap(), [("run".to_owned(), 0), ("memory".to_owned(), 2)]);
    }

    #[test]
    fn process_backend_frames_round_trip_through_a_child() {
        // `cat` echoes the request frame, which reads back as a response
        // header (its first 32 bytes) and a length word (bytes 32..36, all
        // zero inside `arg2`), i.e. an empty payload.
        let mut backend = ProcessDynamicBackend::spawn(std::process::Command::new("cat")).unwrap();
        let req = HostCallRequest { op: 0x0501, flags: 7, arg0: 9, ..Default::default() };
        let (resp, payload) = backend.handle_dynamic_call(&req, b"abc");
        let mut frame = vec![PROCESS_BACKEND_CALL];
        frame.extend_from_slice(pod_bytes(&req));
        assert_eq!(pod_bytes(&resp), &frame[..32]);
        assert_eq!(&frame[32..36], &[0; 4]);
        assert!(payload.is_empty());
        assert_eq!(backend.calls(), 1);
    }
}
