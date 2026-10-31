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
pub(crate) fn run(module: &mut WatModule, program: Option<&BTreeSet<String>>, lexical: &BTreeSet<i32>) -> Stats {
    let mut stats = Stats::default();
    let mut names = BTreeMap::<i32, Uses>::new();
    for function in module.functions_mut() {
        // A whole program's own functions and their scalar bodies (as for
        // direct calls, src/call_protocol.rs).
        if program.is_some_and(|program| !program.contains(function.name.trim_start_matches("fs_scalar_body_"))) {
            continue;
        }
        let mut references = BTreeSet::new();
        global_references(&function.body.borrow(), &mut references);
        let mut rewrite = Rewrite { names: &mut names, references: &references, lexical, stats: &mut stats };
        rewrite.list(&mut function.body.borrow_mut());
    }
    for (&name, uses) in &names {
        module.globals.insert(
            record(name),
            Global {
                name: record(name),
                ty: T::ref_null("$Property"),
                init: vec![W::ref_null(T::ref_null("$Property"))],
                mutable: true,
            },
        );
        // The runtime's epoch starts at 1 and only grows.
        module.globals.insert(
            epoch(name),
            Global { name: epoch(name), ty: T::I32, init: vec![W::i32_const(0)], mutable: true },
        );
        // A reference read is the reader's read.
        if uses.read || uses.assign {
            module.add_function(read_function(name));
        }
        if uses.assign {
            module.add_function(resolve_function(name));
            module.add_function(reference_read_function(name));
            module.add_function(write_function(name));
        }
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
            references.insert(local.clone());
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
    stats: &'a mut Stats,
}

impl Rewrite<'_> {
    fn list(&mut self, list: &mut InstructionsList) {
        let mut out: Vec<W> = Vec::with_capacity(list.len());
        for instruction in std::mem::take(list) {
            match &instruction {
                W::Call(callee) if callee == READ => {
                    if let Some(&W::I32Const(name)) = out.last()
                        && name > 0
                        && !self.lexical.contains(&name)
                    {
                        out.pop();
                        out.push(W::call(format!("${}", reader(name))));
                        self.names.entry(name).or_default().read = true;
                        self.stats.sites += 1;
                        continue;
                    }
                }
                W::Call(callee) if callee == RESOLVE => {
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
                W::Call(callee) if callee == REFERENCE_GET => {
                    if let [.., W::LocalGet(reference), W::I32Const(name)] = out.as_slice()
                        && *name > 0
                        && !self.lexical.contains(name)
                        && self.references.contains(reference)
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
                W::Call(callee) if callee == REFERENCE_PUT => {
                    let at = (out.len().saturating_sub(4)..out.len().saturating_sub(1)).rev().find(|&at| {
                        at > 0
                            && matches!(&out[at], W::I32Const(name) if *name > 0 && !self.lexical.contains(name))
                            && matches!(&out[at - 1], W::LocalGet(reference) if self.references.contains(reference))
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
            crate::late_cleanup::for_each_list(&instruction, |nested| self.list(nested));
            out.push(instruction);
        }
        *list = out;
    }
}

fn read_function(name: i32) -> WatFunction {
    let mut function = WatFunction::new(reader(name));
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
        W::i32_const(name),
        W::call("$fs_global_record"),
        W::global_set(record(name)),
        W::global_get(EPOCH),
        W::global_set(epoch(name)),
    ]);
    function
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
        W::i32_const(name),
        W::call("$fs_global_record"),
        W::global_set(record(name)),
        W::global_get(EPOCH),
        W::global_set(epoch(name)),
    ]);
    function
}
