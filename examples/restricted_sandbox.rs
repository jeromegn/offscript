//! Meter both checking and execution. Give each customer an independent
//! running balance. Run with --features sandbox-tier0 --example restricted_sandbox.
use anyhow::{Result, ensure};
use offscript::sandbox::restricted::{Capacity, CompileLimits, ExecutionLimits, Runtime};
use serde_json::json;
use std::time::{Duration, Instant};

fn rss(phase: &str) {
    if let Ok(status) = std::fs::read_to_string("/proc/self/status")
        && let Some(line) = status.lines().find(|s| s.starts_with("VmRSS:"))
    {
        println!("{phase} {line}");
    }
}

fn main() -> Result<()> {
    offscript::with_guest_stack(|| {
        let count = std::env::args()
            .nth(1)
            .unwrap_or_else(|| "2".into())
            .parse::<usize>()?;
        ensure!((1..=1024).contains(&count), "choose 1 to 1024 sandboxes");
        let start = Instant::now();
        let runtime = Runtime::with_capacity(Capacity {
            sandboxes: count,
            ..Default::default()
        })?;
        println!(
            "Shared compiler and interpreter ready in {:.1?}",
            start.elapsed()
        );
        rss("Shared runtime");
        // This executable owns its startup boundary. The SDK never purges
        // other threads' unused allocator pages on behalf of a caller.
        if offscript::native_allocator::release_system_unused_memory() {
            rss("After returning unused glibc pages");
        }
        let start = Instant::now();
        let program = runtime.compile_typescript_with_limits(
            r#"
            let balance = 0;
            function post(row: { cents: number }) {
                balance += row.cents;
                return balance;
            }
        "#,
            &CompileLimits {
                source_bytes: 16 << 10,
                ..Default::default()
            },
        )?;
        println!("Checked and compiled TypeScript in {:.1?}", start.elapsed());

        let start = Instant::now();
        let mut accounts = Vec::with_capacity(count);
        for i in 0..count {
            let mut sandbox = program
                .sandbox()
                .limits(ExecutionLimits {
                    timeout: Duration::from_millis(250),
                    console_bytes: 0,
                    ..Default::default()
                })
                .build()?;
            ensure!(sandbox.call("post", &json!({"cents": i}))? == i);
            accounts.push(sandbox);
        }
        println!(
            "Initialized {count} accounts and posted first entries in {:.1?}",
            start.elapsed()
        );
        let start = Instant::now();
        let row = json!({"cents": 1});
        for n in 1..=10 {
            for (i, sandbox) in accounts.iter_mut().enumerate().rev() {
                ensure!(sandbox.call("post", &row)? == i + n);
            }
        }
        let first = &accounts[0];
        println!(
            "Verified {} more entries in {:.1?}",
            10 * count,
            start.elapsed()
        );
        println!(
            "First store reserves {} bytes of guest memory. Last call used {} fuel and {} host units.",
            first.memory_bytes(),
            first.fuel_consumed().unwrap(),
            first.host_bytes()
        );
        rss("All accounts");
        drop(accounts);
        rss("After drop");
        Ok(())
    })
}
