//! Pool the block counters of workers that each loaded the same counted unit.
//! Every load has its own counters, so a unit that is hot across the process
//! can look cold in each worker.
use wasmtime::{FunctionBlockCounters, Module};

/// Defined function index, graph fingerprint and counters in slot order, as
/// `CodeBuilder::offscript_seed_layout` takes them.
type Feedback = Vec<(u32, u64, Vec<u32>)>;

#[derive(Debug, PartialEq)]
pub(super) struct Snapshot {
    pub(super) functions: Feedback,
    pub(super) hot: bool,
}

/// Estimated budget for the rows and counters sent to Wasmtime. Only one
/// layout is prepared at a time in the process.
const BYTES: usize = 4 * 1024 * 1024;
/// Charged per function: its row, with room for the list to grow by copying,
/// and an allocation header.
const ROW: usize = 3 * size_of::<(u32, u64, Vec<u32>)>() + 16;

/// Sum the counters of `before` and its `peers`, which must be other loads of
/// the same Wasm. Functions that never ran are left out. A peer whose counters
/// do not describe exactly the same functions and graphs is ignored.
///
/// None if no peer is left, or if the counts would take too much memory. The
/// counters themselves do not change; other threads may still be running them.
pub(super) fn pooled<'a>(
    before: &Module,
    peers: impl ExactSizeIterator<Item = &'a Module>,
) -> Option<Snapshot> {
    pooled_within(before, peers, BYTES)
}

fn pooled_within<'a>(
    before: &Module,
    peers: impl ExactSizeIterator<Item = &'a Module>,
    limit: usize,
) -> Option<Snapshot> {
    if peers.len() == 0 {
        return None;
    }
    // Decide from the index alone, before allocating or reading a counter.
    let bytes = functions(before)?.fold(0usize, |bytes, function| {
        bytes
            .saturating_add(ROW)
            .saturating_add(function.counts().len().saturating_mul(size_of::<u32>()))
    });
    if bytes > limit {
        return None;
    }
    let mut matching = Vec::new();
    for peer in peers {
        if peer.offscript_wasm_namespace() == before.offscript_wasm_namespace()
            && let Some(theirs) = functions(peer)
            && theirs.map(shape).eq(functions(before)?.map(shape))
        {
            matching.push(functions(peer)?);
        }
    }
    if matching.is_empty() {
        return None;
    }

    let trace = super::verbose();
    let mut local_hot = false;
    let mut hot = false;
    let mut feedback = Vec::new();
    // Reuse scratch for idle functions. Hand each active function's buffer
    // directly to the compiler without copying its counts a second time.
    let mut sum = Vec::new();
    for function in functions(before)? {
        sum.clear();
        sum.reserve_exact(function.counts().len());
        sum.extend(function.counts());
        // Use exactly the local values included in the sum. The worker
        // may still be running the code while we prepare its layout.
        if trace && !local_hot {
            local_hot = sum.iter().any(|&count| count >= super::HOT);
        }
        for peer in &mut matching {
            // The shapes are equal, so every peer has this function next.
            add(&mut sum, peer.next()?.counts());
        }
        if sum.iter().any(|&count| count != 0) {
            hot = hot || sum.iter().any(|&count| count >= super::HOT);
            feedback.push((
                function.key.1,
                function.fingerprint,
                std::mem::take(&mut sum),
            ));
        }
    }
    if trace {
        eprintln!(
            "offscript-tier-pool: {}",
            serde_json::json!({
                "peers": matching.len(), "hot": hot, "local_hot": local_hot,
            })
        );
    }
    Some(Snapshot {
        functions: feedback,
        hot,
    })
}

/// The module's own Wasm functions, without trampolines, in code order.
fn functions(module: &Module) -> Option<impl Iterator<Item = FunctionBlockCounters<'_>>> {
    let namespace = module.offscript_wasm_namespace();
    Some(
        module
            .offscript_block_counters()?
            .functions()
            .filter(move |function| function.key.0 == namespace),
    )
}

/// What must be equal for two functions' counters to mean the same blocks.
fn shape(function: FunctionBlockCounters<'_>) -> (u32, u64, usize) {
    (
        function.key.1,
        function.fingerprint,
        function.counts().len(),
    )
}

