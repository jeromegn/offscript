//! Reuse same-typed slots for large functions' basic-block-local temporaries.
//!
//! This is deliberately not whole-function register allocation. A candidate's
//! first access must write it and every access must be in one straight-line
//! region. Values spanning control flow, handlers or loop edges keep their own
//! slots, as do parameters and locals whose initial zero/null can be read.
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use tarnik_ast::{InstructionsList, WatFunction, WatInstruction as W, WatModule};

// Leave ordinary functions byte-identical, including the small benchmark paths.
const MIN_LOCALS: usize = 16_384;

#[derive(Debug, Default)]
pub(crate) struct Stats {
    pub functions: usize,
    pub removed: usize,
}
#[derive(Default)]
struct Use {
    region: Option<usize>,
    first: usize,
    last: usize,
    initialized: bool,
    shared: bool,
}
struct Scan<'a> {
    index: HashMap<&'a str, usize>,
    uses: Vec<Use>,
    region: usize,
    position: usize,
    opaque: bool,
}
impl Scan<'_> {
    fn access(&mut self, name: &str, write: bool) {
        if let Some(&index) = self.index.get(name) {
            let usage = &mut self.uses[index];
            match usage.region {
                None => {
                    usage.region = Some(self.region);
                    usage.first = self.position;
                    usage.initialized = write;
                }
                Some(region) if region != self.region => usage.shared = true,
                _ => {}
            }
            usage.last = self.position;
        }
        self.position += 1;
    }
    fn list(&mut self, list: &[W]) {
        self.region += 1;
        for instruction in list {
            match instruction {
                W::LocalGet(name) => self.access(name, false),
                W::LocalSet(name) | W::LocalTee(name) => self.access(name, true),
                W::Block { instructions, .. } | W::Loop { instructions, .. } => {
                    self.list(&instructions.borrow());
                    self.region += 1;
                }
                W::If { then, r#else } => {
                    self.list(&then.borrow());
                    if let Some(arm) = r#else {
                        self.list(&arm.borrow());
                    }
                    self.region += 1;
                }
                W::Try {
                    try_block,
                    catches,
                    catch_all,
                } => {
                    self.list(&try_block.borrow());
                    for (_, arm) in catches {
                        self.list(&arm.borrow());
                    }
                    if let Some(arm) = catch_all {
                        self.list(&arm.borrow());
                    }
                    self.region += 1;
                }
                W::Br(_) | W::BrIf(_) | W::Return | W::ReturnCall(_) | W::Throw(_) => {
                    self.region += 1;
                }
                // Raw code can access locals not represented in this tree.
                W::Identifier(_) | W::Local { .. } | W::Log | W::Ref(_) | W::Type(_) => {
                    self.opaque = true
                }
                _ => {}
            }
        }
    }
}
#[derive(Default)]
struct Pool {
    region: Option<usize>,
    slots: Vec<usize>,
    active: BinaryHeap<Reverse<(usize, usize)>>,
    free: Vec<usize>,
    next: usize,
}
impl Pool {
    fn assign(&mut self, local: usize, region: usize, first: usize, last: usize, final_pass: bool) -> usize {
        if self.region != Some(region) {
            self.region = Some(region);
            // Do not introduce aliases across control-flow boundaries. This
            // also keeps later outlining from treating independent chunks as
            // sharing a non-defaultable temporary.
            if !final_pass { self.slots.clear(); }
            self.active.clear();
            self.free.clear();
            self.next = 0;
        }
        while self
            .active
            .peek()
            .is_some_and(|Reverse((end, _))| *end < first)
        {
            self.free.push(self.active.pop().unwrap().0.1);
        }
        let slot = if let Some(slot) = self.free.pop() {
            slot
        } else if self.next < self.slots.len() {
            let slot = self.next;
            self.next += 1;
            slot
        } else {
            self.slots.push(local);
            self.next += 1;
            self.slots.len() - 1
        };
        self.active.push(Reverse((last, slot)));
        self.slots[slot]
    }
}
fn rewrite(list: &mut InstructionsList, replacements: &HashMap<&str, &str>) {
    for instruction in list {
        match instruction {
            W::LocalGet(name) | W::LocalSet(name) | W::LocalTee(name) => {
                if let Some(&replacement) = replacements.get(name.as_str()) {
                    *name = replacement.to_owned().into();
                }
            }
            W::Block { instructions, .. } | W::Loop { instructions, .. } => {
                rewrite(&mut instructions.borrow_mut(), replacements)
            }
            W::If { then, r#else } => {
                rewrite(&mut then.borrow_mut(), replacements);
                if let Some(arm) = r#else {
                    rewrite(&mut arm.borrow_mut(), replacements);
                }
            }
            W::Try {
                try_block,
                catches,
                catch_all,
            } => {
                rewrite(&mut try_block.borrow_mut(), replacements);
                for (_, arm) in catches {
                    rewrite(&mut arm.borrow_mut(), replacements);
                }
                if let Some(arm) = catch_all {
                    rewrite(&mut arm.borrow_mut(), replacements);
                }
            }
            _ => {}
        }
    }
}
/// As [`run_final`], for one function that outlining made, whatever its size:
/// each piece of a large function has fewer locals than `run_final` asks for.
pub(crate) fn compact(function: &mut WatFunction) -> usize { compact_mode(function, true) }
fn compact_mode(function: &mut WatFunction, final_pass: bool) -> usize {
    let names: Vec<_> = function.locals.keys().map(|name| name.as_str()).collect();
    let mut scan = Scan {
        index: names.iter().enumerate().map(|(i, &n)| (n, i)).collect(),
        uses: (0..names.len()).map(|_| Use::default()).collect(),
        region: 0,
        position: 0,
        opaque: false,
    };
    scan.list(&function.body.borrow());
    if scan.opaque {
        return 0;
    }
    let mut candidates: Vec<_> = scan
        .uses
        .iter()
        .enumerate()
        .filter(|(i, u)| {
            names[*i] != crate::call_protocol::LEVEL
                && u.region.is_some()
                && u.initialized
                && !u.shared
        })
        .map(|(i, u)| (u.region.unwrap(), u.first, i))
        .collect();
    candidates.sort_unstable();
    let mut types = Vec::new();
    let mut pools: Vec<Pool> = Vec::new();
    let mut keep: Vec<_> = scan
        .uses
        .iter()
        .enumerate()
        .map(|(i, u)| {
            names[i] == crate::call_protocol::LEVEL
                || (u.region.is_some() && (!u.initialized || u.shared))
        })
        .collect();
    let mut replacements = HashMap::new();
    for (region, first, local) in candidates {
        let ty = &function.locals[tarnik_ast::NameText::new(names[local])];
        // Large generated functions use few distinct types. Intern borrowed
        // types once instead of allocating a textual type key for every local.
        let kind = types.iter().position(|&t| t == ty).unwrap_or_else(|| {
            types.push(ty);
            pools.push(Pool::default());
            types.len() - 1
        });
        let slot = pools[kind].assign(local, region, first, scan.uses[local].last, final_pass);
        keep[slot] = true;
        if slot != local {
            replacements.insert(names[local], names[slot]);
        }
    }
    let removed = keep.iter().filter(|&&retain| !retain).count();
    if removed == 0 {
        return 0;
    }
    // Instruction lists can be shared by earlier compiler transformations.
    // Detach before renaming, so another function's local names cannot change.
    let mut body = crate::call_arguments::detach(&function.body.borrow());
    rewrite(&mut body, &replacements);
    drop(replacements);
    drop(scan);
    drop(names);
    drop(types);
    function.set_body(body);
    let mut index = 0;
    function.locals.retain(|_, _| {
        let retain = keep[index];
        index += 1;
        retain
    });
    removed
}
pub(crate) fn run(module: &mut WatModule) -> Stats { run_mode(module, false) }
/// After outlining, distinct regions can reuse slots too: eligible values are
/// initialized and consumed wholly inside one region. Do not do this before
/// outlining, which would interpret aliases as shared chunk inputs/outputs.
pub(crate) fn run_final(module: &mut WatModule) -> Stats { run_mode(module, true) }
fn run_mode(module: &mut WatModule, final_pass: bool) -> Stats {
    let names: Vec<_> = module
        .functions()
        .into_iter()
        .filter(|f| f.locals.len() >= (if final_pass { 1024 } else { MIN_LOCALS }) && !module.is_frozen(&f.name))
        .map(|f| f.name.clone())
        .collect();
    let mut stats = Stats::default();
    for name in names {
        let function = module.get_function_mut(&name).unwrap();
        let before = function.locals.len();
        let removed = compact_mode(function, final_pass);
        if removed != 0 && std::env::var_os("OFFSCRIPT_SPLIT_DEBUG").is_some() {
            eprintln!("local slots: {name}: {before} -> {}", function.locals.len());
        }
        stats.functions += usize::from(removed != 0);
        stats.removed += removed;
    }
    stats
}

