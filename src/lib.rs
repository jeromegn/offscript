//! Offscript: an ahead-of-time compiler and embeddable runtime that turns
//! TypeScript and JavaScript into WebAssembly (Wasm GC + exception handling)
//! and runs it on Wasmtime, with strict static checks for natively lowered
//! TypeScript and a JAWSM-derived dynamic runtime for everything else.
//!
//! Supported hosts: Linux (x86_64, aarch64) and macOS (aarch64).

// `wasm32` builds only the compiler, for the self-hosted unikernel compiler
// (crates/unikernel-compiler-wasm).
#[cfg(not(any(unix, target_arch = "wasm32")))]
compile_error!(
    "Offscript currently supports Linux (x86_64, aarch64) and macOS (aarch64). \
     Windows support is coming soon."
);

/// The exact (forked) Wasmtime this crate builds against. Embedders configure
/// engines, stores and linkers through this re-export so their types always
/// match Offscript's.
pub use wasmtime;

macro_rules! export_key {
    ($name:expr) => {
        const { wasmtime::ExportKey::new($name) }
    };
}

mod addition_pairs;
#[cfg_attr(not(feature = "http"), allow(dead_code))]
mod affinity;
mod allocator;
#[cfg(test)]
mod array_storage;
mod arrays;
mod backend;
mod oxc_native;
mod oxc_module;
#[doc(hidden)]
pub mod browser;
mod benchmark;
mod binding_report;
mod bindings;
mod instruction_facts;
mod intrinsics;
mod function_pipeline;
mod environments;
mod bounds;
mod buffers;
mod call_arguments;
mod call_adapters;
mod call_protocol;
mod call_feedback;
mod spec_inline;
mod js_scalar;
#[cfg(test)]
mod instanceof_tests;
mod construction;
mod collections;
mod equality;
#[cfg(test)]
mod compact_properties;
#[doc(hidden)]
pub mod conformance;
mod constant_numbers;
mod constant_strings;
mod string_builders;
mod string_fusion;
mod deno;
mod dynamic;
pub mod module_bundle;
mod ecmascript;
pub mod embedding;
#[cfg(not(target_arch = "wasm32"))]
pub mod sandbox;
mod element_reads;
mod object_cse;
mod empty_arguments;
mod branch_hints;
mod encode;
mod exceptions;
mod feature_use;
mod frontend;
#[doc(hidden)]
pub use frontend::library_cache::LibraryCache;
mod function_probe;
mod function_splitting;
mod local_slots;
mod loop_invariants;
mod unit_addresses;
mod function_tables;
#[cfg(test)]
mod gc_fast_paths_tests;
mod host;
mod source_identity;
mod speculative;
pub use source_identity::{SourceDigestAlgorithm, SourceIdentity};
#[doc(hidden)]
pub mod cli_process_exit;
/// For a command-line process: wait up to `ms` at the end of a page for
/// tier-up compiles already running, so they are stored for the next run
/// (docs/tier-up-batching.md). Embedders call
/// `embedding::settle_tier_up_compiles` when it suits them instead.
#[doc(hidden)]
pub fn set_tier_settle_default(ms: u64) { host::set_tier_settle_default(ms) }
mod intl;
mod intl_partition;
#[cfg(feature = "http")]
pub mod http;
mod hybrid;
mod ir;
mod javascript;
mod global_records;
mod guard_stats;
mod late_cleanup;
mod class_self;
#[doc(hidden)]
pub mod lazy;
#[doc(hidden)]
pub mod placed_data;
#[doc(hidden)]
pub mod tier0;
#[doc(hidden)]
pub mod tier2;
#[doc(hidden)]
pub mod layout;
mod lexical_locals;
mod external_buffers;
mod linear_buffers;
#[doc(hidden)]
pub mod load_timings;
mod lookups;
mod module_sites;
mod symbol_flags;
mod lower;
mod native_runtime;
pub mod modules;
mod musl_math;
mod musl_math_tables;
#[doc(hidden)]
pub mod native_allocator;
mod native_ops;
mod numeric_helpers;
mod numeric_arguments;
mod numeric_locals;
pub mod node_compat;
pub use node_compat::{NODE_COMPAT_DTS, node_compat_dts};
mod numeric_returns;
mod wide_calls;
mod parallel;
pub(crate) mod param_feedback;
mod early_errors;
mod preparation_memory;
mod function_catalog;
mod quickjs;
mod realms;
mod engines;
mod regex_engine;
#[doc(hidden)]
pub mod repl;
mod scalar;
#[doc(hidden)]
pub mod script_sources;
mod stack_traces;
mod scope_storage;
mod shapes;
mod shared_memory;
mod test262_agents;
#[doc(hidden)]
pub mod timings;
mod stateful;
mod string_lengths;
mod syntax_support;
#[doc(hidden)]
pub mod target;
mod temporal;
mod type_hints;
mod typed_calls;
#[cfg(all(feature = "test262-cache", target_os = "linux"))]
mod test262_cache;
mod runtime_entries;
#[cfg(unix)]
mod runtime_cache;
/// Off Unix there is no runtime cache (`units::FileStore` is its stand-in).
#[cfg(not(unix))]
mod runtime_cache {
    pub(crate) use crate::units::FileStore;
    pub(crate) const UNIT_BYTES: u64 = 512 << 20;
    pub(crate) enum StoredBytes {}
    impl StoredBytes {
        pub(crate) fn map(&self) -> Option<Box<[u8]>> {
            match *self {}
        }
    }
}
mod cache_dir;
mod cache_mapping;
#[doc(hidden)]
pub mod units;
#[doc(hidden)]
pub mod precompiled;
#[cfg(all(feature = "probe-package-layout", not(feature = "embed-precompiled-runtimes")))]
mod runtime_layout;
pub use precompiled::{precompile_runtimes, configure_precompile_target, set_precompiled_runtime_dir,
    browser_runtime_config, engine_profile, parse_runtime_targets, Profile, PrecompileTarget, RuntimeTarget};