fn add(sum: &mut [u32], counts: impl Iterator<Item = u32>) {
    for (sum, count) in sum.iter_mut().zip(counts) {
        *sum = sum.saturating_add(count);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use wasmtime::{CodeBuilder, Engine, Instance, Store};

    /// Function 0 never runs. Function 1 is `run`.
    const UNIT: &str = r#"(module
        (func (export "cold") (param i32) (result i32)
            local.get 0 if (result i32) i32.const 3 else i32.const 4 end)
        (func (export "run") (param i32) (result i32)
            local.get 0 if (result i32) i32.const 1 else i32.const 2 end))"#;
    /// The same functions, but `run` has another graph.
    const LOOPS: &str = r#"(module
        (func (export "cold") (param i32) (result i32)
            local.get 0 if (result i32) i32.const 3 else i32.const 4 end)
        (func (export "run") (param i32) (result i32)
            (loop $next
                (br_if $next (local.tee 0 (i32.sub (local.get 0) (i32.const 1)))))
            local.get 0))"#;
    /// `UNIT` and one more function.
    const LONGER: &str = r#"(module
        (func (export "cold") (param i32) (result i32)
            local.get 0 if (result i32) i32.const 3 else i32.const 4 end)
        (func (export "run") (param i32) (result i32)
            local.get 0 if (result i32) i32.const 1 else i32.const 2 end)
        (func (export "more") (param i32) (result i32)
            local.get 0 if (result i32) i32.const 5 else i32.const 6 end))"#;

    struct Fixture {
        engine: Engine,
        counting: Engine,
    }

    impl Fixture {
        /// None on targets without block counters.
        fn new() -> Option<Self> {
            let mut config = crate::runtime_config();
            config.offscript_accept_block_counters(true);
            let engine = Engine::new(&config).unwrap();
            if !engine.offscript_supports_block_counters() {
                return None;
            }
            // SAFETY: a compiler setting; loading checks the artifact's settings.
            unsafe { config.cranelift_flag_enable("enable_block_counters") };
            let counting = Engine::new(&config).unwrap();
            Some(Self { engine, counting })
        }

        /// Independent loads of one artifact, as separate workers make them.
        fn load<const N: usize>(&self, wat: &str) -> [Module; N] {
            let wasm = wat::parse_str(wat).unwrap();
            let native = self.counting.precompile_module(&wasm).unwrap();
            // SAFETY: these are the bytes just compiled.
            std::array::from_fn(|_| unsafe { Module::deserialize(&self.engine, &native) }.unwrap())
        }

        fn run(&self, module: &Module, argument: i32, times: u32) -> i32 {
            let mut store = Store::new(&self.engine, ());
            let instance = Instance::new(&mut store, module, &[]).unwrap();
            let run = instance
                .get_typed_func::<i32, i32>(&mut store, "run")
                .unwrap();
            let mut result = 0;
            for _ in 0..times {
                result = run.call(&mut store, argument).unwrap();
            }
            result
        }
    }

    fn counts(module: &Module) -> Feedback {
        functions(module)
            .unwrap()
            .map(|function| {
                (
                    function.key.1,
                    function.fingerprint,
                    function.counts().collect(),
                )
            })
            .collect()
    }

    #[test]
    fn sums_independent_workers_and_leaves_their_counters() {
        let Some(fixture) = Fixture::new() else {
            return;
        };
        let modules: [Module; 3] = fixture.load(UNIT);
        // Different workers take different sides of the branch.
        fixture.run(&modules[0], 1, 300);
        fixture.run(&modules[1], 1, 300);
        fixture.run(&modules[2], 0, 40);
        let live = modules.each_ref().map(counts);

        let snapshot = pooled(&modules[0], modules[1..].iter()).unwrap();
        assert!(snapshot.hot);
        let feedback = snapshot.functions;
        assert_eq!(feedback.len(), 1, "the function that never ran is left out");
        let (index, fingerprint, sum) = &feedback[0];
        let run = live.each_ref().map(|counts| {
            counts
                .iter()
                .find(|(index, ..)| *index == 1)
                .expect("run has counters")
        });
        assert_eq!((*index, *fingerprint), (1, run[0].1));
        let expected: Vec<u32> = (0..run[0].2.len())
            .map(|slot| run.iter().map(|(.., counts)| counts[slot]).sum())
            .collect();
        assert_eq!(*sum, expected);
        // No worker reached 512 by itself, but together they did.
        assert!(run.iter().all(|(.., c)| c.iter().all(|&n| n < 512)));
        assert!(sum.iter().any(|&count| count >= 512));
        assert_eq!(modules.each_ref().map(counts), live);

        // The compiler takes the result, and the code still does the same.
        let wasm = wat::parse_str(UNIT).unwrap();
        let mut builder = CodeBuilder::new(&fixture.engine);
        builder.wasm_binary(&wasm[..], None).unwrap();
        builder.offscript_seed_layout(feedback).unwrap();
        let laid_out = builder.compile_module().unwrap();
        assert!(laid_out.offscript_block_counters().is_none());
        assert_eq!(fixture.run(&laid_out, 1, 1), 1);
        assert_eq!(fixture.run(&laid_out, 0, 1), 2);
    }

    #[test]
    fn ignores_peers_with_other_functions_or_graphs() {
        let Some(fixture) = Fixture::new() else {
            return;
        };
        let [before, peer] = fixture.load(UNIT);
        let [loops] = fixture.load(LOOPS);
        let [longer] = fixture.load(LONGER);
        let plain = Module::new(&fixture.engine, UNIT).unwrap();
        for module in [&before, &peer, &loops, &longer] {
            fixture.run(module, 1, 50);
        }
        assert!(pooled(&before, std::iter::empty()).is_none());
        for other in [&loops, &longer, &plain] {
            assert!(pooled(&before, std::iter::once(other)).is_none());
            assert!(pooled(other, std::iter::once(&before)).is_none());
        }
        // They do not spoil a peer that matches, nor add to its counts.
        let expected = pooled(&before, std::iter::once(&peer)).unwrap();
        assert!(!expected.functions.is_empty());
        assert!(!expected.hot);
        assert_eq!(
            pooled(&before, [loops, peer, longer, plain].iter()).unwrap(),
            expected
        );
    }

    #[test]
    fn idle_workers_pool_to_nothing_and_large_units_are_refused() {
        let Some(fixture) = Fixture::new() else {
            return;
        };
        let modules: [Module; 2] = fixture.load(UNIT);
        assert_eq!(
            pooled(&modules[0], modules[1..].iter()),
            Some(Snapshot {
                functions: vec![],
                hot: false
            })
        );
        let needed: usize = counts(&modules[0])
            .iter()
            .map(|(.., counts)| ROW + size_of_val(&counts[..]))
            .sum();
        assert!(pooled_within(&modules[0], modules[1..].iter(), needed).is_some());
        assert!(pooled_within(&modules[0], modules[1..].iter(), needed - 1).is_none());
    }

    #[test]
    fn sums_saturate() {
        let mut sum = [u32::MAX - 1, 5, 0];
        add(&mut sum, [7, 6, 0].into_iter());
        assert_eq!(sum, [u32::MAX, 11, 0]);
    }
}
