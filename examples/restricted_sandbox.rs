//! Limit the cost of both compiling a rule and running it.
use offscript::sandbox::restricted::{CompileLimits, ExecutionLimits, Runtime};
use serde_json::json;
use std::time::Duration;

fn main() -> anyhow::Result<()> {
    offscript::with_guest_stack(|| {
        let runtime = Runtime::new()?;
        let rule = runtime.compile_typescript_with_limits(
            "function discount(cents: number) { return cents >= 5000 ? 500 : 0; }",
            &CompileLimits {
                source_bytes: 16 * 1024,
                ..Default::default()
            },
        )?;
        let mut sandbox = rule
            .sandbox()
            .limits(ExecutionLimits {
                timeout: Duration::from_millis(250),
                console_bytes: 0,
                ..Default::default()
            })
            .build()?;

        println!("{}", sandbox.call("discount", &json!(6000))?);
        Ok(())
    })
}
