//! Stateful validation is separate from timing and bounded by fuel per step.
use crate::{Artifact, host};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct StateSnapshot {
    pub frame: usize,
    /// Exact IEEE-754 bits, encoded as hex for lossless JS/JSON transport.
    pub values: Vec<String>,
}

pub fn capture_state(
    artifact: &Artifact,
    frames: &[usize],
    values: usize,
) -> Result<Vec<StateSnapshot>> {
    ensure!(
        frames.windows(2).all(|p| p[0] < p[1]),
        "snapshot frames must increase"
    );
    capture_inner(artifact, frames, values).map_err(|error| anyhow::anyhow!("{error:#}"))
}

fn capture_inner(
    artifact: &Artifact,
    frames: &[usize],
    values: usize,
) -> wasmtime::Result<Vec<StateSnapshot>> {
    let engine = host::engine(true)?;
    let module = wasmtime::Module::new(&engine, &artifact.wasm)?;
    let (mut store, instance) = host::initialize(&engine, &module, true)?;
    let step = instance.get_typed_func::<f64, f64>(&mut store, "ferroscript.benchmark")?;
    let inspect = instance.get_typed_func::<f64, f64>(&mut store, "ferroscript.inspect")?;
    let mut current = 0;
    let mut snapshots = Vec::new();
    for &frame in frames {
        while current < frame {
            store.set_fuel(host::FUEL_LIMIT)?;
            let result = step.call(&mut store, 0.0)?;
            current += 1;
            wasmtime::ensure!(
                result == 0.0,
                "state validation failed at frame {current}: {result}"
            );
        }
        store.set_fuel(host::FUEL_LIMIT)?;
        let mut bits = Vec::with_capacity(values);
        for index in 0..values {
            let value = inspect.call(&mut store, index as f64)?;
            bits.push(format!("{:016x}", value.to_bits()));
        }
        snapshots.push(StateSnapshot {
            frame,
            values: bits,
        });
    }
    wasmtime::ensure!(
        store.data().stdout.is_empty(),
        "stateful workload must not print"
    );
    Ok(snapshots)
}
