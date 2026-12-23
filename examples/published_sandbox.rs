//! One trusted publisher, two private stores and one user-supplied formula.
//! cargo run --release --features sandbox-tier0 --example published_sandbox
use anyhow::Result;
use offscript::sandbox::published::{EvalLimits, PublicationKey, Runtime, Server};
use serde_json::json;
use std::time::Instant;

fn main() -> Result<()> {
    offscript::with_guest_stack(|| {
        // Build phase. Only the platform may hold this key. In production,
        // run the publisher in a separate process under OS resource limits.
        let key = PublicationKey::generate()?;
        let start = Instant::now();
        let runtime = Runtime::new()?;
        let image = runtime.precompile_with_eval(&key)?;
        println!(
            "Built shared runtime with eval ({} bytes) in {:.1?}",
            image.len(),
            start.elapsed()
        );

        // Reuse the same runtime image across apps.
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

        drop(runtime);

        // Serving phase. Create just one Server per process.
        let start = Instant::now();
        let server = Server::from_precompiled(&image, &key)?;
        drop(image);
        println!(
            "Shared runtime verified and loaded in {:.1?}",
            start.elapsed()
        );
        let start = Instant::now();
        let program = server.load(&bytes, &key)?;
        drop(bytes);
        println!("App verified and loaded in {:.1?}", start.elapsed());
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
