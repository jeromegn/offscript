mod cli;
#[path = "cli/allocator.rs"]
mod native_allocator;

fn main() -> std::process::ExitCode {
    #[cfg(all(feature = "jemalloc", target_os = "linux"))]
    offscript_preparation_buffer::prefer_native_tables();
    native_allocator::release_loader_metadata();
    native_allocator::apply_background_thread_setting();
    offscript::load_timings::start();
    // Cached scripts' data is mapped from the private cache copy-on-write
    // (OFFSCRIPT_MAP_PLACED_DATA=0 turns it off; docs/startup-faults.md).
    offscript::placed_data::set_default(true);
    // A run that ends with tier-up compiles in flight waits up to 50 ms for
    // them, so the next run finds them cached (OFFSCRIPT_TIER_SETTLE_MS=0
    // turns it off; docs/tier-up-batching.md).
    offscript::set_tier_settle_default(50);
    // The guest runs on the thread that calls the CLI; the main thread's stack
    // is whatever `ulimit -s` says, so give it a thread of its own that has
    // the stack Wasmtime's limit assumes (docs/stack-overflow.md).
    let result = offscript::with_guest_stack(|| {
        offscript::load_timings::mark("guest entered");
        // A standalone executable (`compile --standalone`) runs its bundled
        // program; an ordinary one only reads its own last 48 bytes here.
        if let Some(bundle) = offscript::standalone::detect_current_exe() {
            let bundle = bundle?;
            if bundle.runtime() == offscript::standalone::Runtime::Script
                && std::env::var("OFFSCRIPT_RUN_FAST_EXIT").as_deref() != Ok("0") {
                offscript::cli_process_exit::run(move || bundle.run());
            }
            return bundle.run();
        }
        // Only this explicit non-returning CLI boundary enables retained
        // Stores. Setting the environment in a library process does nothing.
        if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("run"))
            && std::env::var("OFFSCRIPT_RUN_FAST_EXIT").as_deref() != Ok("0") {
            offscript::cli_process_exit::run(cli::run);
        }
        let result = cli::run();
        offscript::load_timings::mark("command complete");
        result
    });
    offscript::load_timings::mark("guest joined");
    match result {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error:#}");
            std::process::ExitCode::FAILURE
        }
    }
}
