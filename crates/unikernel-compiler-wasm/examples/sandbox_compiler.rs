//! JS/TS script frontend for the restricted sandbox.
mod sandbox;

fn main() -> anyhow::Result<()> {
    offscript::target::on_compiler_thread("sandbox", |compiler| {
        sandbox::run(|input, out| {
            offscript::units::standalone::prepare_sandbox(input, compiler, out)
        })
    })
}
