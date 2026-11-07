mod cli;
#[path = "cli/allocator.rs"]
mod native_allocator;

fn main() -> std::process::ExitCode {
    #[cfg(all(feature = "jemalloc", target_os = "linux"))]
    ferroscript_preparation_buffer::prefer_native_tables();
    native_allocator::release_loader_metadata();
    // The guest runs on the thread that calls the CLI; the main thread's stack
    // is whatever `ulimit -s` says, so give it a thread of its own that has
    // the stack Wasmtime's limit assumes (docs/stack-overflow.md).
    match ferroscript::with_guest_stack(cli::run) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error:#}");
            std::process::ExitCode::FAILURE
        }
    }
}
