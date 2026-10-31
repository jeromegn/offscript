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
const EPOCH: &str = "$fs_global_read_epoch";

#[derive(Debug, Default)]
pub(crate) struct Stats {
    pub sites: usize,
    pub names: usize,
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

/// Whether a whole module or runtime has the runtime's record helper and
/// epoch (a unit asks its runtime's manifest).
pub(crate) fn available(module: &WatModule) -> bool {
    module.get_function("fs_global_record").is_some() && module.globals.contains_key(EPOCH)
}

/// Whether a runtime's manifest offers its units the helper and the epoch.
pub(crate) fn offered<F, G>(function: F, global: G) -> bool
where
    F: Fn(&str) -> bool,
    G: Fn(&str) -> bool,
{
    function("$fs_global_record") && global(EPOCH)
}

/// Rewrites the program's global reads. `program`: the functions that are
/// the program's own in a whole module or runtime (None: all of them, a
/// unit).
pub(crate) fn run(module: &mut WatModule, program: Option<&BTreeSet<String>>) -> Stats {
    let mut stats = Stats::default();
    let mut names = BTreeMap::<i32, usize>::new();
    for function in module.functions_mut() {
        // A whole program's own functions and their scalar bodies (as for
        // direct calls, src/call_protocol.rs).
        if program.is_some_and(|program| !program.contains(function.name.trim_start_matches("fs_scalar_body_"))) {
            continue;
        }
        stats.sites += rewrite(&mut function.body.borrow_mut(), &mut names);
    }
    for (&name, _) in &names {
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
        module.add_function(read_function(name));
    }
    stats.names = names.len();
    stats
}

fn rewrite(list: &mut InstructionsList, names: &mut BTreeMap<i32, usize>) -> usize {
    let mut rewritten = 0;
    let mut out = Vec::with_capacity(list.len());
    for instruction in std::mem::take(list) {
        if matches!(&instruction, W::Call(callee) if callee == READ)
            && let Some(&W::I32Const(name)) = out.last()
            && name > 0
        {
            out.pop();
            out.push(W::call(format!("${}", reader(name))));
            *names.entry(name).or_default() += 1;
            rewritten += 1;
            continue;
        }
        crate::late_cleanup::for_each_list(&instruction, |nested| rewritten += rewrite(nested, names));
        out.push(instruction);
    }
    *list = out;
    rewritten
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
