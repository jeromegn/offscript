//! Ring-0 `virtio-net` + `smoltcp` + `rustls` kernel glue (`FLAG_RING0_NET`).

use super::{
    ControlPage, FLAG_SHUTDOWN, Instance, RequestDispatcher, Result, Store, UnikernelHostState,
    control_page, format_err, idt, output_page_mut, rdtsc, read_ctrl, vm_traps,
};
use alloc::borrow::Cow;
use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use offscript_unikernel_host::csprng;
use offscript_unikernel_host::fetch::{OutboundFetch, Ring0FetchResponse};
use offscript_unikernel_host::net_sockets::{self, Ring0SocketOps, SocketError};
use offscript_unikernel_net::http_client::DEFAULT_TIMEOUT_US;
use offscript_unikernel_net::{
    FetchTimings, NetConfig, Platform, Request, Ring0Net, SocketEvent,
};

struct NetCell(UnsafeCell<Option<Box<Ring0Net>>>);
// SAFETY: single vCPU; `BUSY` serializes every access.
unsafe impl Sync for NetCell {}

static NET: NetCell = NetCell(UnsafeCell::new(None));
static INIT_FAILED: AtomicBool = AtomicBool::new(false);
static BUSY: AtomicBool = AtomicBool::new(false);
static BOOT_TSC: AtomicU64 = AtomicU64::new(0);
static BOOT_WALL_NS: AtomicU64 = AtomicU64::new(0);
/// `ControlPage::resume_generation` the connections belong to.
static NET_GENERATION: AtomicU64 = AtomicU64::new(0);
/// `ControlPage::rng_seed` the stack's TCP / DNS randomness was drawn under.
static NET_SEED: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// Maximum device idle per serve-loop iteration (bounded so
/// `FLAG_SHUTDOWN` is observed promptly).
const SERVE_IDLE_MAX_US: u64 = 10_000;

fn tsc_khz() -> u64 {
    match read_ctrl(&raw const control_page().tsc_khz) {
        0 => 1_000_000,
        k => k,
    }
}

fn clock_us() -> u64 {
    ((rdtsc() as u128 * 1000) / tsc_khz() as u128) as u64
}

fn unix_time_secs() -> u64 {
    let tsc = rdtsc();
    // Latch the (wall, TSC) pair the first time; later calls extrapolate.
    if BOOT_TSC.load(Ordering::Relaxed) == 0 {
        BOOT_WALL_NS.store(
            read_ctrl(&raw const control_page().wall_clock_ns),
            Ordering::Relaxed,
        );
        BOOT_TSC.store(tsc.max(1), Ordering::Relaxed);
    }
    let elapsed_ns = ((tsc.saturating_sub(BOOT_TSC.load(Ordering::Relaxed)) as u128
        * 1_000_000)
        / tsc_khz() as u128) as u64;
    BOOT_WALL_NS
        .load(Ordering::Relaxed)
        .saturating_add(elapsed_ns)
        / 1_000_000_000
}

fn dma_phys(vaddr: u64) -> Option<u64> {
    vm_traps::ensure_dma_phys(vaddr, true)
}

fn init(ctrl: &ControlPage) -> Option<Box<Ring0Net>> {
    let cfg = NetConfig::from_control(
        read_ctrl(&raw const ctrl.net_ipv4_be),
        read_ctrl(&raw const ctrl.net_gateway_ipv4_be),
        read_ctrl(&raw const ctrl.net_dns_ipv4_be),
        read_ctrl(&raw const ctrl.net_prefix_len),
        read_ctrl(&raw const ctrl.net_use_dhcp),
        read_ctrl(&raw const ctrl.net_listen_port),
    );
    let platform = Platform {
        virt_to_phys: dma_phys,
        clock_us,
        unix_time_secs,
        map_mmio_uc: Some(vm_traps::map_mmio_uc),
        mmio_override: read_ctrl(&raw const ctrl.virtio_net_mmio_gpa),
    };
    // SAFETY: Ring 0; the VMM / QEMU emulates PCI configuration mechanism #1.
    unsafe { Ring0Net::probe(8, cfg, platform, csprng::next_u64()) }.map(Box::new)
}

