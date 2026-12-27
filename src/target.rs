//! Custom compilation targets, built outside Offscript.
//!
//! A target turns a program into a standalone Wasm module with imports and
//! exports of its own, as a custom embedding target does. It drives the compiler's stages through this module only:
//!
//! 1. [`on_compiler_thread`] runs the work on a thread with the compiler's
//!    stack and TypeScript arena, and hands it a [`Compiler`];
//! 2. [`Compiler::check_typescript`] checks TypeScript against the target's
//!    declarations and gives the emitted JavaScript, its type hints, or the
//!    checker itself;
//! 3. [`Compiler::translate`] translates classic scripts into a
//!    [`Translation`]: the runtime preludes, the target's own scripts and the
//!    program;
//! 4. the target installs the runtime pieces it uses and adds its own
//!    imports, exports and functions to [`Translation::module`];
//! 5. [`Translation::finish`] runs the shared passes and encodes the module.
//!
//! Phase timings go through [`crate::timings`]. A host links the artifact with
//! [`crate::embedding::link`] plus the target's own imports, console output
//! among them ([`Translation::install_host_boundary`]). The test
//! `embedding::tests::link_runs_target_artifacts_with_the_cli_math` builds the
//! smallest such target and runs it that way.
//!
//! Target code names runtime functions and types in WAT (`$ToString`,
//! `$JSArgs`, ...). Those, the [`wat`] syntax tree and the [`typescript`]
//! checker types are the compiler's own and change with it: a target is built
//! against one Offscript revision, pinned in the target's lock file.
use std::marker::PhantomData;

use anyhow::{Result, ensure};
use tarnik_ast::{WasmType, WatInstruction, WatModule};

pub use crate::{Artifact, JavascriptOptions, TypeHints};

/// The module syntax tree that target code edits.
pub mod wat {
    pub use tarnik_ast::{Global, Signature, WasmType, WatFunction, WatInstruction, WatModule};
}

/// The TypeScript checker's syntax tree and type queries, for a target that
/// lowers checked TypeScript itself ([`TypeScript::with_checker`]).
pub mod typescript {
    pub use tsrs_ast::{Kind, Node, NodeFlags, SourceFile};
    pub use tsrs_checker::{Checker, TypeFlags};
    pub use tsrs_core::P;
}

/// The declarations every checked script sees (`console`, `print`, ...).
/// A target checks against these followed by its own.
pub const SCRIPT_DECLARATIONS: &str = include_str!("script.d.ts");
/// Declarations of the opt-in Node.js compatibility layer (`node_compat`).
pub const NODE_COMPAT_DECLARATIONS: &str = crate::node_compat::NODE_COMPAT_DTS;

/// The runtime's JavaScript built-ins (`Date`, iterator helpers, `Map`,
/// `Set`, ...), to translate before every other script, in this order.
/// [`Translation::install_runtime`] installs their Wasm half.
pub const RUNTIME_PRELUDES: [&str; 4] = [
    include_str!("javascript.js"),
    crate::ecmascript::SOURCE,
    include_str!("iterables.js"),
    include_str!("collections.js"),
];

/// The last script: runs the promise jobs and timers the program queued.
pub const DRAIN_JOBS: &str = "__fsDrain();";

/// Stack of a compiler thread: the checker and the translator recurse on
/// the program's nesting.
#[cfg(not(target_arch = "wasm32"))]
const STACK_BYTES: usize = 16 * 1024 * 1024;
/// First chunk of the TypeScript arena; it grows on demand and is freed when
/// the work returns.
const ARENA_FIRST_CHUNK: usize = 1 << 20;

