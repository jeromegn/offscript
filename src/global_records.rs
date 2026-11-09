//! Global reads through per-name records in the compiled code
//! (docs/global-reads.md, "Records in the program").
//!
//! A reference that can only resolve in the global environment compiles to
//! `i32.const name; call $fs_global_get`, a call into the runtime whose hit
//! in the global read cache still costs about 90 instructions (stack check,
//! hash, two ways, the record array's element access, the accessor test).
//! After every pass that reads that shape (typeof, direct calls, typed
//! calls), each such read of the program calls `$fs_global_read_<name>`
//! instead: a function of the program, one per name, whose globals hold the
//! name's global property record and the read epoch it was taken in. While
//! the epoch is current the record is the global object's own data property
//! for the name (`fs_global_read_properties` in vendor/jawsm/src/wasm.rs:
//! records are replaced or removed only with an epoch change), so a hit is
//! the property's value unless it became an accessor. A miss is
//! `fs_global_get` itself, and then takes the runtime cache's record for the
//! name (`fs_global_record`), if any. Wasmtime inlines the reader at hot
//! sites; each name costs one small function and two globals.
use std::collections::{BTreeMap, BTreeSet};

use tarnik_ast::{Global, InstructionsList, WasmType as T, WatFunction, WatInstruction as W, WatModule};

/// Prefix of the per-name record globals; their epochs add `_epoch`.
pub(crate) const RECORD_PREFIX: &str = "$fs_global_record_";
const READ: &str = "$fs_global_get";
const RESOLVE: &str = "$fs_global_resolve_binding";
const REFERENCE_GET: &str = "$fs_get_binding_reference";
const REFERENCE_PUT: &str = "$fs_put_binding_reference";
const EPOCH: &str = "$fs_global_read_epoch";
const GLOBAL_SCOPE: &str = "$global_scope";

#[derive(Debug, Default)]
pub(crate) struct Stats {
    pub sites: usize,
    pub names: usize,
    /// Assignments to such references (resolutions, reads and writes).
    pub assignments: usize,
    /// Reads of the script's own global `const` bindings.
    pub const_sites: usize,
    /// Reads whose hit is inline at the site (`inline_read`).
    pub inline_sites: usize,
}

/// What a name's references need: a reader, and for assignments a resolver,
/// a reference read and a writer.
#[derive(Debug, Default, Clone, Copy)]
struct Uses {
    read: bool,
    assign: bool,
}

fn record(name: i32) -> String {
    format!("{RECORD_PREFIX}{name}")
}

fn epoch(name: i32) -> String {
    format!("{RECORD_PREFIX}{name}_epoch")
}

/// The epoch in which the record is a data property's, never one with a
/// null record: a hit is this epoch's test alone (`take_record`).
fn hit_epoch(name: i32) -> String {
    format!("{RECORD_PREFIX}{name}_hit")
}

fn reader(name: i32) -> String {
    format!("fs_global_read_{name}")
}

fn resolver(name: i32) -> String {
    format!("fs_global_resolve_{name}")
}

fn reference_reader(name: i32) -> String {
    format!("fs_global_reference_get_{name}")
}

fn writer(name: i32) -> String {
    format!("fs_global_put_{name}")
}

/// Whether a whole module or runtime has the runtime's record helper and
/// epoch (a unit asks its runtime's manifest).
pub(crate) fn available(module: &WatModule) -> bool {
    module.get_function("fs_global_record").is_some()
        && module.globals.contains_key(EPOCH)
        && module.globals.contains_key(GLOBAL_SCOPE)
}

/// Whether a runtime's manifest offers its units the helper and the epoch.
pub(crate) fn offered<F, G>(function: F, global: G) -> bool
where
    F: Fn(&str) -> bool,
    G: Fn(&str) -> bool,
{
    function("$fs_global_record") && global(EPOCH) && global(GLOBAL_SCOPE)
}

