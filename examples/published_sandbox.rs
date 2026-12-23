//! One trusted publisher, two private stores and one user-supplied formula.
//! cargo run --release --features sandbox-tier0 --example published_sandbox
use anyhow::Result;
use offscript::sandbox::published::{EvalLimits, PublicationKey, Runtime};
use serde_json::json;
use std::time::Instant;

fn main() -> Result<()> {
    offscript::with_guest_stack(|| {
        let start = Instant::now();
        let runtime = Runtime::new()?;
        println!("Shared runtime ready in {:.1?}", start.elapsed());

        // Build phase. Only the platform may hold this key. In production
        // run the publisher under its own OS resource limits.
        let key = PublicationKey::generate()?;
        let start = Instant::now();
        let bytes = runtime.publish(
            r#"
            let total = 0;
            function post(row) {
                const cents = row.cents;
                const adjustment = eval(row.formula);
                total += cents + adjustment;
                return total;
            }
        "#,
            &key,
        )?;
        println!("Published {} bytes in {:.1?}", bytes.len(), start.elapsed());

        // Serving phase. Prewarm the optional compiler once for the host.
        let start = Instant::now();
        runtime.prepare_eval()?;
        println!("Eval frontend ready in {:.1?}", start.elapsed());
        let start = Instant::now();
        let program = runtime.load(&bytes, &key)?;
        drop(bytes);
        println!("Verified and loaded in {:.1?}", start.elapsed());
        let build = || {
            program
                .sandbox()
                .allow_eval(true)
                .eval_limits(EvalLimits {
                    per_turn: 2,
                    ..Default::default()
                })
                .build()
        };
        let mut alice = build()?;
        let mut bob = build()?;
        let row = json!({"cents": 100, "formula": "cents * 0.2"});
        println!("{}", alice.call("post", &row)?);
        for account in [&mut alice, &mut bob] {
            println!("{}", account.call("post", &row)?);
        }
        Ok(())
    })
}