#[doc(hidden)]
pub use precompiled::browser_runtime_config as bowser_runtime_config;
#[doc(hidden)]
pub mod runtime;
#[doc(hidden)]
pub mod standalone;
#[cfg(any(
    all(feature = "unikernel-vm", target_os = "linux", target_arch = "x86_64"),
    target_arch = "wasm32"
))]
pub mod unikernel_dynamic;
#[cfg(all(feature = "unikernel-vm", target_os = "linux", target_arch = "x86_64"))]
pub mod unikernel_package;
#[cfg(all(feature = "unikernel-local-wal", target_os = "linux", target_arch = "x86_64"))]
mod unikernel_local_wal;
#[cfg(all(feature = "unikernel-vm", target_os = "linux", target_arch = "x86_64"))]
pub mod unikernel_vm;
#[cfg(all(feature = "unikernel-vm", target_os = "linux", target_arch = "x86_64"))]
pub mod unikernel_volume;
#[cfg(all(feature = "unikernel-vm", feature = "http", target_os = "linux", target_arch = "x86_64"))]
pub mod unikernel_tailscale;
#[cfg(test)]
mod wasm_cast_checks;
mod wasm_names;

#[doc(hidden)]
pub use benchmark::profile_workload;
#[doc(hidden)]
pub use benchmark::{Benchmark, BenchmarkOptions, WorkMetrics, benchmark};
#[doc(hidden)]
pub use deno::{DenoBenchmark, benchmark_deno};
#[cfg(all(feature = "http", not(offscript_compact)))]
#[doc(hidden)]
pub use host::NodeServerProgram;
#[doc(hidden)]
pub use host::{CliRunPolicy, run_cli_program};
pub use host::{
    Execution, GC_HEAP_GROWTH_TARGET_PERCENT, GUEST_THREAD_STACK_BYTES, GcHeapPolicy, MARK_COMPACT_TARGET_UTILIZATION_PERCENT,
    MAX_CALL_DEPTH_EXPORT,
    MICROTASK_BUDGET_EXPORT, RECOMMENDED_STACK_PER_CALL, RunOptions, WASM_STACK_BYTES,
    collector_from_environment, configure_gc_heap, configure_gc_heap_policy, execute, execute_javascript,
    execute_javascript_module,
    guest_thread_builder, run_module_graph, run_cached_program, run_native_program, run_native_program_auto, run_lazy_program, run_lazy_program_with_reclaimer, run_lazy_program_with_reclaimers, run_lazy_program_owned_with_reclaimers, run_page, run_precompiled_module, run_program, run_program_for,
    set_max_call_depth, set_microtask_budget, PageScript, runtime_config, with_guest_stack,
};
#[doc(hidden)]
pub use quickjs::{QuickJsBenchmark, benchmark_quickjs};
#[doc(hidden)]
pub use stateful::{StateSnapshot, capture_state};
pub use type_hints::TypeHints;
pub use parallel::{set_compiler_threads, compiler_threads};
pub use dynamic::{set_eval_tier0, set_eval_tier0_enabled};

use anyhow::{Context, Result};

