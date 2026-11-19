//! Compiled global reads and writes share the global object's own data
//! property record per name in a unit. See docs/global-bindings.md.
//!
//! The pass runs after other consumers of `i32.const name; call $fs_global_get`
//! (including direct calls). A reader checks the active realm's epoch and
//! loads the record's live value. Its miss delegates to the runtime, then
//! takes the runtime cache's current data record, if any. Writers retain
//! the original assignment reference across RHS evaluation and check live
//! writability. The whole-program pass below uses three mutable globals hold the record and its epochs. A
//! name with a reader also has an immutable reference to its miss function.
mod linked;

// A multi-result runtime import leaves the JS value and the refreshed slot
// on the Wasm stack. Slots remain disposable roots in their own instance.
pub(crate) fn install_runtime(module: &mut WatModule) {
    crate::ecmascript::raw(module, "fs_binding_miss", &[("$name", T::I32), ("$cell", T::ref_null("$GlobalBindingRecord"))], Some(T::Anyref), &[],
        "local.get $name call $fs_global_get local.get $name local.get $cell call $fs_binding_remember");
    module.get_function_mut("fs_binding_miss").unwrap().add_result(T::ref_null("$GlobalBindingRecord"));
}

pub(crate) fn linked_script(module: &mut WatModule) -> Stats {
    linked::run(module, None)
}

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
    resolve: bool,
    reference_read: bool,
    write: bool,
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
    let key = module.data_address(name);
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
        W::r#if(vec![key, W::call(READ), W::global_set(&global)], None),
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

/// Promoted code shares records for reads across calls. A name also gets a
/// writer if its reference is resolved inside a loop in the promoted batch.
pub(crate) fn hot_reads(module: &mut WatModule, lexical: &BTreeSet<i32>) -> Stats {
    repeated_reads(module, lexical, true)
}

#[derive(Default)]
struct Selection {
    reads: BTreeSet<i32>,
    writes: BTreeSet<i32>,
}

fn repeated_reads(module: &mut WatModule, lexical: &BTreeSet<i32>, hot: bool) -> Stats {
    let mut selected = Selection::default();
    for function in module.functions() {
        collect_sites(&function.body.borrow(), false, hot, lexical, &mut selected);
    }
    if selected.reads.is_empty() && selected.writes.is_empty() { return Stats::default(); }
    linked::run(module, Some(&selected))
}

// A relocatable unit uses the linker's immutable data-address import.
// The numeric identity groups uses within this unit. Runtime lookup must
// receive the canonical linked operand, reconstructed with data_address.
fn binding_name(key: &W) -> Option<i32> {
    match key {
        W::I32Const(name) => Some(*name),
        W::GlobalGet(global) => global.strip_prefix("$fs_unit_data_")?.parse().ok(),
        _ => None,
    }
}

fn collect_sites(list: &[W], in_loop: bool, hot: bool, lexical: &BTreeSet<i32>, selected: &mut Selection) -> usize {
    let mut reads = 0;
    if hot || in_loop {
        for pair in list.windows(2) {
            if let [key, W::Call(callee)] = pair
                && (callee == READ || (hot && in_loop && callee == RESOLVE))
                && let Some(name) = binding_name(key)
                && name > 0 && (callee == READ || !lexical.contains(&name))
            {
                if callee == READ {
                    selected.reads.insert(name);
                    reads += 1;
                } else {
                    selected.writes.insert(name);
                }
            }
        }
    }
    for instruction in list {
        let nested_loop = in_loop || matches!(instruction, W::Loop { .. });
        crate::late_cleanup::for_each_list(instruction, |nested| reads += collect_sites(nested, nested_loop, hot, lexical, selected));
    }
    reads
}