thread_local! {
    static COMPILER_THREAD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Both compiler entry points provide a large stack. Nested compilation can
/// reuse that thread's runtime view instead of rebuilding one on another worker.
pub(crate) fn is_compiler_thread() -> bool { COMPILER_THREAD.with(|thread| thread.get()) }

pub(crate) fn enter_compiler_thread() { COMPILER_THREAD.with(|thread| thread.set(true)); }

/// Run `work` on a new thread named `name` with the compiler's 16 MiB stack
/// and a TypeScript arena that is freed when it returns. Everything that
/// checks or translates happens inside it, through the [`Compiler`] it gets;
/// only owned results (an [`Artifact`], text) leave it. A panic in `work`
/// resumes on the calling thread.
/// On wasm32 the host supplies the compiler stack and work runs inline.
pub fn on_compiler_thread<R: Send>(
    name: &str,
    work: impl FnOnce(&Compiler) -> Result<R> + Send,
) -> Result<R> {
    let compile = || {
        let region = tsrs_core::arena::Region::new(ARENA_FIRST_CHUNK);
        let _entered = region.enter();
        work(&Compiler { _thread: PhantomData })
    };
    #[cfg(target_arch = "wasm32")]
    {
        let _ = name;
        let previous = COMPILER_THREAD.replace(true);
        let result = compile();
        COMPILER_THREAD.set(previous);
        result
    }
    #[cfg(not(target_arch = "wasm32"))]
    crate::affinity::unpinned(|| std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name(name.into())
            .stack_size(STACK_BYTES)
            .spawn_scoped(scope, || {
                enter_compiler_thread();
                compile()
            })?
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    }))
}

/// The compiler stages available on a compiler thread
/// ([`on_compiler_thread`]). It cannot leave that thread, and what it
/// creates cannot outlive the work.
pub struct Compiler {
    _thread: PhantomData<*const ()>,
}

impl Compiler {
    /// Check `source` as strict TypeScript (ES2024 library,
    /// `noUncheckedIndexedAccess`, `exactOptionalPropertyTypes`) with
    /// `declarations` as an ambient `.d.ts`, usually
    /// [`SCRIPT_DECLARATIONS`] followed by the target's own. Any diagnostic,
    /// or a `@ts-ignore`-style suppression, is an error that lists them.
    pub fn check_typescript(&self, source: &str, declarations: &str) -> Result<TypeScript<'_>> {
        Ok(TypeScript {
            checked: crate::frontend::check_with_host(source, declarations, true)?,
            _compiler: PhantomData,
        })
    }

    /// Translate `scripts` into one module that shares one global scope.
    pub fn translate(&self, scripts: Scripts<'_>) -> Result<Translation> {
        let Scripts { sources, hints, direct_set_timeout, options } = scripts;
        let empty = TypeHints::default();
        let (hinted, hints) = hints.unwrap_or((0, &empty));
        ensure!(
            hints.is_empty() || hinted < sources.len(),
            "type hints for script {hinted} of {}",
            sources.len()
        );
        let translator = crate::backend::start_target_scripts(
            sources,
            direct_set_timeout,
            hinted,
            hints,
            options,
        )?;
        Ok(Translation::new(translator, options))
    }

    /// A module with the runtime and no script, for a target that emits all
    /// of its own code (as WAT, for example through
    /// [`Translation::finish_with_text`]).
    pub fn translate_without_scripts(&self, options: JavascriptOptions) -> Result<Translation> {
        Ok(Translation::new(crate::backend::start("")?, options))
    }
}

/// A program checked by [`Compiler::check_typescript`].
pub struct TypeScript<'c> {
    checked: crate::frontend::Checked,
    _compiler: PhantomData<&'c Compiler>,
}

impl TypeScript<'_> {
    /// The checker's facts about each function, which the translation uses as
    /// guarded hints for the emitted JavaScript ([`Scripts::hints`]). Hints
    /// never change what a program does.
    pub fn type_hints(&self) -> TypeHints {
        self.with_checker(|file, checker| crate::type_hints::collect(file, checker))
    }

    /// The program as JavaScript, types erased.
    pub fn javascript(&self) -> Result<String> {
        self.checked.javascript()
    }

    /// Run `work` with the program's syntax tree and a type checker for it.
    pub fn with_checker<R>(
        &self,
        work: impl FnOnce(typescript::P<typescript::SourceFile>, &mut typescript::Checker) -> R,
    ) -> R {
        let mut checker = self
            .checked
            .program
            .get_type_checker_for_file(&self.checked.context, self.checked.file);
        work(self.checked.file, &mut checker)
    }
}

/// What [`Compiler::translate`] translates, and how.
pub struct Scripts<'a> {
    sources: &'a [&'a str],
    hints: Option<(usize, &'a TypeHints)>,
    direct_set_timeout: bool,
    options: JavascriptOptions,
}