pub struct Artifact {
    /// The module as WAT, and as WAT with legacy exception handling
    /// rewritten. Empty when compiles skip the text (`set_wat_text`).
    pub legacy_wat: String,
    pub wat: String,
    pub wasm: Vec<u8>,
    /// Deferred-body descriptors owned by a lazy artifact. Keep this handle
    /// until the unit is instantiated; serialized Wasm alone has no owner.
    pub lazy_program: Option<std::sync::Arc<lazy::Program>>,
}

static WAT_TEXT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Whether compiles also return the module's WAT text in `Artifact`. On by
/// default. Hosts that only need Wasm can disable printing at startup.
/// This setting is process-wide. VM and package builds must leave it to
/// the host because unrelated compiler threads may depend on the text.
pub fn set_wat_text(enabled: bool) {
    WAT_TEXT.store(enabled, std::sync::atomic::Ordering::Relaxed);
}

pub(crate) fn wat_text() -> bool {
    WAT_TEXT.load(std::sync::atomic::Ordering::Relaxed)
}

/// Compile a classic JavaScript script through the generic JAWSM compiler.
/// This diagnostic path does not claim the strict TypeScript frontend's guarantees.
pub fn compile_javascript(source: &str) -> Result<Artifact> {
    compile_javascript_with_options(source, JavascriptOptions::default())
}

/// Controls the generic compiler's optimizations and optional runtime built-ins.
/// Disabling optimization passes permits A/B comparisons with correctness fixes.
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct JavascriptOptions {
    /// Whole-program web linking; ignored by shared runtimes and script units.
    #[serde(default)]
    pub web_linking: WebLinking,
    /// Include the guest-only WHATWG text codecs (docs/text-codec.md).
    #[serde(default = "text_codecs_default")]
    pub text_codecs: bool,
    /// Guest-only DOMException (docs/web-builtins.md).
    #[serde(default = "text_codecs_default")]
    pub web_exceptions: bool,
    /// Guest-only HTML atob/btoa.
    #[serde(default = "text_codecs_default")]
    pub web_base64: bool,
    /// None selects Script on / Browser off; Some overrides that default.
    #[serde(default)]
    pub web_events: Option<bool>,
    /// None selects Script on / Browser off; includes private event support.
    #[serde(default)]
    pub web_abort: Option<bool>,
    /// Include HTML structuredClone in Script and Browser runtimes.
    #[serde(default = "text_codecs_default")]
    pub web_clone: bool,
    /// WHATWG URL and URLSearchParams (docs/web-url.md).
    #[serde(default = "text_codecs_default")]
    pub web_url: bool,
    /// URL Pattern Standard, using private URL parser support when needed.
    #[serde(default = "text_codecs_default")]
    pub web_url_pattern: bool,
    /// WHATWG Streams and, when text_codecs is enabled, Encoding streams.
    #[serde(default = "text_codecs_default")]
    pub web_streams: bool,
    /// Worker-like global events/error reporting. Script on / Browser off.
    #[serde(default)]
    pub web_global_events: Option<bool>,
    /// HTML timer globals. Script on / Browser off.
    #[serde(default)]
    pub web_timers: Option<bool>,
    /// High-resolution monotonic performance clock. Script on / Browser off.
    #[serde(default)]
    pub web_performance: Option<bool>,
    /// Navigator userAgent facade. Script on / Browser off.
    #[serde(default)]
    pub web_navigator: Option<bool>,
    /// Same-realm channel messaging and MessageEvent. Script on / Browser off.
    #[serde(default)]
    pub web_messaging: Option<bool>,
    /// Fetch Headers. Script on / Browser off; Test262 always off.
    #[serde(default)]
    pub web_headers: Option<bool>,
    /// Immutable Blob/File; requires codecs, streams and URL.
    #[serde(default)]
    pub web_blob: Option<bool>,
    /// XHR FormData; requires Blob/File and their dependencies.
    #[serde(default)]
    pub web_form_data: Option<bool>,
    /// Request/Response/Body/fetch; requires Headers, FormData and dependencies.
    #[serde(default)]
    pub web_fetch: Option<bool>,
    /// Web Cryptography (Script and Browser on, Test262 off).
    #[serde(default = "text_codecs_default")]
    pub web_crypto: bool,
    /// Browser header guards, opaque manual redirects and keepalive quota; false for server semantics.
    #[serde(default)]
    pub web_fetch_browser_rules: bool,
    /// Select the private, realm-aware Rust transport for the native fetch group.
    #[serde(default)]
    pub host_fetch: bool,
    /// Compression streams; requires web_streams and the web-compression Cargo feature.
    /// None selects Script on / Browser off; Test262 always omits the group.
    #[serde(default)]
    pub web_compression: Option<bool>,
    /// WebAssembly JS interface. Script and Browser on; Test262 off.
    #[serde(default)]
    pub web_assembly: Option<bool>,
    /// Opt-in Node.js compatibility layer (Buffer, process, node: built-ins).
    /// Script runtimes only; off by default.
    #[serde(default)]
    pub node_compat: bool,
    /// Link a Script runtime with the HTTP packet driver and request-owned
    /// jobs. The HTTP host selects this when preparing its shared runtime.
    #[serde(default)]
    pub http_guest: bool,
    pub optimize_bindings: bool,
    pub optimize_numbers: bool,
    /// Keep non-escaping dynamic additions unboxed; requires optimize_numbers.
    pub optimize_additions: bool,
    /// Index compiled string names and guard cached property/variable slots.
    pub optimize_lookups: bool,
    /// Guarded single-call argument forwarding; requires optimize_bindings.
    pub optimize_forwarding: bool,
    /// Reuse immutable primitive boxes for a bounded pool of numeric constants.
    pub optimize_constants: bool,
    /// Share fixed-length empty internal argument buffers; JS objects stay fresh.
    pub optimize_empty_arguments: bool,
    /// Pool immutable literals/ASCII characters, preserve literals during concatenation,
    /// cache immutable lengths, and bulk-copy dynamic strings.
    pub optimize_strings: bool,
    /// Store private JS code indices in a module-local typed function table.
    pub optimize_function_tables: bool,
    /// Pass proven non-escaping small argument lists in Wasm parameters.
    /// Requires optimize_function_tables; observable argument arrays use a fallback.
    pub optimize_call_arguments: bool,
    /// Share bounded immutable layouts for ordinary named properties.
    pub optimize_properties: bool,
    /// Whether to link the regex engine (docs/regexp-elision.md).
    pub regexp_engine: RegExpEngine,
    /// Whether to link the Unicode normalizer (docs/string-normalize.md).
    pub normalizer: Normalizer,
}