/// Rewrites the program's global reads. `program`: the functions that are
/// the program's own in a whole module or runtime (None: all of them, a
/// unit). `lexical`: the global lexical names the script itself declares,
/// whose records would always be null (their reads and writes keep the
/// runtime's calls).
///
/// `consts`: those of `lexical` declared `const`. Their reads call
/// `$fs_global_const_<name>`, which keeps the value in a global once a read
/// returns it: an initialized `const` binding never changes, and nothing
/// can shadow a global lexical binding for a reference that resolves in the
/// global environment. A read before initialization throws in the runtime
/// and caches nothing; `undefined` (null) is never cached.
pub(crate) fn run(module: &mut WatModule, program: Option<&BTreeSet<String>>, lexical: &BTreeSet<i32>, consts: &BTreeSet<i32>) -> Stats {
    rewrite(module, program, lexical, consts, None)
}

fn const_reader(name: i32) -> String {
    format!("fs_global_const_{name}")
}

/// The reader of a global `const` (see `run`): its global holds the value
/// once a read returned it.
fn const_function(module: &mut WatModule, name: i32) {
    let global = format!("${}", const_reader(name));
    module.globals.insert(
        global.as_str().into(),
        Global { name: global.as_str().into(), ty: T::Anyref, init: vec![W::ref_null_any()], mutable: true },
    );
    let mut function = WatFunction::new(const_reader(name));
    function.add_result(T::Anyref);
    function.set_body(vec![
        W::global_get(&global),
        W::ref_test(T::NullRef),
        W::r#if(vec![W::i32_const(name), W::call(READ), W::global_set(&global)], None),
        W::global_get(&global),
    ]);
    module.add_function(function);
}

/// Deferred batches pay for their own helpers, globals and native metadata.
/// Reserve readers for names that have a read inside a structured loop; reuse
/// that reader at all reads of the same name in the batch. Assignments keep the
/// runtime path, avoiding three more helpers for a possibly one-shot write.
/// This is a static repetition heuristic, not a claim that the loop executes.
pub(crate) fn loop_reads(module: &mut WatModule, lexical: &BTreeSet<i32>) -> Stats {
    repeated_reads(module, lexical, false)
}

/// Promotion selects code for repeated execution, including straight-line
/// reads: cache each read name once per batch, without assignment helpers.
/// Records and epochs belong to the installed unit and die with its instance.
pub(crate) fn hot_reads(module: &mut WatModule, lexical: &BTreeSet<i32>) -> Stats {
    repeated_reads(module, lexical, true)
}

fn repeated_reads(module: &mut WatModule, lexical: &BTreeSet<i32>, hot: bool) -> Stats {
    let mut names = BTreeSet::new();
    for function in module.functions() {
        collect_loop_reads(&function.body.borrow(), hot, lexical, &mut names);
    }
    if names.is_empty() { return Stats::default(); }
    rewrite(module, None, lexical, &BTreeSet::new(), Some(&names))
}

fn collect_loop_reads(list: &[W], in_loop: bool, lexical: &BTreeSet<i32>, names: &mut BTreeSet<i32>) -> usize {
    let mut sites = 0;
    if in_loop {
        for pair in list.windows(2) {
            if let [W::I32Const(name), W::Call(callee)] = pair
                && callee == READ && *name > 0 && !lexical.contains(name)
            {
                names.insert(*name);
                sites += 1;
            }
        }
    }
    for instruction in list {
        let nested_loop = in_loop || matches!(instruction, W::Loop { .. });
        crate::late_cleanup::for_each_list(instruction, |nested| sites += collect_loop_reads(nested, nested_loop, lexical, names));
    }
    sites
}

/// Compile-time diagnostics only: potential generic reads before selection.
pub(crate) fn read_census(module: &WatModule, lexical: &BTreeSet<i32>) -> (usize, usize) {
    let mut names = BTreeSet::new();
    let sites = module.functions().into_iter().map(|function| {
        collect_loop_reads(&function.body.borrow(), true, lexical, &mut names)
    }).sum();
    (names.len(), sites)
}