impl<'a> Scripts<'a> {
    /// Classic scripts, each parsed on its own (so one cannot consume
    /// another's directive prologue) and run in order. A program usually
    /// starts with [`RUNTIME_PRELUDES`] and ends with [`DRAIN_JOBS`].
    pub fn new(sources: &'a [&'a str]) -> Self {
        Self {
            sources,
            hints: None,
            direct_set_timeout: true,
            options: JavascriptOptions::default(),
        }
    }

    /// Attach TypeScript type hints ([`TypeScript::type_hints`]) to the
    /// functions of `sources[source]`, the JavaScript they were collected for.
    pub fn hints(mut self, source: usize, hints: &'a TypeHints) -> Self {
        self.hints = Some((source, hints));
        self
    }

    /// Whether a call written `setTimeout(...)` goes straight to the
    /// runtime's timer queue, as in `compile_javascript` (the default), or
    /// calls whatever the global `setTimeout` is, which a target that defines
    /// its own timers wants.
    pub fn direct_set_timeout(mut self, direct: bool) -> Self {
        self.direct_set_timeout = direct;
        self
    }

    /// The optimization passes; [`Translation::finish`] uses the same.
    pub fn options(mut self, options: JavascriptOptions) -> Self {
        self.options = options;
        self
    }
}

/// A module being built on a compiler thread.
pub struct Translation {
    translator: jawsm::WasmTranslator,
    options: JavascriptOptions,
    // Translation and the passes need the compiler thread's stack.
    _thread: PhantomData<*const ()>,
}