/// Selection of optional web APIs in a closed standalone program.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all="lowercase")]
pub enum WebLinking {
    /// Select globals named by identifiers, property names or constant strings.
    #[default]
    Names,
    /// Preserve the conservative global-capability proof and its fallbacks.
    Conservative,
    /// Carry every group permitted by its existing option.
    All,
}
impl std::str::FromStr for WebLinking {
    type Err=anyhow::Error;
    fn from_str(value:&str)->Result<Self> {match value {
        "names"=>Ok(Self::Names),"conservative"=>Ok(Self::Conservative),"all"=>Ok(Self::All),
        _=>anyhow::bail!("expected names, conservative or all"),
    }}
}

/// Whether a compiled program carries an embedded engine (the regex engine,
/// docs/regexp-elision.md, or the Unicode normalizer, docs/string-normalize.md).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum EngineLinking {
    /// Link it unless the program provably cannot reach it.
    #[default]
    Auto,
    Always,
    /// Leave it out; reaching it throws an internal error.
    Never,
}

/// Whether to link the regex engine.
pub type RegExpEngine = EngineLinking;
/// Whether to link the Unicode normalizer.
pub type Normalizer = EngineLinking;

impl std::str::FromStr for EngineLinking {
    type Err = anyhow::Error;

    fn from_str(value: &str) -> Result<Self> {
        match value {
            "auto" => Ok(Self::Auto),
            "always" => Ok(Self::Always),
            "never" => Ok(Self::Never),
            _ => anyhow::bail!("expected auto, always or never"),
        }
    }
}

const fn text_codecs_default() -> bool { true }

impl JavascriptOptions {
    /// Every optional optimization pass disabled.
    pub const UNOPTIMIZED: Self = Self {
        text_codecs: true,
        web_exceptions: true,
        web_base64: true,
        web_events: None,
        web_abort: None,
        web_clone: true,
        web_url: true,
        web_url_pattern: true,
        web_streams: true,
        web_global_events: None,
        web_timers: None,
        web_performance: None,
        web_navigator: None,
        web_messaging: None,
        web_headers: None,
        web_blob: None,
        web_form_data: None,
        web_fetch: None,
        web_crypto: true,
        web_fetch_browser_rules: false,
        host_fetch: false,
        web_compression: None,
        web_linking: WebLinking::Names,
        web_assembly: None,
        node_compat: false,
        http_guest: false,
        optimize_bindings: false,
        optimize_numbers: false,
        optimize_additions: false,
        optimize_lookups: false,
        optimize_forwarding: false,
        optimize_constants: false,
        optimize_empty_arguments: false,
        optimize_strings: false,
        optimize_function_tables: false,
        optimize_call_arguments: false,
        optimize_properties: false,
        regexp_engine: RegExpEngine::Auto,
        normalizer: Normalizer::Auto,
    };
}

