//! Instruction-trace host: production CLI setup, on its process leader.
//! The companion trace-call.py supplies a 16 MiB main stack and controls only
//! the exact PID it spawns. Production keeps its normal guest worker thread.
#[path = "../../src/cli/mod.rs"]
mod cli;
#[path = "../../src/cli/allocator.rs"]
mod native_allocator;

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn main() -> std::process::ExitCode {
    let mut stack = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: one initialized output record; no pointers escape this call.
    if unsafe { libc::getrlimit(libc::RLIMIT_STACK, &mut stack) } != 0
        || stack.rlim_cur < 16 * 1024 * 1024 as libc::rlim_t
    {
        eprintln!("trace host requires a 16 MiB main stack");
        return std::process::ExitCode::FAILURE;
    }
    eprintln!("OFFSCRIPT_TRACE_MAIN_PID {}", std::process::id());
    #[cfg(feature = "jemalloc")]
    offscript_preparation_buffer::prefer_native_tables();
    native_allocator::release_loader_metadata();
    native_allocator::apply_background_thread_setting();
    offscript::load_timings::start();
    offscript::placed_data::set_default(true);
    offscript::set_tier_settle_default(50);
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("run"))
        && std::env::var("OFFSCRIPT_RUN_FAST_EXIT").as_deref() != Ok("0")
    {
        offscript::cli_process_exit::run(cli::run);
    }
    match cli::run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error:#}");
            std::process::ExitCode::FAILURE
        }
    }
}
#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
fn main() {
    panic!("the instruction trace host requires Linux x86-64")
}