#[cfg(test)]
mod tests {
    use super::*;
    use tarnik_ast::WasmType as T;
    #[test]
    fn final_pass_shares_slots_across_regions_after_outlining() {
        let mut f = function(vec![], &[("$sum", T::I32)]);
        let mut body = vec![W::i32_const(0), W::local_set("$sum")];
        for i in 1..=20 {
            let name = format!("$box{i}");
            f.add_local_exact(&name, T::r#ref("$Box"));
            body.extend([W::local_get("$flag"), W::r#if(vec![
                W::i32_const(i), W::StructNew("$Box".into()), W::local_set(&name),
                W::local_get("$sum"), W::local_get(&name), W::StructGet("$Box".into(), "$value".into()),
                W::I32Add, W::local_set("$sum"),
            ], None)]);
        }
        body.push(W::local_get("$sum")); f.set_body(body);
        let mut early = f.clone(); compact_mode(&mut early, false);
        assert_eq!(early.locals.len(), 21, "regions stay independent before outlining");
        assert_eq!(compact_mode(&mut f, true), 19);
        assert_eq!(f.locals.len(), 2);
        assert_eq!(execute(f.clone(), 0), 0);
        assert_eq!(execute(f, 1), 210);
    }
    fn function(body: Vec<W>, locals: &[(&str, T)]) -> WatFunction {
        let mut f = WatFunction::new("f");
        f.add_param("$flag", &T::I32);
        f.add_result(T::I32);
        for (name, ty) in locals {
            f.add_local_exact(*name, ty.clone());
        }
        f.set_body(body);
        f
    }
    fn execute(f: WatFunction, flag: i32) -> i32 {
        let mut module = WatModule::new();
        module.add_type(
            "$Box",
            T::Struct(vec![tarnik_ast::StructField {
                name: Some("$value".into()),
                ty: T::I32,
                mutable: false,
            }]),
        );
        module.add_type(
            "$ETy",
            T::Func {
                name: None,
                signature: Box::new(tarnik_ast::Signature {
                    params: vec![(None, T::I32)],
                    result: None,
                }),
            },
        );
        module
            .tags
            .insert("$InternalException".into(), "$ETy".into());
        module.add_export("f", "func", "$f");
        module.add_function(f);
        let text = crate::exceptions::modernize(&module.to_string()).unwrap();
        let mut config = wasmtime::Config::new();
        config
            .wasm_exceptions(true)
            .wasm_gc(true)
            .wasm_function_references(true);
        let engine = wasmtime::Engine::new(&config).unwrap();
        let module = wasmtime::Module::new(&engine, wat::parse_str(&text).unwrap()).unwrap();
        let mut store = wasmtime::Store::new(&engine, ());
        let instance = wasmtime::Instance::new(&mut store, &module, &[]).unwrap();
        instance
            .get_typed_func::<i32, i32>(&mut store, "f")
            .unwrap()
            .call(&mut store, flag)
            .unwrap()
    }
    #[test]
    fn reuses_exact_types_without_changing_values_already_on_the_operand_stack() {
        let mut f = function(
            vec![
                W::i32_const(42),
                W::local_set("$a"),
                W::local_get("$a"),
                W::F64Const(6.25),
                W::local_set("$float"),
                W::local_get("$float"),
                W::I32TruncF64S,
                W::i32_const(7),
                W::local_set("$b"),
                W::local_get("$b"),
                W::I32Add,
                W::I32Add,
            ],
            &[
                ("$a", T::I32),
                ("$float", T::F64),
                ("$b", T::I32),
                ("$unused", T::I32),
            ],
        );
        assert_eq!(execute(f.clone(), 0), 55);
        assert_eq!(compact(&mut f), 2);
        assert_eq!(f.params.len(), 1);
        assert_eq!(execute(f, 0), 55);
    }
    #[test]
    fn preserves_zero_initialization_and_values_shared_across_loop_and_branch_edges() {
        let mut f = function(
            vec![
                W::i32_const(3),
                W::local_set("$shared"),
                W::block(
                    "$done",
                    Default::default(),
                    vec![W::r#loop(
                        "$again",
                        vec![
                            W::local_get("$shared"),
                            W::I32Eqz,
                            W::BrIf("$done".into()),
                            W::i32_const(1),
                            W::local_set("$temp"),
                            W::local_get("$shared"),
                            W::local_get("$temp"),
                            W::I32Sub,
                            W::local_set("$shared"),
                            W::Br("$again".into()),
                        ],
                    )],
                ),
                W::local_get("$flag"),
                W::r#if(
                    vec![
                        W::i32_const(41),
                        W::local_set("$left"),
                        W::local_get("$left"),
                        W::local_set("$shared"),
                    ],
                    Some(vec![
                        W::i32_const(42),
                        W::local_set("$right"),
                        W::local_get("$right"),
                        W::local_set("$shared"),
                    ]),
                ),
                W::i32_const(7),
                W::local_set("$other"),
                W::local_get("$other"),
                W::Drop,
                W::i32_const(8),
                W::local_set("$other2"),
                W::local_get("$other2"),
                W::Drop,
                W::local_get("$zero"),
                W::local_get("$shared"),
                W::I32Add,
            ],
            &[
                ("$shared", T::I32),
                ("$temp", T::I32),
                ("$left", T::I32),
                ("$right", T::I32),
                ("$zero", T::I32),
                ("$other", T::I32),
                ("$other2", T::I32),
            ],
        );
        assert!(compact(&mut f) > 0);
        assert!(f.locals.contains_key(tarnik_ast::NameText::new("$shared")) && f.locals.contains_key(tarnik_ast::NameText::new("$zero")));
        assert_eq!(execute(f.clone(), 0), 42);
        assert_eq!(execute(f, 1), 41);
    }
    #[test]
    fn nonnullable_gc_references_keep_stack_values_and_exact_types() {
        let mut f = function(
            vec![
                W::i32_const(20),
                W::StructNew("$Box".into()),
                W::local_set("$a"),
                W::local_get("$a"),
                W::i32_const(22),
                W::StructNew("$Box".into()),
                W::local_set("$b"),
                W::local_get("$b"),
                W::StructGet("$Box".into(), "$value".into()),
                W::local_set("$number"),
                W::StructGet("$Box".into(), "$value".into()),
                W::local_get("$number"),
                W::I32Add,
            ],
            &[
                ("$a", T::r#ref("$Box")),
                ("$b", T::r#ref("$Box")),
                ("$number", T::I32),
            ],
        );
        assert_eq!(compact(&mut f), 1);
        assert_eq!(execute(f, 0), 42);
    }
    #[test]
    fn exceptions_observe_mutations_before_the_throw() {
        let mut f = function(
            vec![
                W::i32_const(5),
                W::local_set("$shared"),
                W::r#try(
                    vec![
                        W::i32_const(20),
                        W::local_set("$a"),
                        W::local_get("$a"),
                        W::local_set("$shared"),
                        W::i32_const(0),
                        W::Throw("$InternalException".into()),
                    ],
                    vec![(
                        "$InternalException".into(),
                        vec![
                            W::Drop,
                            W::i32_const(22),
                            W::local_set("$b"),
                            W::local_get("$shared"),
                            W::local_get("$b"),
                            W::local_set("$c"),
                            W::local_get("$c"),
                            W::I32Add,
                            W::local_set("$shared"),
                        ],
                    )],
                    None,
                ),
                W::local_get("$shared"),
            ],
            &[
                ("$shared", T::I32),
                ("$a", T::I32),
                ("$b", T::I32),
                ("$c", T::I32),
            ],
        );
        assert_eq!(compact(&mut f), 2);
        assert_eq!(execute(f, 0), 42);
    }
    #[test]
    fn landing_pad_bookkeeping_survives_even_without_an_explicit_read_yet() {
        let mut f = function(
            vec![
                W::i32_const(1),
                W::local_set(crate::call_protocol::LEVEL),
                W::i32_const(20),
                W::local_set("$a"),
                W::local_get("$a"),
                W::i32_const(22),
                W::local_set("$b"),
                W::local_get("$b"),
                W::I32Add,
            ],
            &[
                (crate::call_protocol::LEVEL, T::I32),
                ("$a", T::I32),
                ("$b", T::I32),
            ],
        );
        assert_eq!(compact(&mut f), 1);
        assert!(f.locals.contains_key(tarnik_ast::NameText::new(crate::call_protocol::LEVEL)));
        assert_eq!(execute(f, 0), 42);
    }
    #[test]
    fn raw_code_is_untouched_and_shared_instruction_trees_are_detached() {
        let mut opaque = function(
            vec![W::Identifier(
                "i32.const 42 local.set $a local.get $a".into(),
            )],
            &[("$a", T::I32), ("$b", T::I32)],
        );
        assert_eq!(compact(&mut opaque), 0);
        assert_eq!(execute(opaque, 0), 42);
        let mut f = function(
            vec![
                W::block(
                    "$block",
                    Default::default(),
                    vec![
                        W::i32_const(20),
                        W::local_set("$a"),
                        W::local_get("$a"),
                        W::i32_const(22),
                        W::local_set("$b"),
                        W::local_get("$b"),
                        W::I32Add,
                        W::local_set("$sum"),
                    ],
                ),
                W::local_get("$sum"),
            ],
            &[("$a", T::I32), ("$b", T::I32), ("$sum", T::I32)],
        );
        let original = f.clone();
        let before = original.to_string();
        assert_eq!(compact(&mut f), 1);
        assert_eq!(original.to_string(), before);
        assert_eq!(execute(f, 0), 42);
        assert_eq!(execute(original, 0), 42);
    }
}