impl Default for JavascriptOptions {
    fn default() -> Self {
        Self {
            text_codecs: true,
            web_exceptions: true,
            web_base64: true,
            web_events: None,
            web_abort: None,
            web_clone: true,
            web_url: true,
            web_url_pattern: true,
            web_streams: true,
            web_global_events: None,
            web_timers: None,
            web_performance: None,
            web_navigator: None,
            web_messaging: None,
        web_headers: None,
        web_blob: None,
        web_form_data: None,
        web_fetch: None,
        web_crypto: true,
        web_fetch_browser_rules: false,
        host_fetch: false,
        web_compression: None,
        web_linking: WebLinking::Names,
        web_assembly: None,
        node_compat: false,
        http_guest: false,
            optimize_bindings: true,
            optimize_numbers: true,
            optimize_additions: true,
            optimize_lookups: true,
            optimize_forwarding: true,
            optimize_constants: true,
            optimize_empty_arguments: true,
            optimize_strings: true,
            optimize_function_tables: true,
            optimize_call_arguments: true,
            optimize_properties: true,
            regexp_engine: RegExpEngine::Auto,
            normalizer: Normalizer::Auto,
        }
    }
}

pub fn compile_javascript_with_options(
    source: &str,
    options: JavascriptOptions,
) -> Result<Artifact> {
    compile_javascript_with_hints(source, options, &TypeHints::default())
}

/// Compile JavaScript emitted from checked TypeScript, using the checker's
/// types as guarded hints (docs/typescript-hints.md). The program behaves
/// exactly as `compile_javascript_with_options` would compile it, whether or
/// not the hints hold at run time.
pub fn compile_javascript_with_hints(
    source: &str,
    options: JavascriptOptions,
    hints: &TypeHints,
) -> Result<Artifact> {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name("offscript-javascript".into())
            .stack_size(16 * 1024 * 1024)
            .spawn_scoped(scope, || {
                let sources = [
                    include_str!("javascript.js"),
                    ecmascript::SOURCE,
                    include_str!("iterables.js"),
                    include_str!("collections.js"),
                    source,
                    "__fsDrain();",
                ];
                let mut translator = backend::start_scripts_with_hints(
                    &sources,
                    options.optimize_forwarding && options.optimize_bindings,
                    options.optimize_call_arguments && options.optimize_function_tables,
                    true,
                    4,
                    hints,
                    options,
                )?;
                javascript::install(&mut translator)?;
                ecmascript::install(&mut translator, false)?;
                backend::finish_javascript(translator, options)
            })?
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    })
}

/// Compile a single-file JavaScript/HTTP handler script into one whole-program
/// `.wasm` wired to `offscript-unikernel`'s `JsRequestBridge`
/// (`__es.module_host`), keeping all internal app and runtime helpers eligible
/// for whole-program Cranelift inlining.
#[cfg(all(target_os = "linux", target_arch = "x86_64", feature = "unikernel-vm"))]
pub(crate) fn compile_whole_vm_script(
    source: &str,
    options: JavascriptOptions,
    hints: &TypeHints,
) -> Result<Artifact> {
    let inherit_tier2 = tier2::in_compile_scope();
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name("offscript-vm-whole-script".into())
            .stack_size(16 * 1024 * 1024)
            .spawn_scoped(scope, || {
                let _tier2 = inherit_tier2.then(tier2::CompileScope::enter);
                let sources = [
                    include_str!("javascript.js"),
                    ecmascript::SOURCE,
                    include_str!("iterables.js"),
                    include_str!("collections.js"),
                    source,
                    "__fsDrain();",
                ];
                let mut translator = backend::start_scripts_with_hints(
                    &sources,
                    options.optimize_forwarding && options.optimize_bindings,
                    options.optimize_call_arguments && options.optimize_function_tables,
                    true,
                    4,
                    hints,
                    options,
                )?;
                javascript::install(&mut translator)?;
                ecmascript::install(&mut translator, false)?;
                embedding::install_module_host(&mut translator.module);
                module_bundle::export_vm_bridge_functions(&mut translator.module);
                backend::finish_javascript(translator, options)
            })?
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    })
}