/// Run `f` on the (lazily initialized) stack; `None` if there is no
/// device or the stack is already borrowed further up the call chain.
fn with_net<R>(f: impl FnOnce(&mut Ring0Net) -> R) -> Option<R> {
    if BUSY.swap(true, Ordering::Acquire) {
        return None;
    }
    // SAFETY: `BUSY` grants exclusive access to `NET`.
    let slot = unsafe { &mut *NET.0.get() };
    let generation = read_ctrl(&raw const control_page().resume_generation);
    let seed = read_ctrl(&raw const control_page().rng_seed);
    let seed_changed = NET_SEED.iter().zip(seed).any(|(s, w)| s.load(Ordering::Relaxed) != w);
    if seed_changed {
        for (s, w) in NET_SEED.iter().zip(seed) {
            s.store(w, Ordering::Relaxed);
        }
    }
    if slot.is_none() && !INIT_FAILED.load(Ordering::Relaxed) {
        *slot = init(control_page());
        INIT_FAILED.store(slot.is_none(), Ordering::Relaxed);
        NET_GENERATION.store(generation, Ordering::Relaxed);
    } else if NET_GENERATION.load(Ordering::Relaxed) != generation {
        // Restored from a snapshot: every peer (and the switch state
        // behind it) belongs to the VM that took it; resumption tickets
        // must not be shared between the VMs restored from one snapshot,
        // and neither may TCP sequence numbers, DNS ids or source ports.
        NET_GENERATION.store(generation, Ordering::Relaxed);
        if let Some(net) = slot.as_deref_mut() {
            net.reset_connections();
            net.reseed(csprng::next_u64());
        }
    } else if seed_changed {
        // A restore that kept its generation (connections stay) but brought
        // a new seed: diverge from the other VMs restored from that snapshot.
        if let Some(net) = slot.as_deref_mut() {
            net.reseed(csprng::next_u64());
        }
    }
    let r = slot.as_deref_mut().map(f);
    BUSY.store(false, Ordering::Release);
    r
}

/// [`offscript_unikernel_host::fetch::Ring0FetchFn`]: one blocking request.
pub fn fetch(req: &OutboundFetch) -> Option<Ring0FetchResponse> {
    let headers: Vec<(&str, &str)> = req
        .headers
        .chunks_exact(2)
        .map(|kv| (kv[0].as_str(), kv[1].as_str()))
        .collect();
    let request = Request {
        method: &req.method,
        url: &req.url,
        headers: &headers,
        body: req.body.as_deref(),
    };
    let mut timings = FetchTimings::default();
    let resp = with_net(|net| net.fetch(&request, DEFAULT_TIMEOUT_US, &mut timings))?.ok()?;
    Some(Ring0FetchResponse {
        status: resp.status,
        status_text: resp.status_text,
        url: resp.url,
        redirected: resp.redirected,
        headers: resp.headers,
        body: resp.body,
    })
}

// ---------------------------------------------------------------------------
// `node:net` / `node:tls` sockets (`offscript_unikernel_host::net_sockets`)
// ---------------------------------------------------------------------------

/// Kernel socket backend for `offscript:node::{tcp_start, tcp_ctl}`.
pub static SOCKET_OPS: Ring0SocketOps = Ring0SocketOps {
    connect: sock_connect,
    write: sock_write,
    end: sock_end,
    destroy: sock_destroy,
    upgrade_tls: sock_upgrade_tls,
    poll: sock_poll,
};

fn busy() -> SocketError {
    ("EAGAIN", String::from("network stack busy"))
}

fn sock_connect(host: &str, port: u16, sni: Option<&str>) -> core::result::Result<u64, SocketError> {
    match with_net(|net| net.socket_connect(host, port, sni)) {
        Some(r) => r,
        None if INIT_FAILED.load(Ordering::Relaxed) => Err((
            "ENETUNREACH",
            alloc::format!("connect ENETUNREACH {host}:{port} (no virtio-net device)"),
        )),
        None => Err(busy()),
    }
}

fn sock_write(id: u64, data: &[u8]) -> bool {
    with_net(|net| net.socket_write(id, data)).unwrap_or(false)
}

fn sock_end(id: u64) {
    with_net(|net| net.socket_end(id));
}

fn sock_destroy(id: u64) {
    with_net(|net| net.socket_destroy(id));
}

fn sock_upgrade_tls(id: u64, sni: &str) -> core::result::Result<(), SocketError> {
    with_net(|net| net.socket_upgrade_tls(id, sni)).unwrap_or_else(|| Err(busy()))
}

