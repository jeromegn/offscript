//! Reconstruct a compiler thread's view after the shared runtime is prepared.
#[path = "../bench/tier0/counters.rs"]
mod counters;
use anyhow::Result;
use ferroscript::{
    timings,
    units::{self, Variant},
};
use std::sync::{Arc, Mutex};
use std::time::Instant;

fn main() -> Result<()> {
    let phase = std::env::args().nth(1).unwrap_or_else(|| "baseline".into());
    ferroscript::target::on_compiler_thread("baseline-seed", |_| {
        units::runtime(Variant::Script, Default::default())?;
        Ok(())
    })?;
    let counters = Arc::new(Mutex::new(counters::Counters::open()?));
    let samples = Arc::new(Mutex::new(Vec::new()));
    let active = Arc::new(Mutex::new(Vec::new()));
    let (c, a, p) = (counters.clone(), active.clone(), phase.clone());
    timings::set_phase_observer(Some(Arc::new(move |name| {
        if name == p {
            c.lock().unwrap().set(true).unwrap();
            a.lock().unwrap().push(Instant::now());
        }
    })));
    let (c, a, p, s) = (counters, active, phase.clone(), samples.clone());
    timings::set_phase_completion_observer(Some(Arc::new(move |name| {
        if name == p {
            let elapsed = a.lock().unwrap().pop().unwrap().elapsed().as_secs_f64();
            c.lock().unwrap().set(false).unwrap();
            s.lock().unwrap().push(elapsed);
        }
    })));
    let result = ferroscript::target::on_compiler_thread("baseline-cold-worker", |_| {
        let (runtime, phases) = timings::capture(|| {
            timings::time("baseline", || {
                units::runtime(Variant::Script, Default::default())
            })
        });
        let runtime = runtime?;
        Ok(
            serde_json::json!({"runtime":runtime.manifest.id, "wasm_bytes":runtime.wasm.len(),
            "phases":phases.iter().map(|r|serde_json::json!({"name":r.name,"ms":r.duration_ms,"depth":r.depth})).collect::<Vec<_>>()}),
        )
    })?;
    timings::set_phase_observer(None);
    timings::set_phase_completion_observer(None);
    println!(
        "{}",
        serde_json::json!({"phase":phase,"seconds":*samples.lock().unwrap(),"result":result})
    );
    Ok(())
}