#[doc(hidden)]
pub struct Comparison {
    pub javascript: String,
    pub typed: Artifact,
    /// Same IR backend with scalar replacement enabled; `typed` keeps allocations.
    pub scalar: Artifact,
    /// Frozen pre-IR compiler, present only for sources in its original subset.
    pub hybrid: Option<Artifact>,
    pub hybrid_unavailable: Option<String>,
    pub baseline: Artifact,
    pub ir: String,
    pub record_plan: String,
    pub scalar_ir: String,
    pub scalar_plan: String,
    pub specialized_functions: Vec<(String, String)>,
    pub scalar_functions: Vec<(String, String)>,
    pub baseline_functions: Vec<(String, String)>,
    pub hybrid_functions: Vec<(String, String)>,
}

#[doc(hidden)]
/// Closed native state: the host may reset, step, or inspect it, but cannot
/// inject a foreign record/buffer that would violate the compiler's proofs.
#[derive(Clone, Copy)]
pub struct StatefulEntrypoints<'a> {
    pub setup: &'a str,
    pub step: &'a str,
    pub inspect: &'a str,
}

#[doc(hidden)]
pub struct NativeProgram {
    pub javascript: String,
    pub typed: Artifact,
    pub scalar: Artifact,
    pub ir: String,
    pub scalar_ir: String,
    pub record_plan: String,
    pub scalar_plan: String,
}

#[doc(hidden)]
/// Compile a native stateful program without requiring JAWSM's JS translator
/// to support its source. JAWSM's shared runtime is still included.
pub fn compile_stateful(source: &str, entries: StatefulEntrypoints<'_>) -> Result<NativeProgram> {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name("offscript-stateful".into())
            .stack_size(16 * 1024 * 1024)
            .spawn_scoped(scope, || {
                let region = tsrs_core::arena::Region::new(1 << 20);
                let _scope = region.enter();
                let checked = frontend::check(source)?;
                let mut checker = checked
                    .program
                    .get_type_checker_for_file(&checked.context, checked.file);
                let program = ir::build_with_state(checked.file, &mut checker, Some(entries))?;
                // Emission acquires the checker again; release its guard first.
                drop(checker);
                let optimized = scalar::replace(&program)?;
                let emit = |program: &ir::Program| -> Result<Artifact> {
                    let mut translator = backend::start("")?;
                    lower::lower(program, &mut translator)?;
                    backend::export_stateful(&mut translator, program, entries)?;
                    backend::finish(translator)
                };
                Ok(NativeProgram {
                    javascript: checked.javascript()?,
                    typed: emit(&program)?,
                    scalar: emit(&optimized)?,
                    ir: format!("{program:#?}"),
                    scalar_ir: format!("{optimized:#?}"),
                    record_plan: program.record_report(),
                    scalar_plan: optimized.record_report(),
                })
            })?
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    })
}

/// Compile only the scalar-replaced strict native TypeScript variant.
/// No comparison variants are built or executed.
pub fn compile_native(source: &str) -> Result<Artifact> {
    compile_native_with_link(source, false, None)
}

/// Strict native compilation against this build's separately cached runtime.
/// The resulting unit uses the same native IR and representation proofs.
pub fn compile_native_linked(source: &str) -> Result<Artifact> {
    compile_native_with_link(source, true, None)
}

fn compile_native_with_link(
    source: &str, linked: bool, runtime: Option<units::NativeRuntimeSeed>,
) -> Result<Artifact> {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name("offscript-native".into())
            .stack_size(16 * 1024 * 1024)
            .spawn_scoped(scope, move || {
                let region = tsrs_core::arena::Region::new(1 << 20);
                let _scope = region.enter();
                let checked = timings::time("native TypeScript check", || frontend::check(source))?;
                let mut checker = checked
                    .program
                    .get_type_checker_for_file(&checked.context, checked.file);
                let program = timings::time("native TypeScript IR", || ir::build(checked.file, &mut checker))?;
                drop(checker);
                let program = timings::time("native scalar replacement", || scalar::replace(&program))?;
                if linked {
                    return units::compile_native_unit(&program, runtime);
                }
                let mut translator = native_runtime::start(&program)?;
                lower::lower_native(&program, &mut translator)?;
                backend::finish_native(translator)
            })?
            .join()
            .unwrap_or_else(|p| std::panic::resume_unwind(p))
    })
}

/// TypeScript 7 checking followed by JavaScript emission for the generic backend.
/// This does not apply the native subset's representation or bounds proofs.
pub fn checked_javascript(source: &str, http: bool) -> Result<String> {
    Ok(checked_javascript_with_hints(source, http)?.0)
}

/// `checked_javascript`, also returning the checker's facts about the
/// emitted functions for `compile_javascript_with_hints`.
pub fn checked_javascript_with_hints(source: &str, http: bool) -> Result<(String, TypeHints)> {
    checked_javascript_with_node_compat_and_hints(source, http, false)
}

