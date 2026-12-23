//! Dynamic JS frontend for published apps. No TypeScript compiler or arena.
mod sandbox;

fn main() -> anyhow::Result<()> {
    sandbox::run(|input, out| offscript::units::standalone::prepare_sandbox_eval(input, out))
}