/// Compile-time diagnostics only. Encoded locals/instructions of generated
/// reader definitions, excluding body-length prefixes and other metadata.
pub(crate) fn reader_wasm_stats(wasm: &[u8]) -> anyhow::Result<(usize, usize)> {
    use wasmparser::{KnownCustom, Name, Parser, Payload, TypeRef};
    let mut imported = 0;
    let mut bodies = Vec::new();
    let mut readers = BTreeSet::new();
    for payload in Parser::new(0).parse_all(wasm) {
        match payload? {
            Payload::ImportSection(section) => {
                for import in section.into_imports() {
                    if matches!(import?.ty, TypeRef::Func(_) | TypeRef::FuncExact(_)) { imported += 1; }
                }
            }
            Payload::CodeSectionEntry(body) => {
                let range = body.range();
                bodies.push(usize::try_from(range.end - range.start)?);
            }
            Payload::CustomSection(section) => {
                if let KnownCustom::Name(names) = section.as_known() {
                    for name in names {
                        if let Name::Function(names) = name? {
                            for name in names {
                                let name = name?;
                                if name.name.strip_prefix("fs_global_read_").is_some_and(|suffix| suffix.parse::<i32>().is_ok_and(|key| key > 0)) {
                                    readers.insert(name.index);
                                }
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    Ok(readers.into_iter().filter_map(|index| index.checked_sub(imported).and_then(|i| bodies.get(i as usize)))
        .fold((0, 0), |(count, bytes), size| (count + 1, bytes + size)))
}

fn rewrite(module: &mut WatModule, program: Option<&BTreeSet<String>>, lexical: &BTreeSet<i32>, consts: &BTreeSet<i32>, reads: Option<&BTreeSet<i32>>) -> Stats {
    let mut stats = Stats::default();
    let mut names = BTreeMap::<i32, Uses>::new();
    let mut const_names = BTreeSet::new();
    for function in module.functions_mut() {
        // A whole program's own functions and their scalar bodies (as for
        // direct calls, src/call_protocol.rs).
        if program.is_some_and(|program| !program.contains(function.name.trim_start_matches("fs_scalar_body_"))) {
            continue;
        }
        let mut references = BTreeSet::new();
        if reads.is_none() { global_references(&function.body.borrow(), &mut references); }
        // Units only: a whole module's size is part of the output budget.
        // Wasmtime inlines the reader itself into a caller below its size
        // threshold (`inlining_sum_size_threshold`): only larger callers.
        let inline = if program.is_some() || instruction_count(&function.body.borrow()) < INLINE_CALLER_SIZE {
            Inline::Off
        } else {
            inline_policy()
        };
        let mut rewrite = Rewrite { names: &mut names, references: &references, lexical, consts, const_names: &mut const_names, reads, stats: &mut stats, inline, in_loop: false, inlined: false };
        rewrite.list(&mut function.body.borrow_mut());
        if rewrite.inlined { function.add_local_exact(INLINE_VALUE, T::Anyref); }
    }
    for (&name, uses) in &names {
        module.globals.insert(
            record(name).into(),
            Global {
                name: record(name).into(),
                ty: T::ref_null("$Property"),
                init: vec![W::ref_null(T::ref_null("$Property"))],
                mutable: true,
            },
        );
        // The runtime's epoch starts at 1 and only grows.
        module.globals.insert(
            epoch(name).into(),
            Global { name: epoch(name).into(), ty: T::I32, init: vec![W::i32_const(0)], mutable: true },
        );
        module.globals.insert(
            hit_epoch(name).into(),
            Global { name: hit_epoch(name).into(), ty: T::I32, init: vec![W::i32_const(0)], mutable: true },
        );
        // A reference read is the reader's read.
        if uses.read || uses.assign {
            module.add_function(read_function(name));
            add_miss(module, name);
        }
        if uses.assign {
            module.add_function(resolve_function(name));
            module.add_function(reference_read_function(name));
            module.add_function(write_function(name));
        }
    }
    for name in const_names {
        const_function(module, name);
    }
    stats.names = names.len();
    stats
}

/// The locals that hold a reference resolved in the global environment:
/// `fs_global_resolve_binding`'s result (an assignment's reference, read and
/// written after its right-hand side; vendor/jawsm/src/lib.rs,
/// `assignment_reference`).
fn global_references(list: &[W], references: &mut BTreeSet<String>) {
    for pair in list.windows(2) {
        if let [W::Call(callee), W::LocalSet(local)] = pair
            && callee == RESOLVE
        {
            references.insert(local.to_string());
        }
    }
    for instruction in list {
        crate::late_cleanup::for_each_list(instruction, |nested| global_references(nested, references));
    }
}

struct Rewrite<'a> {
    names: &'a mut BTreeMap<i32, Uses>,
    references: &'a BTreeSet<String>,
    lexical: &'a BTreeSet<i32>,
    // Those of `lexical` declared `const` (`run`), and those read.
    consts: &'a BTreeSet<i32>,
    const_names: &'a mut BTreeSet<i32>,
    // None is the existing eager policy (all reads and assignments). Some
    // selects read names only; assignment-reference operations stay generic.
    reads: Option<&'a BTreeSet<i32>>,
    stats: &'a mut Stats,
    // Which read sites get the reader's hit inline (`inline_read`), whether
    // the current list is inside a loop, and whether any site was inlined.
    inline: Inline,
    in_loop: bool,
    inlined: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Inline {
    Off,
    Loops,
    All,
}

fn inline_policy() -> Inline {
    match std::env::var("FERROSCRIPT_GLOBAL_READ_INLINE").as_deref() {
        Ok("off") => Inline::Off,
        Ok("all") => Inline::All,
        _ => Inline::Loops,
    }
}

/// Instructions (about 2.5 bytes each) of a caller Wasmtime no longer
/// inlines a reader into: its sum-size threshold is 2,000 bytes.
pub(crate) const INLINE_CALLER_SIZE: usize = 700;

pub(crate) fn instruction_count(list: &[W]) -> usize {
    let mut count = list.len();
    for instruction in list {
        crate::late_cleanup::for_each_list(instruction, |nested| count += instruction_count(nested));
    }
    count
}

/// The function local of an inline read's value.
const INLINE_VALUE: &str = "$fs_global_inline_value";
const INLINE_LABEL: &str = "$fs_global_inline_hit";

/// The reader's hit at the site, the reader's call otherwise (which repeats
/// the test and takes the miss). Cranelift inlines nothing into a function
/// above its size threshold, so a loop's read in a large function pays the
/// reader's frame and stack check (about 20 instructions) on every hit.
fn inline_read(name: i32) -> [W; 2] {
    // src/encode.rs encodes every block as `[] -> []`: the value goes through
    // a local.
    [
        W::block(
            INLINE_LABEL,
            tarnik_ast::Signature::default(),
            vec![
                W::global_get(hit_epoch(name)),
                W::global_get(EPOCH),
                W::I32Eq,
                W::r#if(
                    vec![
                        W::global_get(record(name)),
                        W::struct_get("$Property", "$value"),
                        W::local_set(INLINE_VALUE),
                        W::br(INLINE_LABEL),
                    ],
                    None,
                ),
                W::call(format!("${}", reader(name))),
                W::local_set(INLINE_VALUE),
            ],
        ),
        W::local_get(INLINE_VALUE),
    ]
}

impl Rewrite<'_> {
    fn list(&mut self, list: &mut InstructionsList) {
        let mut out: Vec<W> = Vec::with_capacity(list.len());
        for instruction in std::mem::take(list) {
            match &instruction {
                W::Call(callee) if callee == READ => {
                    if let Some(&W::I32Const(name)) = out.last()
                        && self.consts.contains(&name)
                    {
                        out.pop();
                        out.push(W::call(format!("${}", const_reader(name))));
                        self.const_names.insert(name);
                        self.stats.const_sites += 1;
                        continue;
                    }
                    if let Some(&W::I32Const(name)) = out.last()
                        && name > 0
                        && !self.lexical.contains(&name)
                        && self.reads.is_none_or(|names| names.contains(&name))
                    {
                        out.pop();
                        if self.inline == Inline::All || (self.inline == Inline::Loops && self.in_loop) {
                            out.extend(inline_read(name));
                            self.inlined = true;
                            self.stats.inline_sites += 1;
                        } else {
                            out.push(W::call(format!("${}", reader(name))));
                        }
                        self.names.entry(name).or_default().read = true;
                        self.stats.sites += 1;
                        continue;
                    }
                }
                W::Call(callee) if callee == RESOLVE && self.reads.is_none() => {
                    if let Some(&W::I32Const(name)) = out.last()
                        && name > 0
                        && !self.lexical.contains(&name)
                    {
                        out.pop();
                        out.push(W::call(format!("${}", resolver(name))));
                        self.names.entry(name).or_default().assign = true;
                        self.stats.assignments += 1;
                        continue;
                    }
                }
                // `local.get $reference; i32.const name; call $fs_get_binding_reference`
                W::Call(callee) if callee == REFERENCE_GET && self.reads.is_none() => {
                    if let [.., W::LocalGet(reference), W::I32Const(name)] = out.as_slice()
                        && *name > 0
                        && !self.lexical.contains(name)
                        && self.references.contains(reference.as_str())
                    {
                        let name = *name;
                        out.pop();
                        out.push(W::call(format!("${}", reference_reader(name))));
                        self.names.entry(name).or_default().assign = true;
                        self.stats.assignments += 1;
                        continue;
                    }
                }
                // `local.get $reference; i32.const name; <value>; call
                // $fs_put_binding_reference`, the value a local read (that
                // numeric_locals may box, `local.get $n; call $fs_box_number`).
                W::Call(callee) if callee == REFERENCE_PUT && self.reads.is_none() => {
                    let at = (out.len().saturating_sub(4)..out.len().saturating_sub(1)).rev().find(|&at| {
                        at > 0
                            && matches!(&out[at], W::I32Const(name) if *name > 0 && !self.lexical.contains(name))
                            && matches!(&out[at - 1], W::LocalGet(reference) if self.references.contains(reference.as_str()))
                            && out[at + 1..].iter().all(|w| matches!(w, W::LocalGet(_) | W::Call(_)))
                    });
                    if let Some(at) = at
                        && let W::I32Const(name) = out.remove(at)
                    {
                        out.push(W::call(format!("${}", writer(name))));
                        self.names.entry(name).or_default().assign = true;
                        self.stats.assignments += 1;
                        continue;
                    }
                }
                _ => {}
            }
            let outer = self.in_loop;
            self.in_loop |= matches!(instruction, W::Loop { .. });
            crate::late_cleanup::for_each_list(&instruction, |nested| self.list(nested));
            self.in_loop = outer;
            out.push(instruction);
        }
        *list = out;
    }
}

fn miss(name: i32) -> String {
    format!("fs_global_miss_{name}")
}

/// The reader: only the hit, the record of a current hit epoch, and a
/// call of `miss_function` otherwise. With no value live across a call,
/// the reader saves no callee-saved registers (the miss function's frame
/// saves four), about a third of a hit that Wasmtime does not inline.
/// The hit is about 17 instructions.
fn read_function(name: i32) -> WatFunction {
    let mut function = WatFunction::new(reader(name));
    function.add_result(T::Anyref);
    function.set_body(vec![
        // A current hit epoch has a data property's record (`take_record`).
        W::global_get(hit_epoch(name)),
        W::global_get(EPOCH),
        W::I32Eq,
        W::r#if(vec![W::global_get(record(name)), W::struct_get("$Property", "$value"), W::Return], None),
        // Through a reference, which Wasmtime cannot inline: an inlined
        // miss brings back its frame's register saves.
        W::global_get(miss_ref(name)),
        W::CallRef(MISS_TYPE.into()),
    ]);
    function
}

/// The type of the miss functions, `() -> anyref`.
const MISS_TYPE: &str = "$fs_global_miss_type";

fn miss_ref(name: i32) -> String {
    format!("$fs_global_miss_ref_{name}")
}

/// The miss function and the reference the reader calls it through.
fn add_miss(module: &mut WatModule, name: i32) {
    if module.get_type_by_name(MISS_TYPE).is_none() {
        module.add_type(
            MISS_TYPE,
            T::Func {
                name: None,
                signature: Box::new(tarnik_ast::Signature { params: vec![], result: Some(T::Anyref) }),
            },
        );
    }
    module.globals.insert(
        miss_ref(name).into(),
        Global {
            name: miss_ref(name).into(),
            ty: T::r#ref(MISS_TYPE),
            init: vec![W::RefFunc(format!("${}", miss(name)).into())],
            mutable: false,
        },
    );
    module.add_function(miss_function(name));
}

/// Everything but the reader's hit: the runtime's read, and the refill of the
/// name's record after it.
fn miss_function(name: i32) -> WatFunction {
    let mut function = WatFunction::new(miss(name));
    function.add_result(T::Anyref);
    function.add_local_exact("$value", T::Anyref);
    function.add_local_exact("$record", T::ref_null("$Property"));
    function.set_body(vec![
        W::global_get(epoch(name)),
        W::global_get(EPOCH),
        W::I32Eq,
        W::r#if(
            vec![
                // No record in this epoch (a lexical binding, or a name the
                // cache does not hold): the runtime's read.
                W::global_get(record(name)),
                W::local_tee("$record"),
                W::ref_test(T::NullRef),
                W::r#if(vec![W::i32_const(name), W::return_call(READ)], None),
                W::local_get("$record"),
                W::struct_get("$Property", "$value"),
                W::local_tee("$value"),
                W::ref_test(T::r#ref("$AccessorMethod")),
                W::I32Eqz,
                W::r#if(vec![W::local_get("$value"), W::Return], None),
            ],
            None,
        ),
        W::i32_const(name),
        W::call(READ),
        // After the read, which fills the runtime's cache.
        W::local_set("$value"),
    ]);
    function.add_instructions(take_record(name));
    function.add_instruction(W::local_get("$value"));
    function
}

/// Take the runtime cache's record for the name in the current epoch, kept
/// only for a data property (null otherwise, so the reader's hit needs no
/// accessor test). A record never turns into an accessor in place without
/// an epoch change (`create_get_property` and siblings in
/// vendor/jawsm/src/wasm.rs bump it; other conversions replace the record).
/// Uses the function's `$record` local.
fn take_record(name: i32) -> Vec<W> {
    vec![
        W::i32_const(name),
        W::call("$fs_global_record"),
        W::local_tee("$record"),
        W::ref_test(T::NullRef),
        W::I32Eqz,
        W::r#if(
            vec![
                W::local_get("$record"),
                W::struct_get("$Property", "$value"),
                W::ref_test(T::r#ref("$AccessorMethod")),
                W::r#if(vec![W::ref_null(T::ref_null("$Property")), W::local_set("$record")], None),
            ],
            None,
        ),
        W::local_get("$record"),
        W::global_set(record(name)),
        W::global_get(EPOCH),
        W::global_set(epoch(name)),
        // The hit epoch: current only with a record.
        W::global_get(EPOCH),
        W::global_set(hit_epoch(name)),
        W::local_get("$record"),
        W::ref_test(T::NullRef),
        W::r#if(vec![W::i32_const(0), W::global_set(hit_epoch(name))], None),
    ]
}

/// `() -> (ref null $Scope)`: the reference of an assignment to the name.
/// A current object-backed record means the name resolves in the global
/// environment.
fn resolve_function(name: i32) -> WatFunction {
    let mut function = WatFunction::new(resolver(name));
    function.add_result(T::ref_null("$Scope"));
    function.set_body(vec![
        W::global_get(epoch(name)),
        W::global_get(EPOCH),
        W::I32Eq,
        W::r#if(
            vec![
                W::global_get(record(name)),
                W::ref_test(T::NullRef),
                W::I32Eqz,
                W::r#if(vec![W::global_get(GLOBAL_SCOPE), W::Return], None),
            ],
            None,
        ),
        W::i32_const(name),
        W::return_call(RESOLVE),
    ]);
    function
}

/// `(ref null $Scope) -> anyref`: a compound assignment's read of the name
/// through its reference: the reader's, for the global environment.
fn reference_read_function(name: i32) -> WatFunction {
    let mut function = WatFunction::new(reference_reader(name));
    function.add_param("$reference", &T::ref_null("$Scope"));
    function.add_result(T::Anyref);
    function.set_body(vec![
        W::local_get("$reference"),
        W::global_get(GLOBAL_SCOPE),
        W::RefEq,
        W::r#if(vec![W::return_call(format!("${}", reader(name)))], None),
        W::local_get("$reference"),
        W::i32_const(name),
        W::return_call(REFERENCE_GET),
    ]);
    function
}

/// `(ref null $Scope, anyref)`: PutValue of the name's reference. A current
/// record of a writable data property in the global environment takes the
/// value itself; anything else (accessors, read-only properties, lexical
/// bindings and TDZ, unresolvable references, strict-mode errors) is the
/// runtime's, after which the record is taken again.
fn write_function(name: i32) -> WatFunction {
    let mut function = WatFunction::new(writer(name));
    function.add_param("$reference", &T::ref_null("$Scope"));
    function.add_param("$value", &T::Anyref);
    function.add_local_exact("$record", T::ref_null("$Property"));
    // PROPERTY_WRITABLE (1) without PROPERTY_IS_GETTER (8) or _IS_SETTER (16).
    let writable_data = vec![
        W::local_get("$record"),
        W::struct_get("$Property", "$flags"),
        W::i32_const(25),
        W::I32And,
        W::i32_const(1),
        W::I32Eq,
        W::r#if(
            vec![
                W::local_get("$record"),
                W::struct_get("$Property", "$value"),
                W::ref_test(T::r#ref("$AccessorMethod")),
                W::I32Eqz,
                W::r#if(
                    vec![
                        W::local_get("$record"),
                        W::local_get("$value"),
                        W::struct_set("$Property", "$value"),
                        W::Return,
                    ],
                    None,
                ),
            ],
            None,
        ),
    ];
    function.set_body(vec![
        W::global_get(epoch(name)),
        W::global_get(EPOCH),
        W::I32Eq,
        W::r#if(
            vec![
                W::local_get("$reference"),
                W::global_get(GLOBAL_SCOPE),
                W::RefEq,
                W::r#if(
                    vec![
                        W::global_get(record(name)),
                        W::local_tee("$record"),
                        W::ref_test(T::NullRef),
                        W::I32Eqz,
                        W::r#if(writable_data, None),
                    ],
                    None,
                ),
                // The record is known for this epoch (null for a lexical
                // binding): the runtime's write, nothing to take again.
                W::local_get("$reference"),
                W::i32_const(name),
                W::local_get("$value"),
                W::return_call(REFERENCE_PUT),
            ],
            None,
        ),
        W::local_get("$reference"),
        W::i32_const(name),
        W::local_get("$value"),
        W::call(REFERENCE_PUT),
        // A write the runtime cached (fs_global_write_fill) has a record now.
    ]);
    function.add_instructions(take_record(name));
    function
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(loop_body: bool) -> WatModule {
        let mut module = WatModule::new();
        let mut function = WatFunction::new("fixture");
        let body = vec![
            W::i32_const(37), W::call(READ), W::Drop,
            W::i32_const(43), W::call(READ), W::Drop,
        ];
        function.add_instruction(if loop_body {
            W::r#loop("$again", vec![W::i32_const(1), W::r#if(body, None)])
        } else { W::block("$once", Default::default(), body) });
        function.add_instructions(vec![
            W::i32_const(37), W::call(READ), W::Drop,
            W::i32_const(41), W::call(READ), W::Drop,
            W::i32_const(37), W::call(RESOLVE), W::local_set("$reference"),
            W::local_get("$reference"), W::i32_const(37), W::call(REFERENCE_GET), W::Drop,
            W::local_get("$reference"), W::i32_const(37), W::local_get("$value"), W::call(REFERENCE_PUT),
        ]);
        module.add_function(function);
        module
    }

    #[test]
    fn deferred_records_select_loop_read_names_without_assignment_helpers() {
        let lexical = BTreeSet::from([43]);
        let mut deferred = fixture(true);
        let stats = loop_reads(&mut deferred, &lexical);
        assert_eq!((stats.names, stats.sites, stats.assignments), (1, 2, 0));
        assert_eq!(deferred.globals.len(), 4, "record, epoch, hit epoch and miss reference");
        assert_eq!(deferred.functions().len(), 3, "one original function, one reader and its miss");
        assert!(deferred.get_function(&reader(37)).is_some());
        assert!(deferred.get_function(&reader(41)).is_none());
        assert!(deferred.get_function(&reader(43)).is_none());
        let body = deferred.get_function("fixture").unwrap().body.borrow();
        for name in [RESOLVE, REFERENCE_GET, REFERENCE_PUT] {
            assert!(body.iter().any(|w| matches!(w, W::Call(callee) if callee == name)));
        }
        drop(body);

        // The eager API still handles cold reads and assignment references.
        let mut eager = fixture(true);
        let stats = run(&mut eager, None, &lexical, &BTreeSet::new());
        assert_eq!((stats.names, stats.sites, stats.assignments), (2, 3, 3));
        assert!(eager.get_function(&reader(41)).is_some());
        assert!(eager.get_function(&writer(37)).is_some());
        assert!(eager.get_function(&reader(43)).is_none());

        // A lexical `const` (43) takes its caching reader; the others keep
        // their records.
        let mut consts = fixture(true);
        let stats = run(&mut consts, None, &lexical, &BTreeSet::from([43]));
        assert_eq!((stats.names, stats.sites, stats.const_sites), (2, 3, 1));
        assert!(consts.get_function(&const_reader(43)).is_some());
        assert!(consts.globals.contains_key(format!("${}", const_reader(43)).as_str()));
        assert!(consts.get_function(&reader(43)).is_none());
    }

    #[test]
    fn promoted_records_share_straight_line_readers_without_assignment_helpers() {
        let mut module = fixture(false);
        let stats = hot_reads(&mut module, &BTreeSet::from([43]));
        assert_eq!((stats.names, stats.sites, stats.assignments), (2, 3, 0));
        assert_eq!(module.globals.len(), 8, "four globals per distinct read name");
        assert_eq!(module.functions().len(), 5, "one reader and miss shared across repeated sites");
        assert!(module.get_function(&reader(37)).is_some());
        assert!(module.get_function(&reader(41)).is_some());
        assert!(module.get_function(&reader(43)).is_none(), "lexical reads stay generic");
        assert!(module.get_function(&writer(37)).is_none(), "no assignment helpers");
    }

    #[test]
    fn deferred_records_without_loops_keep_generic_reads_and_no_roots() {
        let mut module = fixture(false);
        let stats = loop_reads(&mut module, &BTreeSet::new());
        assert_eq!((stats.names, stats.sites, stats.assignments), (0, 0, 0));
        assert!(module.globals.is_empty());
        assert_eq!(module.functions().len(), 1);
    }
}