/// Check an in-memory script with the same optional Node.js globals as a file.
pub fn checked_javascript_with_node_compat_and_hints(
    source: &str,
    http: bool,
    node_compat: bool,
) -> Result<(String, TypeHints)> {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name("offscript-check".into())
            .stack_size(16 * 1024 * 1024)
            .spawn_scoped(scope, || {
                let region = tsrs_core::arena::Region::new(1 << 20);
                let _scope = region.enter();
                let host;
                let declarations = if http {
                    host = format!(
                        "{}\n{}\n{}",
                        include_str!("script.d.ts"),
                        include_str!("http/host.d.ts"),
                        crate::web_crypto::http_declarations(node_compat)
                    );
                    host.as_str()
                } else if node_compat {
                    host = format!(
                        "{}\n{}",
                        include_str!("script.d.ts"),
                        crate::node_compat::NODE_WEB_GLOBALS_DTS,
                    );
                    host.as_str()
                } else {
                    crate::target::SCRIPT_DECLARATIONS
                };
                let files = [
                    ("/host.d.ts", declarations),
                    ("/node_compat.d.ts", crate::node_compat::NODE_COMPAT_DTS),
                ];
                let checked = frontend::check_with_host_files(
                    source,
                    if node_compat { &files } else { &files[..1] },
                    true,
                    !(http && node_compat),
                )?;
                let hints = {
                    let mut checker = checked
                        .program
                        .get_type_checker_for_file(&checked.context, checked.file);
                    type_hints::collect(checked.file, &mut checker)
                };
                Ok((checked.javascript()?, hints))
            })?
            .join()
            .unwrap_or_else(|p| std::panic::resume_unwind(p))
    })
}

pub fn typescript_version() -> &'static str {
    tsrs_core::version()
}

#[doc(hidden)]
/// Compare scalar replacement, allocating native records, and original JAWSM.
/// Includes the frozen hybrid compiler when it supports the source.
pub fn compile(source: &str) -> Result<Comparison> {
    compile_options(source, None)
}

#[doc(hidden)]
/// Also export a selected one-argument numeric function through a common f64 ABI.
pub fn compile_for_benchmark(source: &str, function: &str) -> Result<Comparison> {
    compile_options(source, Some(function))
}

fn compile_options(source: &str, benchmark: Option<&str>) -> Result<Comparison> {
    // The upstream runtime generator exceeds Rust's default 2 MiB worker stack.
    // Only owned artifacts escape this thread and the compiler's allocation region.
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name("offscript-compile".into())
            .stack_size(16 * 1024 * 1024)
            .spawn_scoped(scope, || {
                let region = tsrs_core::arena::Region::new(1 << 20);
                let _scope = region.enter();
                compile_in_region(source, benchmark)
            })?
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    })
}

fn compile_in_region(source: &str, benchmark: Option<&str>) -> Result<Comparison> {
    let checked = frontend::check(source)?;
    let mut hybrid = backend::start("")?;
    let (program, hybrid_functions) = {
        let mut checker = checked
            .program
            .get_type_checker_for_file(&checked.context, checked.file);
        let program = ir::build(checked.file, &mut checker)?;
        let functions = hybrid::lower(checked.file, &mut checker, &mut hybrid);
        (program, functions)
    };
    let (mut hybrid, hybrid_functions, hybrid_unavailable) = match hybrid_functions {
        Ok(functions) => (Some(hybrid), functions, None),
        Err(error) => (None, Vec::new(), Some(format!("{error:#}"))),
    };
    let mut typed = backend::start("")?;
    let functions = lower::lower(&program, &mut typed)?;
    let optimized = scalar::replace(&program)?;
    let mut scalar = backend::start("")?;
    let scalar_functions = lower::lower(&optimized, &mut scalar)?;
    let javascript = checked.javascript()?;
    let mut baseline_translator = backend::start(&javascript)?;
    // JAWSM strips a leading '$': f and $f share a mangling counter. Walk
    // declarations in source order to recover each one's actual function name.
    let mut indexes = baseline_translator.function_name_counters.clone();
    for (name, _) in &functions {
        let base = name.strip_prefix('$').unwrap_or(name);
        let index = indexes
            .get_mut(base)
            .context("missing baseline function counter")?;
        *index = index
            .checked_sub(1)
            .context("invalid baseline function counter")?;
    }
    let mut baseline_names = Vec::new();
    let baseline_functions = functions
        .iter()
        .map(|(name, _)| {
            let base = name.strip_prefix('$').unwrap_or(name);
            let index = indexes.get_mut(base).unwrap();
            *index += 1;
            let function = baseline_translator
                .module
                .get_function(&format!("{base}-{index}"))
                .context("missing baseline function")?;
            baseline_names.push(function.name.clone());
            Ok((name.clone(), function.to_string()))
        })
        .collect::<Result<Vec<_>>>()?;
    if let Some(name) = benchmark {
        let index = functions
            .iter()
            .position(|(n, _)| n == name)
            .context("unknown benchmark function")?;
        anyhow::ensure!(
            program.functions[index].parameters == 1
                && program.functions[index].locals[0].ty == ir::Type::Number
                && program.functions[index].return_type == Some(ir::Type::Number),
            "benchmark entry must have signature (number) -> number"
        );
        backend::export_benchmark(&mut typed, &format!("typed_fn_{index}"), false)?;
        backend::export_benchmark(&mut scalar, &format!("typed_fn_{index}"), false)?;
        if let Some(hybrid) = &mut hybrid {
            backend::export_benchmark(hybrid, &format!("typed_fn_{index}"), false)?;
        }
        backend::export_benchmark(&mut baseline_translator, &baseline_names[index], true)?;
    }
    let baseline = backend::finish(baseline_translator)?;
    let typed = backend::finish(typed)?;
    let scalar = backend::finish(scalar)?;
    let hybrid = hybrid.map(backend::finish).transpose()?;
    Ok(Comparison {
        javascript,
        typed,
        scalar,
        hybrid,
        hybrid_unavailable,
        baseline,
        ir: format!("{program:#?}"),
        record_plan: program.record_report(),
        scalar_ir: format!("{optimized:#?}"),
        scalar_plan: optimized.record_report(),
        specialized_functions: functions,
        scalar_functions,
        baseline_functions,
        hybrid_functions,
    })
}

