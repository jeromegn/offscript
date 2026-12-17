//! The `compiler.cwasm` exports (see the crate documentation).

use crate::{
    GUEST_FLAG_LEGACY_GC_LAYOUT, GUEST_FLAG_LEGACY_LINEAR_MEMORY, GUEST_FLAG_NO_INLINING,
    REQUEST_HEADER,
};
use offscript::unikernel_dynamic::{DynamicBackendConfig, HostCallRequest, OffscriptDynamicBackend};
use std::cell::RefCell;

struct Session {
    backend: OffscriptDynamicBackend,
    response: Vec<u8>,
    status: i32,
}

thread_local! {
    static SESSION: RefCell<Option<Session>> = const { RefCell::new(None) };
    /// The seeded runtime's options, for a session initialized after the seed.
    static SEEDED_OPTIONS: std::cell::Cell<Option<offscript::JavascriptOptions>> = const { std::cell::Cell::new(None) };
}

/// Configure the backend for the guest `Engine`: the `.cwasm` of every unit
/// must carry its exact `Tunables`. Returns 0, or -1 if already initialized
/// with another configuration.
#[unsafe(no_mangle)]
pub extern "C" fn compiler_init(gc_heap_initial_bytes: u64, guest_flags: u32, eval_tier_threshold: u32) -> i32 {
    SESSION.with(|session| {
        let mut session = session.borrow_mut();
        if session.is_some() {
            return 0;
        }
        let mut config = DynamicBackendConfig { gc_heap_initial_bytes, ..Default::default() };
        if let Some(options) = SEEDED_OPTIONS.get() {
            config.options = options;
        }
        if eval_tier_threshold != 0 {
            config.eval_tier_threshold = eval_tier_threshold;
        }
        let mut backend = OffscriptDynamicBackend::new(config);
        backend.set_guest_codegen(
            guest_flags & GUEST_FLAG_LEGACY_GC_LAYOUT != 0,
            guest_flags & GUEST_FLAG_NO_INLINING != 0,
        );
        backend.set_legacy_linear_memory(guest_flags & GUEST_FLAG_LEGACY_LINEAR_MEMORY != 0);
        *session = Some(Session { backend, response: Vec::new(), status: 0 });
        0
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn compiler_alloc(len: u32) -> u32 {
    let mut bytes = std::mem::ManuallyDrop::new(Vec::<u8>::with_capacity(len as usize));
    bytes.as_mut_ptr() as u32
}

/// # Safety
///
/// `ptr` and `len` must come from one `compiler_alloc`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn compiler_free(ptr: u32, len: u32) {
    if ptr != 0 {
        drop(unsafe { Vec::<u8>::from_raw_parts(ptr as *mut u8, 0, len as usize) });
    }
}

/// Link units against the host's build of the runtime: its stored manifest
/// and Wasm. Takes ownership of both `compiler_alloc` buffers.
///
/// # Safety
///
/// Each pointer and length must come from one `compiler_alloc` whose bytes
/// are all initialized.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn compiler_seed_runtime(manifest_ptr: u32, manifest_len: u32, wasm_ptr: u32, wasm_len: u32) -> i32 {
    let manifest = unsafe { Vec::from_raw_parts(manifest_ptr as *mut u8, manifest_len as usize, manifest_len as usize) };
    let wasm = unsafe { Vec::from_raw_parts(wasm_ptr as *mut u8, wasm_len as usize, wasm_len as usize) };
    match offscript::unikernel_dynamic::seed_script_runtime(&manifest, wasm) {
        Ok(options) => {
            // Compile for the seeded runtime's options (`--node-compat`, ...).
            SEEDED_OPTIONS.set(Some(options));
            SESSION.with(|session| {
                if let Some(session) = session.borrow_mut().as_mut() {
                    session.backend.set_options(options);
                }
            });
            0
        }
        Err(error) => {
            eprintln!("compiler.cwasm: {error:#}");
            -1
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn compiler_reset_session() {
    SESSION.with(|session| {
        if let Some(session) = session.borrow_mut().as_mut() {
            session.backend.reset_state();
            session.response = Vec::new();
            session.status = 0;
        }
    });
}

/// # Safety
///
/// `ptr..ptr + len` must be initialized bytes of this module's memory.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn compiler_set_lazy_descriptors(ptr: u32, len: u32) -> i32 {
    let bytes = unsafe { std::slice::from_raw_parts(ptr as *const u8, len as usize) };
    SESSION.with(|session| match session.borrow_mut().as_mut() {
        Some(session) => match session.backend.set_main_lazy_descriptors(bytes) {
            Ok(()) => 0,
            Err(error) => {
                eprintln!("compiler.cwasm: {error:#}");
                -1
            }
        },
        None => -1,
    })
}

/// # Safety
///
/// `ptr..ptr + len` must be initialized bytes of this module's memory.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn compiler_compile(ptr: u32, len: u32) -> u64 {
    let bytes = unsafe { std::slice::from_raw_parts(ptr as *const u8, len as usize) };
    SESSION.with(|session| {
        let mut session = session.borrow_mut();
        let Some(session) = session.as_mut() else { return 0 };
        // The previous response was copied out by the guest.
        session.response = Vec::new();
        let Some((header, payload)) = bytes.split_at_checked(REQUEST_HEADER) else {
            session.status = -22;
            return 0;
        };
        let u32_at = |at: usize| u32::from_le_bytes(header[at..at + 4].try_into().unwrap());
        let u64_at = |at: usize| u64::from_le_bytes(header[at..at + 8].try_into().unwrap());
        let request = HostCallRequest {
            op: u32_at(0),
            flags: u32_at(4),
            arg0: u64_at(8),
            arg1: u64_at(16),
            arg2: u64_at(24),
        };
        let (status, body) = session.backend.handle_call(&request, payload);
        session.status = status.status;
        session.response = body;
        let response = &session.response;
        (response.as_ptr() as u32 as u64) | ((response.len() as u64) << 32)
    })
}

/// The `HostCallResponse::status` of the last `compiler_compile`.
#[unsafe(no_mangle)]
pub extern "C" fn compiler_status() -> i32 {
    SESSION.with(|session| session.borrow().as_ref().map_or(-1, |session| session.status))
}