/// Kernel-side event scratch, reused between polls.
struct EventCell(UnsafeCell<Vec<(u64, SocketEvent)>>);
// SAFETY: single vCPU; only touched inside `with_net`.
unsafe impl Sync for EventCell {}
static EVENTS: EventCell = EventCell(UnsafeCell::new(Vec::new()));

fn sock_poll(out: &mut Vec<(u64, net_sockets::SocketEvent)>, idle_us: u64) -> usize {
    with_net(|net| {
        // SAFETY: `with_net` holds `BUSY`.
        let events = unsafe { &mut *EVENTS.0.get() };
        let open = net.poll_sockets(events, idle_us);
        out.extend(events.drain(..).map(|(id, ev)| {
            let ev = match ev {
                SocketEvent::Connected { local, remote } => net_sockets::SocketEvent::Connected {
                    local: (local.0.octets(), local.1),
                    remote: (remote.0.octets(), remote.1),
                },
                SocketEvent::TlsUpgraded { alpn } => net_sockets::SocketEvent::TlsUpgraded(alpn),
                SocketEvent::Data(d) => net_sockets::SocketEvent::Data(d),
                SocketEvent::Eof => net_sockets::SocketEvent::Eof,
                SocketEvent::Error { code, message } => {
                    net_sockets::SocketEvent::Error(code, message)
                }
            };
            (id, ev)
        }));
        if events.capacity() > 256 {
            *events = Vec::new();
        }
        open
    })
    .unwrap_or(0)
}

/// Inbound HTTP/1.1 request loop over TCP (replaces the
/// `HC_READY_FOR_REQUEST` / `HC_HTTP_RESPONSE` mailbox).
pub fn serve(
    store: &mut Store<UnikernelHostState>,
    ctrl: &ControlPage,
    instance: &Instance,
    rt_inst: Option<&Instance>,
    export_name: &str,
) -> Result<()> {
    let dispatcher = RequestDispatcher::build(store, instance, rt_inst, export_name)?;
    with_net(Ring0Net::listen)
        .ok_or_else(|| format_err!("FLAG_RING0_NET: no virtio-net device"))?
        .map_err(|e| format_err!("FLAG_RING0_NET: listen failed: {e}"))?;
    let mut ingress: Vec<u8> = Vec::with_capacity(1024);
    let mut egress: Vec<u8> = Vec::with_capacity(256);

    while (read_ctrl(&raw const ctrl.flags) & FLAG_SHUTDOWN) == 0 {
        // `node:net` sockets opened by earlier requests keep progressing.
        let sockets_busy = !store.data().net_sockets.is_empty()
            && offscript_unikernel_host::timers::step_async_event_loop(
                store,
                rt_inst.unwrap_or(instance),
            )?;
        let idle = if sockets_busy { 0 } else { SERVE_IDLE_MAX_US };
        let Some(tok) = with_net(|net| net.poll_request(&mut ingress, idle)).flatten() else {
            continue;
        };
        let t0 = rdtsc();
        store.data_mut().sync_resume_generation();
        let req: Cow<'_, [u8]> = match core::str::from_utf8(&ingress) {
            Ok(_) => Cow::Borrowed(&ingress),
            Err(_) => Cow::Owned(String::from_utf8_lossy(&ingress).into_owned().into_bytes()),
        };
        let ok = dispatcher.handle(store, ctrl, &req, &mut egress).is_ok()
            && offscript_unikernel_host::fetch::pump_pending_fetches(
                store,
                rt_inst.unwrap_or(instance),
            )
            .is_ok();
        drop(req);
        if !ok {
            egress.clear();
            egress.extend_from_slice(
                b"500\ncontent-type\ttext/plain;charset=UTF-8\n\nInternal Server Error",
            );
        }
        // The request's file writes reach the disk before its response leaves.
        offscript_unikernel_host::wasi::nvme_writeback(store.data_mut());
        with_net(|net| net.respond(tok, &egress));
        // Bound retained scratch capacity after a spike payload.
        for buf in [&mut ingress, &mut egress] {
            if buf.capacity() > 64 * 1024 {
                buf.clear();
                buf.shrink_to(1024);
            }
        }
        let out = output_page_mut();
        out.call_cycles = rdtsc().saturating_sub(t0);
        out.trap_count = idt::wasm_trap_count() as u32;
        out.demand_commits = vm_traps::demand_commit_count() as u32;
    }
    // Graceful close: flush queued responses for a bounded time.
    let _ = with_net(|net| net.drain(100_000));
    Ok(())
}
