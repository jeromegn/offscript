//! Share one compiled TypeScript program across many independent stores.
//! Rerun every sandbox after the rest have changed their own globals.
use anyhow::{Result, ensure};
use offscript::sandbox::Runtime;
use serde_json::json;
use std::time::Instant;

fn rss(phase: &str) {
    if let Ok(status) = std::fs::read_to_string("/proc/self/status")
        && let Some(line) = status.lines().find(|s| s.starts_with("VmRSS:"))
    {
        println!("{phase} {line}");
    }
}

fn main() -> Result<()> {
    offscript::with_guest_stack(|| {
        let count: usize = std::env::args()
            .nth(1)
            .unwrap_or_else(|| "100".into())
            .parse()?;
        ensure!((1..=10000).contains(&count), "choose 1 to 10000 sandboxes");
        let start = Instant::now();
        let runtime = Runtime::new()?;
        let program = runtime.compile_typescript(
            r#"
            let owner = -1;
            let balance = 0;
            function apply(row: {account: number, delta: number}) {
                if (owner < 0) owner = row.account;
                if (owner !== row.account) throw new Error("mixed accounts");
                balance += row.delta;
                return balance;
            }
        "#,
        )?;
        println!("Prepared shared code in {:.1?}", start.elapsed());
        rss("Shared code");
        let start = Instant::now();
        let mut accounts = Vec::with_capacity(count);
        for i in 0..count {
            let mut s = program.sandbox().build()?;
            let result = s.call("apply", &json!({"account":i,"delta":i}))?;
            ensure!(result == i, "incorrect first balance for account {i}");
            accounts.push(s);
            if i == 0 {
                rss("First account");
            }
        }
        println!(
            "Initialized {count} accounts and applied first updates in {:.1?}",
            start.elapsed()
        );
        drop(program);
        drop(runtime);
        let start = Instant::now();
        for turn in 1..=10 {
            for (i, s) in accounts.iter_mut().enumerate().rev() {
                let actual = s.call("apply", &json!({"account":i,"delta":turn}))?;
                ensure!(
                    actual == i + turn * (turn + 1) / 2,
                    "account {i} failed on turn {turn}"
                );
            }
        }
        println!(
            "Verified {} further updates in {:.1?}",
            count * 10,
            start.elapsed()
        );
        rss("All accounts");
        drop(accounts);
        rss("After drop");
        Ok(())
    })
}
