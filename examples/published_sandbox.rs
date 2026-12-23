//! Publish an app once, then run a formula in two independent accounts.
use offscript::sandbox::published::{EvalLimits, PublicationKey, Runtime, Server};
use serde_json::json;

fn main() -> anyhow::Result<()> {
    offscript::with_guest_stack(|| {
        // In production, publish in a separate, resource-limited process.
        // Keep the key private to the platform.
        let key = PublicationKey::generate()?;
        let (image, app) = {
            let runtime = Runtime::new()?;
            let image = runtime.precompile(&key)?;
            let app = runtime.publish(
                r#"
                let total = 0;
                function post(row) {
                    const cents = row.cents;
                    total += cents + eval(row.formula);
                    return total;
                }
                "#,
                &key,
            )?;
            (image, app)
        };

        // Load the shared runtime once per serving process.
        let server = Server::from_precompiled(&image, &key)?;
        drop(image);
        let program = server.load(&app, &key)?;
        drop(app);

        // The first eval loads the compiler on demand. Use .allow_eval(false)
        // for apps that should never evaluate strings as code.
        let account = || {
            program
                .sandbox()
                .eval_limits(EvalLimits {
                    per_turn: 2,
                    ..Default::default()
                })
                .build()
        };
        let mut alice = account()?;
        let mut bob = account()?;
        let row = json!({"cents": 100, "formula": "cents * 0.2"});
        println!("Alice: {}", alice.call("post", &row)?);
        println!("Alice: {}", alice.call("post", &row)?);
        println!("Bob: {}", bob.call("post", &row)?);
        Ok(())
    })
}