/// Compile-time diagnostics only: potential generic reads before selection.
pub(crate) fn read_census(module: &WatModule, lexical: &BTreeSet<i32>) -> (usize, usize) {
    let mut selected = Selection::default();
    let sites = module.functions().into_iter().map(|function| {
        collect_sites(&function.body.borrow(), false, true, lexical, &mut selected)
    }).sum();
    (selected.reads.len(), sites)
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
                                if name.name == "fs_unit_binding_read" || name.name.starts_with("fs_loop_read_gB") || name.name.strip_prefix("fs_global_read_").is_some_and(|suffix| suffix.parse::<i32>().is_ok_and(|key| key > 0)) {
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

fn rewrite(module: &mut WatModule, program: Option<&BTreeSet<String>>, lexical: &BTreeSet<i32>, consts: &BTreeSet<i32>, selected: Option<&Selection>) -> Stats {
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
        if selected.is_none_or(|s| !s.writes.is_empty()) { global_references(&function.body.borrow(), &mut references); }
        // Units only: a whole module's size is part of the output budget.
        // Wasmtime inlines the reader itself into a caller below its size
        // threshold (`inlining_sum_size_threshold`): only larger callers.
        let inline = if program.is_some() || instruction_count(&function.body.borrow()) < INLINE_CALLER_SIZE {
            Inline::Off
        } else {
            inline_policy()
        };
        let mut rewrite = Rewrite { names: &mut names, references: &references, lexical, consts, const_names: &mut const_names, selected, stats: &mut stats, inline, in_loop: false, inlined: false };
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
        let key = module.data_address(name);
        // A reference read is the reader's read.
        if uses.read || uses.reference_read {
            module.add_function(read_function(name));
            add_miss(module, name, &key);
        }
        if uses.resolve { module.add_function(resolve_function(name, &key)); }
        if uses.reference_read { module.add_function(reference_read_function(name, &key)); }
        if uses.write { module.add_function(write_function(name, &key)); }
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
    // An eager unit can use every name. Deferred batches select repeated sites.
    selected: Option<&'a Selection>,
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
                    let key = out.last().and_then(binding_name);
                    if let Some(name) = key
                        && self.consts.contains(&name)
                    {
                        out.pop();
                        out.push(W::call(format!("${}", const_reader(name))));
                        self.const_names.insert(name);
                        self.stats.const_sites += 1;
                        continue;
                    }
                    if let Some(name) = key
                        && name > 0
                        && !self.lexical.contains(&name)
                        && self.selected.is_none_or(|s| s.reads.contains(&name))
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
                W::Call(callee) if callee == RESOLVE => {
                    if let Some(name) = out.last().and_then(binding_name)
                        && name > 0
                        && !self.lexical.contains(&name) && self.selected.is_none_or(|s| s.writes.contains(&name))
                    {
                        out.pop();
                        out.push(W::call(format!("${}", resolver(name))));
                        self.names.entry(name).or_default().resolve = true;
                        self.stats.assignments += 1;
                        continue;
                    }
                }
                // `local.get $reference; i32.const name; call $fs_get_binding_reference`
                W::Call(callee) if callee == REFERENCE_GET => {
                    if let [.., W::LocalGet(reference), key] = out.as_slice()
                        && let Some(name) = binding_name(key)
                        && name > 0
                        && !self.lexical.contains(&name)
                        && self.references.contains(reference.as_str())
                        && self.selected.is_none_or(|s| s.writes.contains(&name))
                    {
                        out.pop();
                        out.push(W::call(format!("${}", reference_reader(name))));
                        self.names.entry(name).or_default().reference_read = true;
                        self.stats.assignments += 1;
                        continue;
                    }
                }
                // `local.get $reference; i32.const name; <value>; call
                // $fs_put_binding_reference`, the value a local read (that
                // numeric_locals may box, `local.get $n; call $fs_box_number`).
                W::Call(callee) if callee == REFERENCE_PUT && !self.references.is_empty() => {
                    let key = (out.len().saturating_sub(4)..out.len().saturating_sub(1)).rev().find_map(|at| {
                        let name = binding_name(&out[at])?;
                        (at > 0 && name > 0 && !self.lexical.contains(&name)
                            && self.selected.is_none_or(|s| s.writes.contains(&name))
                            && matches!(&out[at - 1], W::LocalGet(reference) if self.references.contains(reference.as_str()))
                            && out[at + 1..].iter().all(|w| matches!(w, W::LocalGet(_) | W::Call(_))))
                            .then_some((at, name))
                    });
                    if let Some((at, name)) = key {
                        out.remove(at);
                        out.push(W::call(format!("${}", writer(name))));
                        self.names.entry(name).or_default().write = true;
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
fn add_miss(module: &mut WatModule, name: i32, key: &W) {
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
    module.add_function(miss_function(name, key));
}

/// Everything but the reader's hit: the runtime's read, and the refill of the
/// name's record after it.
fn miss_function(name: i32, key: &W) -> WatFunction {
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
                W::r#if(vec![key.clone(), W::return_call(READ)], None),
                W::local_get("$record"),
                W::struct_get("$Property", "$value"),
                W::local_tee("$value"),
                W::ref_test(T::r#ref("$AccessorMethod")),
                W::I32Eqz,
                W::r#if(vec![W::local_get("$value"), W::Return], None),
            ],
            None,
        ),
        key.clone(),
        W::call(READ),
        // After the read, which fills the runtime's cache.
        W::local_set("$value"),
    ]);
    function.add_instructions(take_record(name, key));
    function.add_instruction(W::local_get("$value"));
    function
}

/// Take the runtime cache's record for the name in the current epoch, kept
/// only for a data property (null otherwise, so the reader's hit needs no
/// accessor test). A record never turns into an accessor in place without
/// an epoch change (`create_get_property` and siblings in
/// vendor/jawsm/src/wasm.rs bump it; other conversions replace the record).
/// Uses the function's `$record` local.
fn take_record(name: i32, key: &W) -> Vec<W> {
    vec![
        key.clone(),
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
fn resolve_function(name: i32, key: &W) -> WatFunction {
    let mut function = WatFunction::new(resolver(name));
    function.add_result(T::ref_null("$Scope"));
    function.set_body(vec![
        W::global_get(hit_epoch(name)),
        W::global_get(EPOCH),
        W::I32Eq,
        W::r#if(vec![W::global_get(GLOBAL_SCOPE), W::Return], None),
        key.clone(),
        W::return_call(RESOLVE),
    ]);
    function
}

/// `(ref null $Scope) -> anyref`: a compound assignment's read of the name
/// through its reference: the reader's, for the global environment.
fn reference_read_function(name: i32, key: &W) -> WatFunction {
    let mut function = WatFunction::new(reference_reader(name));
    function.add_param("$reference", &T::ref_null("$Scope"));
    function.add_result(T::Anyref);
    function.set_body(vec![
        W::local_get("$reference"),
        W::global_get(GLOBAL_SCOPE),
        W::RefEq,
        W::r#if(vec![W::return_call(format!("${}", reader(name)))], None),
        W::local_get("$reference"),
        key.clone(),
        W::return_call(REFERENCE_GET),
    ]);
    function
}

/// `(ref null $Scope, anyref)`: PutValue of the name's reference. A current
/// record of a writable data property in the global environment takes the
/// value itself; anything else (accessors, read-only properties, lexical
/// bindings and TDZ, unresolvable references, strict-mode errors) is the
/// runtime's, after which the record is taken again.
fn write_function(name: i32, key: &W) -> WatFunction {
    let mut function = WatFunction::new(writer(name));
    function.add_param("$reference", &T::ref_null("$Scope"));
    function.add_param("$value", &T::Anyref);
    function.add_local_exact("$record", T::ref_null("$Property"));
    // A hit epoch proves this is still the same data property, as for the
    // reader. Read writability live and use the ordinary Wasm GC write barrier.
    let store_if_writable = vec![
        W::global_get(record(name)),
        W::local_tee("$record"),
        W::struct_get("$Property", "$flags"),
        W::i32_const(25), // WRITABLE without IS_GETTER or IS_SETTER
        W::I32And,
        W::i32_const(1),
        W::I32Eq,
        W::r#if(vec![
            W::local_get("$record"), W::local_get("$value"),
            W::struct_set("$Property", "$value"), W::Return,
        ], None),
    ];
    function.set_body(vec![
        W::global_get(hit_epoch(name)), W::global_get(EPOCH), W::I32Eq,
        W::r#if(vec![
            W::local_get("$reference"), W::global_get(GLOBAL_SCOPE), W::RefEq,
            W::r#if(store_if_writable, None),
        ], None),
        W::global_get(epoch(name)), W::global_get(EPOCH), W::I32Eq,
        W::r#if(vec![
            W::local_get("$reference"), key.clone(), W::local_get("$value"),
            W::return_call(REFERENCE_PUT),
        ], None),
        W::local_get("$reference"),
        key.clone(),
        W::local_get("$value"),
        W::call(REFERENCE_PUT),
        // An originally missing reference may just have created a property.
        // Let the first resolved access fill its record. Memoizing the empty
        // read cache now would send every later read to the runtime.
        W::local_get("$reference"), W::ref_test(T::NullRef),
        W::r#if(vec![W::Return], None),
        // A write the runtime cached (fs_global_write_fill) has a record now.
    ]);
    function.add_instructions(take_record(name, key));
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
        // Both 37 (object property) and 43 (lexical slot) occur in the loop.
        // The second occurrence of 37 reuses its record; the cold 41 gets none.
        assert_eq!((stats.names, stats.sites, stats.assignments), (2, 3, 0));
        assert_eq!(deferred.globals.len(), 2, "one disposable slot per selected name");
        assert_eq!(deferred.functions().len(), 2, "one original function and one fast read");
        assert!(deferred.get_function("fs_unit_binding_read").is_some());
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
        // Promotion includes the straight-line read of 41 as well.
        assert_eq!((stats.names, stats.sites, stats.assignments), (3, 4, 0));
        assert_eq!(module.globals.len(), 3);
        assert_eq!(module.functions().len(), 2);
        assert!(module.get_function("fs_unit_binding_read").is_some());
        assert!(module.get_function("fs_unit_binding_put").is_none());

    }

    #[test]
    fn promoted_loop_writer_uses_no_reader_or_miss_reference() {
        let mut module = WatModule::new();
        let mut function = WatFunction::new("write_only");
        function.add_instruction(W::r#loop("$again", vec![
            W::i32_const(37), W::call(RESOLVE), W::local_set("$reference"),
            W::local_get("$reference"), W::i32_const(37), W::local_get("$value"), W::call(REFERENCE_PUT),
        ]));
        module.add_function(function);
        let stats = hot_reads(&mut module, &BTreeSet::new());
        assert_eq!((stats.names, stats.sites, stats.assignments), (1, 0, 2));
        assert_eq!(module.globals.len(), 1);
        assert_eq!(module.functions().len(), 2);
        assert!(module.get_function("fs_unit_binding_resolve").is_some());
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