/// Let Intl's default locale follow the system's (docs/intl.md).
pub fn intl_use_system_locale() {
    offscript_intl_host::use_system_locale();
}

#[cfg(test)]
mod interned_names_tests {
    use std::{collections::{BTreeSet, HashMap}, hash::{Hash, Hasher}};
    use tarnik_ast::{Name, NameText, WatInstruction};

    #[test]
    fn shared_names_keep_textual_identity_across_workers() {
        let name = Name::from("$local");
        let copy = name.clone();
        assert!(std::ptr::eq(name.as_str(), copy.as_str()));
        let separate = std::thread::spawn(|| Name::from("$local")).join().unwrap();
        assert_eq!(name, separate);
        // Entries can be evicted or created on another worker; neither affects
        // textual lookup, ordering, or a name's lifetime.
        for i in 0..10_000 { let _ = Name::from(format!("$eviction-{i}")); }
        assert_eq!(name, Name::from("$local"));
        let hash = |value: &dyn Fn(&mut std::collections::hash_map::DefaultHasher)| {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            value(&mut h);
            h.finish()
        };
        assert_eq!(hash(&|h| name.hash(h)), hash(&|h| NameText::new("$local").hash(h)));
        let mut map = HashMap::new();
        map.insert(name.clone(), 1);
        assert_eq!(map.get(NameText::new("$local")), Some(&1));
        map.insert(separate, 2);
        assert_eq!(map.len(), 1);
        let sorted: BTreeSet<_> = [Name::from("$z"), name, Name::from("$a")].into_iter().collect();
        assert_eq!(sorted.into_iter().map(String::from).collect::<Vec<_>>(), ["$a", "$local", "$z"]);
        assert_eq!(std::mem::size_of::<Name>(), 8);
        assert_eq!(std::mem::size_of::<tarnik_ast::WasmType>(), 24);
        assert_eq!(std::mem::size_of::<tarnik_ast::StructField>(), 40);
        assert_eq!(std::mem::size_of::<WatInstruction>(), 40);
    }
}

// Run the vendored name implementation's interner-lifetime and forced-hash-
// collision tests through the selected root library target as well.
#[cfg(test)]
#[allow(unexpected_cfgs)]
#[path = "../crates/wasm-ir/src/name.rs"]
mod name_implementation_tests;

mod name_collections;

#[cfg(all(test, feature = "test262-cache"))]
mod function_cache_tests;

mod text_codec;
mod web_builtins;
mod web_streams;
mod web_platform;
mod web_fetch;
mod host_fetch;
mod web_compression;
mod web_assembly;
mod wasm_import_entries;
mod web_global;
mod web_crypto;

/// Run a tiered script with an embedder-supplied source digest; see docs/host-contract.md.
pub use host::run_lazy_program_with_source_identity;

#[cfg(test)]
extern crate self as offscript;
#[cfg(test)]
mod corpus_cases;
#[cfg(test)]
mod page_corpus;
