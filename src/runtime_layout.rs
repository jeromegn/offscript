//! Bootstrap-only shared runtime layout. Count a fixed, local workload on
//! exactly the Wasm being packaged. The distribution compiler then consumes
//! those counts once, without instrumenting anything shipped to the user.
use crate::{
    JavascriptOptions,
    precompiled::{Profile, RuntimeTarget},
    units::{Variant, option_bits},
};
use anyhow::{Context, Result, ensure};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};
use wasmtime::{Engine, Module, OffscriptHotCalls, OffscriptTrainer};

mod fetch;
mod node;
mod script;

type Workload = fn(&Module, JavascriptOptions) -> Result<()>;
type FunctionCounts = Vec<(u32, u64, Vec<u32>)>;

/// Wasmtime keeps the ordinary static block order for any function in which no
/// block reached this execution count.
const HOT_BLOCK_THRESHOLD: u32 = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StatsMode {
    Off,
    Summary,
    Verbose,
}

impl StatsMode {
    fn from_env() -> Self {
        match std::env::var("OFFSCRIPT_LAYOUT_STATS").ok().as_deref() {
            None | Some("") | Some("0") => Self::Off,
            Some("verbose" | "names" | "2") => Self::Verbose,
            Some(_) => Self::Summary,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct LayoutStats {
    total_funcs: usize,
    executed_funcs: usize,
    hot_funcs: usize,
    total_blocks: usize,
    executed_blocks: usize,
    total_executions: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct OverlayMergeStats {
    base_hot_funcs: usize,
    overlay_hot_funcs: usize,
    overlaid_funcs: usize,
    overlay_only_hot_funcs: usize,
    preserved_base_hot_funcs: usize,
}

fn workload(profile: Profile, target: RuntimeTarget) -> Option<Workload> {
    if target.variant != Variant::Script {
        return None;
    }
    let bits = option_bits(target.options);
    let node = JavascriptOptions {
        node_compat: true,
        host_fetch: true,
        ..Default::default()
    };
    match profile {
        Profile::Cli if bits == option_bits(Default::default()) || bits == option_bits(node) => {
            Some(script::exercise)
        }
        Profile::Http if bits == option_bits(crate::http::guest::runtime_options()) => {
            Some(fetch::exercise)
        }
        Profile::Http if bits == option_bits(node) => Some(node::exercise),
        _ => None,
    }
}

fn is_node_http_target(profile: Profile, target: RuntimeTarget) -> bool {
    if profile != Profile::Http || target.variant != Variant::Script {
        return false;
    }
    let node = JavascriptOptions {
        node_compat: true,
        host_fetch: true,
        ..Default::default()
    };
    option_bits(target.options) == option_bits(node)
}

fn run_on_guest_thread<F>(counted: &Engine, profile: Profile, work: F) -> Result<()>
where
    F: FnOnce() -> Result<()> + Send,
{
    std::thread::scope(|scope| -> Result<()> {
        let worker = crate::host::guest_thread_builder()
            .name("offscript-training".into())
            .spawn_scoped(scope, work)?;
        // The HTTP engine uses epoch interruption. Hold its clock still
        // during a successful run so deadlines cannot skew the profile.
        if profile == Profile::Http {
            let start = Instant::now();
            while !worker.is_finished() {
                std::thread::sleep(Duration::from_millis(10));
                if start.elapsed() > Duration::from_secs(600) {
                    counted.increment_epoch();
                }
            }
        }
        worker
            .join()
            .map_err(|_| anyhow::anyhow!("runtime training panicked"))?
    })
}

fn snapshot_counts(measured: &Module) -> Result<FunctionCounts> {
    let namespace = measured.offscript_wasm_namespace();
    let counters = measured
        .offscript_block_counters()
        .context("the shared runtime has no block counters")?;
    Ok(counters
        .functions()
        .filter(|function| function.key.0 == namespace)
        .map(|function| {
            (
                function.key.1,
                function.fingerprint,
                function.counts().collect(),
            )
        })
        .collect())
}

fn summarize_counts(counts: &[(u32, u64, Vec<u32>)]) -> LayoutStats {
    let mut stats = LayoutStats {
        total_funcs: counts.len(),
        ..Default::default()
    };
    for (_, _, blocks) in counts {
        stats.total_blocks += blocks.len();
        let mut max = 0u32;
        for &count in blocks {
            if count > 0 {
                stats.executed_blocks += 1;
                stats.total_executions += u64::from(count);
                if count > max {
                    max = count;
                }
            }
        }
        if max > 0 {
            stats.executed_funcs += 1;
        }
        if max >= HOT_BLOCK_THRESHOLD {
            stats.hot_funcs += 1;
        }
    }
    stats
}

/// Merge base `node.mjs` block counts with counts accumulated after running an
/// opt-in application overlay against the same counting `Module`.
///
/// For any function whose overlay delta reached [`HOT_BLOCK_THRESHOLD`], use
/// the overlay's own counts so the application's branch ratios govern block
/// order. For functions the application left below the threshold, keep the
/// base counts so cold paths retain their trained order.
fn merge_overlay_counts(
    base: &[(u32, u64, Vec<u32>)],
    after: &[(u32, u64, Vec<u32>)],
) -> Result<(FunctionCounts, OverlayMergeStats)> {
    ensure!(
        base.len() == after.len(),
        "block counter function count changed during overlay ({} vs {})",
        base.len(),
        after.len()
    );
    let mut merged = Vec::with_capacity(base.len());
    let mut stats = OverlayMergeStats::default();
    for ((idx, fp, base_blocks), (after_idx, after_fp, after_blocks)) in
        base.iter().zip(after.iter())
    {
        ensure!(
            idx == after_idx && fp == after_fp && base_blocks.len() == after_blocks.len(),
            "block counter layout mismatch during overlay at function {idx}"
        );
        let base_hot = base_blocks.iter().any(|&c| c >= HOT_BLOCK_THRESHOLD);
        if base_hot {
            stats.base_hot_funcs += 1;
        }
        let mut delta = Vec::with_capacity(base_blocks.len());
        let mut overlay_hot = false;
        for (&a, &b) in after_blocks.iter().zip(base_blocks.iter()) {
            let d = a.saturating_sub(b);
            if d >= HOT_BLOCK_THRESHOLD {
                overlay_hot = true;
            }
            delta.push(d);
        }
        if overlay_hot {
            stats.overlay_hot_funcs += 1;
            if base_hot {
                stats.overlaid_funcs += 1;
            } else {
                stats.overlay_only_hot_funcs += 1;
            }
            merged.push((*idx, *fp, delta));
        } else if base_blocks.iter().any(|&c| c > 0) {
            if base_hot {
                stats.preserved_base_hot_funcs += 1;
            }
            merged.push((*idx, *fp, base_blocks.clone()));
        }
    }
    Ok((merged, stats))
}

fn wasm_function_names(wasm: &[u8]) -> BTreeMap<u32, String> {
    let mut imported_funcs = 0u32;
    let mut names = BTreeMap::new();
    for payload in wasmparser::Parser::new(0).parse_all(wasm) {
        let Ok(payload) = payload else {
            break;
        };
        match payload {
            wasmparser::Payload::ImportSection(reader) => {
                for import in reader.into_imports() {
                    if let Ok(import) = import
                        && matches!(
                            import.ty,
                            wasmparser::TypeRef::Func(_) | wasmparser::TypeRef::FuncExact(_)
                        )
                    {
                        imported_funcs += 1;
                    }
                }
            }
            wasmparser::Payload::CustomSection(reader) if reader.name() == "name" => {
                let section =
                    wasmparser::NameSectionReader::new(wasmparser::BinaryReader::new(reader.data(), 0));
                for subsection in section {
                    if let Ok(wasmparser::Name::Function(map)) = subsection {
                        for naming in map {
                            if let Ok(naming) = naming
                                && let Some(defined) = naming.index.checked_sub(imported_funcs)
                            {
                                names.insert(defined, naming.name.to_owned());
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    names
}

const WATCHED_RUNTIME_FUNCTIONS: &[&str] = &[
    "fs_read_compact_miss",
    "fs_compact_slot",
    "fs_collection_find",
    "fs_collection_hash",
    "fs_read_method_at",
    "fs_array_iterator_step",
    "fs_spread_array_to_arguments",
    "add",
    "fs_bit_and",
    "fs_bit_or",
    "fs_has_property_key",
    "Object_hasOwn",
    "Object_hasOwnProperty",
    "fs_proxy_get_named",
    "fs_proxy_get_with_record",
    "fs_proxy_get_trapped",
    "fs_proxy_unconstrained",
    "fs_proxy_set",
    "fs_proxy_set_with_record",
    "fs_proxy_has",
    "fs_proxy_has_with_record",
    "fs_proxy_own_keys",
    "fs_proxy_string_keys",
    "fs_call_scalar0",
    "fs_call_scalar1",
    "fs_call_scalar2",
    "fs_call_scalar3",
    "fs_node_http_open",
    "fs_node_http_end",
    "fs_node_als_get",
    "fs_node_als_enter",
    "fs_node_als_has",
    "fs_node_als_delete",
    "fs_enumerated_name",
    "fs_get_property_or_array_value_general",
];

fn log_layout_stats(
    mode: StatsMode,
    profile: Profile,
    target: RuntimeTarget,
    wasm: &[u8],
    counts: &[(u32, u64, Vec<u32>)],
    total_funcs_override: Option<usize>,
    total_blocks_override: Option<usize>,
    merge: Option<OverlayMergeStats>,
) {
    if mode == StatsMode::Off {
        return;
    }
    let stats = summarize_counts(counts);
    let total_funcs = total_funcs_override.unwrap_or(stats.total_funcs);
    let total_blocks = total_blocks_override.unwrap_or(stats.total_blocks);
    eprintln!(
        "Runtime layout stats ({profile:?} {}): {}/{} hot (>={HOT_BLOCK_THRESHOLD}), {} executed (>0), {}/{} blocks hit, {} total block executions",
        target.describe(),
        stats.hot_funcs,
        total_funcs,
        stats.executed_funcs,
        stats.executed_blocks,
        total_blocks,
        stats.total_executions,
    );
    if let Some(merge) = merge {
        eprintln!(
            "Runtime layout overlay stats: base_hot={}, overlay_hot={}, overlaid={}, overlay_only_hot={}, preserved_base_hot={}",
            merge.base_hot_funcs,
            merge.overlay_hot_funcs,
            merge.overlaid_funcs,
            merge.overlay_only_hot_funcs,
            merge.preserved_base_hot_funcs,
        );
    }
    if mode != StatsMode::Verbose {
        return;
    }
    let names = wasm_function_names(wasm);
    let known_names: std::collections::HashSet<&str> =
        names.values().map(String::as_str).collect();
    let mut by_name: BTreeMap<&str, (u32, u64, usize, usize)> = BTreeMap::new();
    let mut ranked: Vec<(u64, u32, String)> = Vec::new();
    for (idx, _, blocks) in counts {
        let mut max = 0u32;
        let mut sum = 0u64;
        let mut hit = 0usize;
        for &c in blocks {
            if c > 0 {
                hit += 1;
                sum += u64::from(c);
                if c > max {
                    max = c;
                }
            }
        }
        let name = names
            .get(idx)
            .map(String::as_str)
            .unwrap_or("<unnamed>");
        by_name.insert(name, (max, sum, hit, blocks.len()));
        if max >= HOT_BLOCK_THRESHOLD {
            ranked.push((sum, max, name.to_owned()));
        }
    }
    eprintln!("Runtime layout watched functions:");
    for &wanted in WATCHED_RUNTIME_FUNCTIONS {
        match by_name.get(wanted) {
            Some((max, sum, hit, total)) => {
                let status = if *max >= HOT_BLOCK_THRESHOLD {
                    "HOT"
                } else if *max > 0 {
                    "COLD(<32)"
                } else {
                    "ZERO"
                };
                eprintln!(
                    "  {wanted:<38} {status:<9} max={max:<8} sum={sum:<10} blocks={hit}/{total}"
                );
            }
            None if known_names.contains(wanted) => {
                eprintln!("  {wanted:<38} ZERO      max=0        sum=0");
            }
            None => eprintln!("  {wanted:<38} MISSING"),
        }
    }
    ranked.sort_unstable_by(|a, b| b.0.cmp(&a.0));
    eprintln!("Runtime layout top 15 functions by block executions:");
    for (sum, max, name) in ranked.into_iter().take(15) {
        eprintln!("  {name:<38} max={max:<8} sum={sum}");
    }
}

pub(crate) fn train_with_options(
    engine: &Engine,
    profile: Profile,
    target: RuntimeTarget,
    wasm: &[u8],
    train_options: &crate::precompiled::PrecompileTrainOptions,
) -> Result<Option<Vec<u8>>> {
    let Some(exercise) = workload(profile, target) else {
        return Ok(None);
    };
    if std::env::var("OFFSCRIPT_PRECOMPILE_LAYOUT").as_deref() == Ok("0") {
        return Ok(None);
    };
    let stats_mode = StatsMode::from_env();
    let overlay = if is_node_http_target(profile, target) {
        node::OverlayConfig::resolve(train_options)?
    } else {
        None
    };

    let mut trainer =
        OffscriptTrainer::for_precompilation(engine).map_err(|e| anyhow::anyhow!("{e:#}"))?;
    if !trainer.engine().offscript_supports_block_counters() {
        eprintln!("Runtime layout training unavailable on this target");
        return Ok(None);
    }
    trainer.assign_type_ids();
    let training = Training {
        profile,
        target,
        wasm,
        exercise,
        overlay,
        stats_mode,
    };

    // First find the calls worth inlining. That changes the graphs of the
    // functions, so count again with those calls inlined.
    let mut hot_calls = None;
    if std::env::var("OFFSCRIPT_PRECOMPILE_INLINE").as_deref() != Ok("0") {
        let mut counted = training.count(&trainer)?;
        // The application decides, if there is one.
        if let Some(app) = &counted.app_hot {
            counted.counts.retain(|(index, ..)| app.contains(index));
        }
        let counts = counted.counts;
        let mut builder = training.guided(engine, counts)?;
        builder.offscript_collect_calls();
        builder
            .compile_module_serialized()
            .map_err(|e| anyhow::anyhow!("{e:#}"))?;
        let calls = builder.offscript_take_calls();
        dbg_calls("before", wasm, &calls);
        let calls = OffscriptHotCalls::new(calls);
        trainer.inline_hot_calls(calls.clone());
        hot_calls = Some(calls);
    }

    let counted = training.count(&trainer)?;
    counted.log(&training);
    let mut builder = training.guided(engine, counted.counts)?;
    if let Some(functions) = counted.app_hot {
        builder.offscript_leading_functions(functions);
    }
    if let Some(calls) = &hot_calls {
        builder.offscript_inline_hot_calls(calls);
    }
    if std::env::var_os("DBG_CALLS").is_some() { builder.offscript_collect_calls(); }
    let native = builder
        .compile_module_serialized()
        .map_err(|e| anyhow::anyhow!("{e:#}"))?;
    dbg_calls("after", wasm, &builder.offscript_take_calls());
    let overlay = counted.merged.map_or(String::new(), |merged| {
        format!(
            " (overlay: {} app-hot, {} base-preserved)",
            merged.overlay_hot_funcs, merged.preserved_base_hot_funcs
        )
    });
    eprintln!(
        "Trained {profile:?} {} runtime layout on {} hot functions and {} inlined calls{overlay}",
        target.describe(),
        counted.hot_functions,
        hot_calls.map_or(0, |calls| calls.len()),
    );
    Ok(Some(native))
}

fn dbg_calls(tag: &str, wasm: &[u8], calls: &[(u32, u32, u64)]) {
    let Ok(path) = std::env::var("DBG_CALLS") else { return };
    use std::io::Write;
    let names = wasm_function_names(wasm);
    let mut f = std::fs::File::create(format!("{path}.{tag}")).unwrap();
    for (a, b, w) in calls {
        writeln!(f, "{w} {} {}", names.get(a).map_or("?", |s| s), names.get(b).map_or("?", |s| s)).unwrap();
    }
}

/// One runtime to train, and what to run on it.
struct Training<'a> {
    profile: Profile,
    target: RuntimeTarget,
    wasm: &'a [u8],
    exercise: Workload,
    overlay: Option<node::OverlayConfig>,
    stats_mode: StatsMode,
}

/// What a training run counted.
struct Counted {
    counts: FunctionCounts,
    merged: Option<OverlayMergeStats>,
    /// The functions whose counts are the application's.
    app_hot: Option<BTreeSet<u32>>,
    hot_functions: usize,
    functions: usize,
    blocks: usize,
}

impl Counted {
    fn log(&self, training: &Training<'_>) {
        log_layout_stats(
            training.stats_mode,
            training.profile,
            training.target,
            training.wasm,
            &self.counts,
            Some(self.functions),
            Some(self.blocks),
            self.merged,
        );
    }
}

impl Training<'_> {
    /// Compile the runtime with counters and run the workload on it.
    fn count(&self, trainer: &OffscriptTrainer) -> Result<Counted> {
        let options = self.target.options;
        let (measured, _) = trainer
            .compile(self.wasm, 0)
            .map_err(|e| anyhow::anyhow!("{e:#}"))?;
        run_on_guest_thread(trainer.engine(), self.profile, || {
            (self.exercise)(&measured, options)
        })?;
        let base = snapshot_counts(&measured)?;
        let functions = base.len();
        let blocks = base.iter().map(|(_, _, blocks)| blocks.len()).sum();
        let mut app_hot = None;
        let (counts, merged) = if let Some(overlay) = &self.overlay {
            // What starting the application added counts as part of the base:
            // its requests decide wherever they ran often enough.
            let mut base = Vec::new();
            run_on_guest_thread(trainer.engine(), self.profile, || {
                node::exercise_overlay(&measured, options, overlay, || {
                    base = snapshot_counts(&measured)?;
                    Ok(())
                })
            })?;
            let after = snapshot_counts(&measured)?;
            let (counts, merged) = merge_overlay_counts(&base, &after)?;
            app_hot = Some(
                base.iter()
                    .zip(&after)
                    .filter(|(base, after)| {
                        let mut both = base.2.iter().zip(&after.2);
                        both.any(|(&base, &after)| after.saturating_sub(base) >= HOT_BLOCK_THRESHOLD)
                    })
                    .map(|(base, _)| base.0)
                    .collect(),
            );
            (counts, Some(merged))
        } else {
            (base, None)
        };
        let hot_functions = summarize_counts(&counts).hot_funcs;
        ensure!(
            hot_functions >= 500,
            "only {hot_functions} functions ran often enough"
        );
        Ok(Counted {
            counts,
            merged,
            app_hot,
            hot_functions,
            functions,
            blocks,
        })
    }

    /// A compilation for `engine` that `counts` guide.
    fn guided<'e>(
        &'e self,
        engine: &'e Engine,
        counts: FunctionCounts,
    ) -> Result<wasmtime::CodeBuilder<'e>> {
        let mut builder = wasmtime::CodeBuilder::new(engine);
        builder
            .wasm_binary(self.wasm, None)
            .and_then(|builder| builder.offscript_seed_layout(counts))
            .map_err(|e| anyhow::anyhow!("{e:#}"))?;
        builder.offscript_guide_codegen();
        builder.offscript_assign_type_ids(true);
        Ok(builder)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_four_release_variants_train() {
        for (spec, cli, http) in [
            ("script", true, false),
            ("script+host_fetch+node_compat", true, true),
            ("http", false, true),
            ("script+host_fetch", false, false),
            ("browser", false, false),
            ("test262", false, false),
        ] {
            let target = RuntimeTarget::parse(spec).unwrap();
            assert_eq!(workload(Profile::Cli, target).is_some(), cli, "{spec}");
            assert_eq!(workload(Profile::Http, target).is_some(), http, "{spec}");
            assert!(workload(Profile::Default, target).is_none());
            assert!(workload(Profile::Browser, target).is_none());
        }
    }

    #[test]
    fn merge_overlay_prefers_hot_app_counts_and_preserves_cold_base() {
        let base = vec![
            // Hot in both: overlay delta (0, 64) should replace base (100, 10)
            (0, 0x11, vec![100, 10]),
            // Hot in base only: overlay delta (5, 2) < 32, preserve base (80, 4)
            (1, 0x22, vec![80, 4]),
            // Cold in base, hot in overlay: delta (40, 0) >= 32, take overlay
            (2, 0x33, vec![2, 0]),
            // Never ran in either: omitted
            (3, 0x44, vec![0, 0]),
        ];
        let after = vec![
            (0, 0x11, vec![100, 74]),
            (1, 0x22, vec![85, 6]),
            (2, 0x33, vec![42, 0]),
            (3, 0x44, vec![0, 0]),
        ];
        let (merged, stats) = merge_overlay_counts(&base, &after).unwrap();
        assert_eq!(
            merged,
            vec![
                (0, 0x11, vec![0, 64]),
                (1, 0x22, vec![80, 4]),
                (2, 0x33, vec![40, 0]),
            ]
        );
        assert_eq!(stats.base_hot_funcs, 2);
        assert_eq!(stats.overlay_hot_funcs, 2);
        assert_eq!(stats.overlaid_funcs, 1);
        assert_eq!(stats.overlay_only_hot_funcs, 1);
        assert_eq!(stats.preserved_base_hot_funcs, 1);
    }

    #[test]
    fn overlay_path_parser_handles_paths_and_methods() {
        let steps = node::parse_overlay_paths("/, /api/greet?name=Robin , POST /api/echo").unwrap();
        assert_eq!(steps.len(), 3);
        assert_eq!((steps[0].method.as_str(), steps[0].path.as_str()), ("GET", "/"));
        assert_eq!(
            (steps[1].method.as_str(), steps[1].path.as_str()),
            ("GET", "/api/greet?name=Robin")
        );
        assert_eq!(
            (steps[2].method.as_str(), steps[2].path.as_str()),
            ("POST", "/api/echo")
        );
        assert!(node::parse_overlay_paths("").is_err());
        assert!(node::parse_overlay_paths("no-leading-slash").is_err());

        let resolved = node::OverlayConfig::resolve(&crate::precompiled::PrecompileTrainOptions {
            node_entry: Some(std::path::PathBuf::from("server.mjs")),
            paths: Some("/, POST /api/items".into()),
            headers: Some("x-env:prod, accept-language:en".into()),
            rounds: Some(12),
        })
        .unwrap()
        .unwrap();
        assert_eq!(resolved.entry, std::path::PathBuf::from("server.mjs"));
        assert_eq!(resolved.steps.len(), 2);
        assert_eq!(resolved.headers.get("x-env").map(String::as_str), Some("prod"));
        assert_eq!(resolved.rounds, 12);
    }

    #[test]
    fn counting_module_accumulates_across_stores_and_seeds_merged_layout() {
        let wasm = wat::parse_str(
            r#"(module
                (func (export "base_only") (param i32) (result i32)
                    local.get 0 if (result i32) i32.const 10 else i32.const 20 end)
                (func (export "shared") (param i32) (result i32)
                    local.get 0 if (result i32) i32.const 1 else i32.const 2 end))"#,
        )
        .unwrap();
        let engine = Engine::new(&crate::runtime_config()).unwrap();
        let trainer = OffscriptTrainer::for_precompilation(&engine).unwrap();
        if !trainer.engine().offscript_supports_block_counters() {
            return;
        }
        let (measured, _) = trainer.compile(&wasm, 0).unwrap();
        // Base pass in Store 1: base_only runs 40x, shared takes branch 1 60x.
        {
            let mut store = wasmtime::Store::new(trainer.engine(), ());
            let inst = wasmtime::Instance::new(&mut store, &measured, &[]).unwrap();
            let base_only = inst
                .get_typed_func::<i32, i32>(&mut store, "base_only")
                .unwrap();
            let shared = inst
                .get_typed_func::<i32, i32>(&mut store, "shared")
                .unwrap();
            for _ in 0..40 {
                assert_eq!(base_only.call(&mut store, 1).unwrap(), 10);
            }
            for _ in 0..60 {
                assert_eq!(shared.call(&mut store, 1).unwrap(), 1);
            }
        }
        let base = snapshot_counts(&measured).unwrap();
        // Overlay pass in Store 2 on the same Module: shared takes branch 0 40x; base_only stays cold.
        {
            let mut store = wasmtime::Store::new(trainer.engine(), ());
            let inst = wasmtime::Instance::new(&mut store, &measured, &[]).unwrap();
            let shared = inst
                .get_typed_func::<i32, i32>(&mut store, "shared")
                .unwrap();
            for _ in 0..40 {
                assert_eq!(shared.call(&mut store, 0).unwrap(), 2);
            }
        }
        let after = snapshot_counts(&measured).unwrap();
        let (merged, stats) = merge_overlay_counts(&base, &after).unwrap();
        assert_eq!(stats.base_hot_funcs, 2);
        assert_eq!(stats.overlay_hot_funcs, 1);
        assert_eq!(stats.overlaid_funcs, 1);
        assert_eq!(stats.preserved_base_hot_funcs, 1);
        assert_eq!(merged.len(), 2);

        let mut builder = wasmtime::CodeBuilder::new(&engine);
        builder
            .wasm_binary(&wasm, None)
            .unwrap()
            .offscript_seed_layout(merged)
            .unwrap();
        let serialized = builder.compile_module_serialized().unwrap();
        // SAFETY: freshly compiled for `engine` above.
        let module = unsafe { Module::deserialize(&engine, &serialized) }.unwrap();
        assert!(module.offscript_block_counters().is_none());
        let mut store = wasmtime::Store::new(&engine, ());
        let inst = wasmtime::Instance::new(&mut store, &module, &[]).unwrap();
        assert_eq!(
            inst.get_typed_func::<i32, i32>(&mut store, "base_only")
                .unwrap()
                .call(&mut store, 1)
                .unwrap(),
            10
        );
        assert_eq!(
            inst.get_typed_func::<i32, i32>(&mut store, "shared")
                .unwrap()
                .call(&mut store, 0)
                .unwrap(),
            2
        );
    }
}