impl Translation {
    fn new(mut translator: jawsm::WasmTranslator, options: JavascriptOptions) -> Self {
        // A custom target can replace type_of and choose its own way to
        // identify an IsHTMLDDA callable. Only the stock runtimes know the
        // built-in flag used by their host.
        crate::ecmascript::raw(&mut translator.module, "fs_ordinary_callable",
            &[("$fun", WasmType::r#ref("$Function"))], Some(WasmType::I32), &[],
            "local.get $fun call $type_of struct.get $StaticString $length i32.const 8 i32.eq");
        Self { translator, options, _thread: PhantomData }
    }

    /// Install the Wasm half of [`RUNTIME_PRELUDES`]: their host imports
    /// (`offscript:js` Math, clock, randomness) and helpers. Required when
    /// the translation includes them.
    pub fn install_runtime(&mut self) -> Result<()> {
        crate::javascript::install(&mut self.translator)?;
        crate::ecmascript::install(&mut self.translator, false)
    }

    /// Detach the module from WASI and give it a linear-memory boundary to a
    /// host other than the CLI:
    ///
    /// - `fd_write` (all console output, with WASI's signature and iovecs) is
    ///   imported from `console_module` instead of `wasi_snapshot_preview1`,
    ///   for the host to define; every other WASI import becomes a function
    ///   that traps,
    ///   and the WASI command exports (`_start`, `main_loop`,
    ///   `wasi:cli/run@0.2.1#run`) go away. The target exports its own entry
    ///   points; one must call `$install_globals`, then `$init` to run the
    ///   program's scripts.
    /// - `$br_memory` (i32) is the base of the target's staging area in
    ///   linear memory, which the target allocates (`$cabi_realloc`), and
    ///   `$br_root` (i64) a value the target may keep for its host.
    /// - `$br_encode (value anyref, ptr i32) -> i32` writes ToString(value)
    ///   as UTF-8 at `ptr` and returns its length; more than 65,536 bytes
    ///   throw. `$br_decode (ptr i32, len i32) -> anyref` makes a string of
    ///   `len` bytes of UTF-8 (replacement characters for invalid bytes).
    /// - `$br_check (status i32)` throws an `Error` when `status` is not 0.
    /// - `$fs_http_log_value (value anyref, separator i32)` writes
    ///   ToString(value) and a separator byte to fd 1, as a direct
    ///   `console.log(...)` call now does for each argument.
    pub fn install_host_boundary(&mut self, console_module: &str) -> Result<()> {
        crate::browser::install_boundary(&mut self.translator, console_module)
    }

    /// Replace the `offscript:js` `script_source` import, the host's
    /// process-wide source registry, with a lookup in the module's own data: `Function.prototype.toString` shows the text
    /// of functions from `sources` and native code for any other. For
    /// artifacts that run where the registry is not, or must not see other
    /// programs' text. Only scripts whose text the translation kept are
    /// embedded.
    pub fn embed_script_sources(&mut self, sources: &[&str]) {
        let m = &mut self.translator.module;
        let mut name = None;
        m.imports.retain(|(namespace, entry, ty)| {
            if namespace == "offscript:js" && entry == "script_source" {
                if let WasmType::Func { name: internal, .. } = ty {
                    name = internal.clone();
                }
                false
            } else {
                true
            }
        });
        let Some(name) = name else { return };
        let mut body = String::new();
        for source in sources {
            let (identity, units) = jawsm::script_identity(source);
            if !self.translator.source_table.scripts().iter().any(|&key| key == (identity, units)) {
                continue;
            }
            let offset = m
                .add_data(source.encode_utf16().flat_map(u16::to_le_bytes).collect())
                .0;
            body.push_str(&format!(
                r#"
local.get $low i32.const {} i32.eq local.get $high i32.const {} i32.eq i32.and
local.get $length i32.const {units} i32.eq i32.and
if
 local.get $start i32.const {units} i32.gt_u if i32.const -1 return end
 local.get $count i32.const {units} local.get $start i32.sub i32.gt_u if i32.const -1 return end
 local.get $destination i32.const {offset} local.get $start i32.const 1 i32.shl i32.add
 local.get $count i32.const 1 i32.shl memory.copy
 local.get $count return
end
"#,
                identity as u32 as i32,
                (identity >> 32) as u32 as i32
            ));
        }
        body.push_str("i32.const -1");
        add_wat_function(
            m,
            name.trim_start_matches('$'),
            &[
                ("$low", WasmType::I32),
                ("$high", WasmType::I32),
                ("$length", WasmType::I32),
                ("$start", WasmType::I32),
                ("$destination", WasmType::I32),
                ("$count", WasmType::I32),
            ],
            Some(WasmType::I32),
            &[],
            &body,
        );
    }

    /// The module, to add the target's imports, exports, globals, types and
    /// functions.
    pub fn module(&mut self) -> &mut WatModule {
        &mut self.translator.module
    }

    /// Place `text` in the module's data as UTF-16, sharing an equal string
    /// already there, and return its offset and length in code units: the
    /// arguments of `$new_static_string`. The empty string is `(-1, 0)`.
    pub fn insert_string(&mut self, text: &str) -> (i32, i32) {
        self.translator.insert_data_string(text)
    }

    /// Run the shared passes with the options the translation started with,
    /// and encode the module.
    pub fn finish(self) -> Result<Artifact> {
        crate::backend::finish_javascript(self.translator, self.options)
    }

    /// [`finish`](Self::finish), letting `edit` change the module's final WAT
    /// text before it is encoded, for code the target writes as text: insert
    /// before the module's closing parenthesis. This prints and parses the
    /// whole module, which costs more than `finish`.
    pub fn finish_with_text(
        self,
        edit: impl FnMut(&mut String) -> Result<()>,
    ) -> Result<Artifact> {
        crate::backend::finish_with_wat(self.translator, self.options, |_| Ok(()), edit)
    }
}

/// Add a function whose body is WAT text (see [`wat_body`]).
pub fn add_wat_function(
    module: &mut WatModule,
    name: &str,
    params: &[(&str, WasmType)],
    result: Option<WasmType>,
    locals: &[(&str, WasmType)],
    body: &str,
) {
    crate::ecmascript::raw(module, name, params, result, locals, body);
}

/// WAT text as an instruction of a function body. It is laid out so that the
/// shared passes see its blocks and allocations (`struct.new`,
/// `array.new_default`); write WAT through this rather than as a raw
/// identifier.
pub fn wat_body(text: &str) -> WatInstruction {
    WatInstruction::Identifier(crate::allocator::flat_body(text))
}

/// Release unused JavaScript preparation arenas and buffers on all compiler
/// threads. Active preparations finish normally; idle scratch also expires
/// automatically after two seconds. Realm teardown schedules another idle
/// allocator release even when its pools have already expired. These boundaries
/// return unused glibc arena pages to the OS; engine and template caches stay
/// resident. Hosts may call this on memory pressure.
pub fn release_preparation_memory() { crate::preparation_memory::release(); }
