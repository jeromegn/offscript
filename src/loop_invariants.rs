//! Loop-invariant Number operands (docs/loop-invariant-numbers.md).
//!
//! `numeric_locals` keeps `i` of `for (let i = 0; i < n; i++)` in an f64
//! local, but `n` (a parameter, or a local that also takes other values)
//! stays a reference. Each `i < n` then calls `$fs_unboxed_less_than_1`,
//! which tests `n` for a Number, unboxes it, compares, boxes the Boolean as
//! an `i31` and hands it to a caller that unpacks it again: on every
//! iteration, for a value that cannot change inside the loop.
//!
//! This pass finds calls to those helpers inside a loop whose tested operand
//! is a read of a local the loop never writes. Before the loop it tests the
//! local once, through a small helper of its own, and keeps the result in
//! two new locals, a flag and the f64. The call site becomes
//!
//! ```wat
//! local.get $n_ok
//! if   local.get $i  local.get $n_num  f64.lt  i32.eqz  br_if $exit
//! else local.get $i  local.get $n  call $fs_unboxed_less_than_1
//!      i31.get_u  i32.eqz  br_if $exit
//! end
//! ```
//!
//! The first arm is exactly the helper's own fast path, and the second the
//! original call, so nothing observable changes: a local is only written by
//! `local.set`/`local.tee`, a Number's value is immutable, and the test runs
//! on every entry to the loop because a Wasm `loop` is only entered from the
//! instruction before it. The loop body is not duplicated.
use crate::name_collections::{NameMap, NameSet};
use tarnik_ast::{InstructionsList, Name, WasmType as T, WatFunction, WatInstruction as W};

pub(crate) fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("FERROSCRIPT_LOOP_INVARIANTS").is_none_or(|v| v != "0"))
}

/// `FERROSCRIPT_LOOP_INVARIANT_STATS=1` prints one line per function with a
/// candidate call to stderr.
fn stats() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("FERROSCRIPT_LOOP_INVARIANT_STATS").is_some())
}

/// Empty by default, so turning the pass off is what changes a cache key.
pub(crate) fn cache_tag() -> &'static str {
    if enabled() { "" } else { "-no-loop-invariants" }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Stats {
    /// Locals tested before a loop.
    pub locals: usize,
    /// Helper calls given an unboxed arm.
    pub sites: usize,
}

/// More sites than this in one function are left alone: each adds a second
/// arm of about ten Cranelift values to a body Wasmtime inlines helpers into
/// only while it stays under its size budget (docs/loop-first-inlining.md).
const MAX_SITES: usize = 24;

/// The test before a loop, in a unit: the unit's own function, which
/// Wasmtime inlines where the caller has room.
pub(crate) const UNIT_TEST: &str = "$fs_local_number_test";
/// The same in a whole module, where no name is the runtime's.
pub(crate) const MODULE_TEST: &str = "$fs_number_test";

const FLAG: &str = "$fs_inv_ok";
const NUMBER: &str = "$fs_inv_num";
const TEMP_F64: &str = "$fs_inv_f64";
const TEMP_I32: &str = "$fs_inv_i32";

/// `anyref -> (f64, i32)`: a Number's value and 1, or 0.0 and 0. Called
/// before the loop rather than expanded there: `ref.test`, `ref.cast` and
/// `struct.get` of the Number type are about 100 Cranelift values, and a call
/// outside the loop is the last thing Wasmtime's loop-first inlining spends
/// a large caller's budget on.
pub(crate) fn number_test(name: &str) -> WatFunction {
    let mut function = WatFunction::new(name.trim_start_matches('$'));
    function.add_param("$value", &T::Anyref);
    function.results = vec![T::F64, T::I32];
    function.add_instructions(vec![
        W::local_get("$value"),
        W::ref_test(T::r#ref("$Number")),
        W::r#if(
            vec![
                W::local_get("$value"),
                W::ref_cast(T::r#ref("$Number")),
                W::struct_get("$Number", "$value"),
                W::I32Const(1),
                W::Return,
            ],
            None,
        ),
        W::F64Const(0.0),
        W::I32Const(0),
    ]);
    function
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// An `i31` Boolean.
    Compare,
    /// An f64.
    Number,
}

struct Helper {
    operation: W,
    kind: Kind,
    /// The tested operand is the first one (mask 2); otherwise the second.
    tested_first: bool,
}

/// `$fs_unboxed_{op}_{mask}` (numeric_locals.rs `helper`), or a unit's copy
/// `$fs_local_fs_unboxed_{op}_{mask}`, with exactly one f64 operand.
/// `$add` is left out: its result is boxed either way.
fn helper(name: &str) -> Option<Helper> {
    let name = name.strip_prefix("$fs_local_").or_else(|| name.strip_prefix('$'))?;
    let (source, mask) = name.strip_prefix("fs_unboxed_")?.rsplit_once('_')?;
    let tested_first = match mask {
        "1" => false,
        "2" => true,
        _ => return None,
    };
    let (operation, kind) = match source {
        "less_than" => (W::F64Lt, Kind::Compare),
        "less_than_or_equal" => (W::F64Le, Kind::Compare),
        "greater_than" => (W::F64Gt, Kind::Compare),
        "greater_than_or_equal" => (W::F64Ge, Kind::Compare),
        "strict_equal" | "loose_equal" => (W::F64Eq, Kind::Compare),
        "strict_not_equal" | "loose_not_equal" => (W::F64Ne, Kind::Compare),
        "sub" => (W::F64Sub, Kind::Number),
        "mul" => (W::F64Mul, Kind::Number),
        "div" => (W::F64Div, Kind::Number),
        _ => return None,
    };
    debug_assert_eq!(crate::numeric_locals::operation(&format!("${source}")), Some(operation.clone()));
    Some(Helper { operation, kind, tested_first })
}

/// A single instruction that leaves one value, takes none and can be
/// repeated in both arms.
fn repeatable(w: &W) -> bool {
    matches!(w, W::LocalGet(_) | W::F64Const(_))
}

fn contains_site(list: &[W]) -> bool {
    list.iter().any(|w| {
        let mut nested = false;
        crate::late_cleanup::for_each_list(w, |list| nested |= contains_site(list));
        nested || matches!(w, W::Call(name) if helper(name).is_some())
    })
}

/// The locals `list` writes, and whether it has instructions this pass
/// cannot read (raw text, slot-addressed locals).
fn writes(list: &[W], written: &mut NameSet) -> bool {
    let mut opaque = false;
    for w in list {
        match w {
            W::LocalSet(name) | W::LocalTee(name) => {
                written.insert(name.clone());
            }
            W::Identifier(_) | W::LocalSetSlot(_) | W::LocalTeeSlot(_) | W::LocalGetSlot(_) => opaque = true,
            _ => crate::late_cleanup::for_each_list(w, |list| opaque |= writes(list, written)),
        }
    }
    opaque
}

struct Pass<'a> {
    /// The helper that tests a local (`UNIT_TEST` or `MODULE_TEST`).
    test: &'a str,
    /// The flag and f64 locals of each tested local.
    locals: NameMap<(Name, Name)>,
    added: Vec<(Name, T)>,
    /// Locals an enclosing loop already tests: their remaining calls are the
    /// general arms of rewritten sites.
    active: NameSet,
    temp_f64: bool,
    temp_i32: bool,
    stats: Stats,
}

impl Pass<'_> {
    fn pair(&mut self, local: &Name) -> (Name, Name) {
        if let Some(pair) = self.locals.get(local) {
            return pair.clone();
        }
        let index = self.locals.len();
        let pair: (Name, Name) = (format!("{FLAG}_{index}").into(), format!("{NUMBER}_{index}").into());
        self.added.push((pair.0.clone(), T::I32));
        self.added.push((pair.1.clone(), T::F64));
        self.locals.insert(local.clone(), pair.clone());
        pair
    }

    /// Give the sites of `list` (a loop's body, with its nested lists) whose
    /// tested local is not in `written` an unboxed arm, and record those
    /// locals in `tested`.
    fn rewrite(&mut self, list: &mut InstructionsList, written: &NameSet, tested: &mut Vec<Name>) {
        for w in list.iter() {
            crate::late_cleanup::for_each_list(w, |nested| self.rewrite(nested, written, tested));
        }
        if !list.iter().any(|w| matches!(w, W::Call(name) if helper(name).is_some())) {
            return;
        }
        let input = std::mem::take(list);
        let mut output: InstructionsList = Vec::with_capacity(input.len() + 8);
        let mut at = 0;
        while at < input.len() {
            let w = &input[at];
            at += 1;
            let site = match w {
                W::Call(name) if self.stats.sites < MAX_SITES => helper(name).and_then(|helper| {
                    let [.., first, second] = output.as_slice() else { return None };
                    let local = match if helper.tested_first { first } else { second } {
                        W::LocalGet(local) => local.clone(),
                        _ => return None,
                    };
                    // With the tested operand first, the other one must be
                    // repeatable: nothing says where a longer one starts.
                    if helper.tested_first && !repeatable(second) {
                        return None;
                    }
                    (!written.contains(&local) && !self.active.contains(&local)).then_some((helper, local))
                }),
                _ => None,
            };
            let Some((helper, local)) = site else {
                output.push(w.clone());
                continue;
            };
            let (flag, number) = self.pair(&local);
            if !tested.contains(&local) {
                tested.push(local.clone());
            }
            self.stats.sites += 1;
            let second = output.pop().unwrap();
            // The other operand: repeated in both arms, or evaluated once
            // into the temporary when it is a longer expression.
            let other = if helper.tested_first {
                output.pop();
                second
            } else if output.last().is_some_and(repeatable) {
                output.pop().unwrap()
            } else {
                self.temp_f64 = true;
                output.push(W::local_set(TEMP_F64));
                W::local_get(TEMP_F64)
            };
            let (mut fast, mut general) = if helper.tested_first {
                (vec![W::local_get(&number), other.clone()], vec![W::local_get(&local), other])
            } else {
                (vec![other.clone(), W::local_get(&number)], vec![other, W::local_get(&local)])
            };
            fast.push(helper.operation.clone());
            general.push(w.clone());
            let mut after = Vec::new();
            match helper.kind {
                Kind::Number => {
                    self.temp_f64 = true;
                    fast.push(W::local_set(TEMP_F64));
                    general.push(W::local_set(TEMP_F64));
                    after.push(W::local_get(TEMP_F64));
                }
                Kind::Compare => match &input[at..] {
                    // The branch moves into both arms: each compares and
                    // branches without a merged Boolean in between.
                    [W::I31GetU, W::I32Eqz, branch @ W::BrIf(_), ..] => {
                        fast.extend([W::I32Eqz, branch.clone()]);
                        general.extend([W::I31GetU, W::I32Eqz, branch.clone()]);
                        at += 3;
                    }
                    [W::I31GetU, branch @ W::BrIf(_), ..] => {
                        fast.push(branch.clone());
                        general.extend([W::I31GetU, branch.clone()]);
                        at += 2;
                    }
                    [W::I31GetU, ..] => {
                        self.temp_i32 = true;
                        fast.push(W::local_set(TEMP_I32));
                        general.extend([W::I31GetU, W::local_set(TEMP_I32)]);
                        after.push(W::local_get(TEMP_I32));
                        at += 1;
                    }
                    // The Boolean is used as a value.
                    _ => {
                        self.temp_i32 = true;
                        fast.push(W::local_set(TEMP_I32));
                        general.extend([W::I31GetU, W::local_set(TEMP_I32)]);
                        after.extend([W::local_get(TEMP_I32), W::RefI31]);
                    }
                },
            }
            output.push(W::local_get(&flag));
            output.push(W::r#if(fast, Some(general)));
            output.extend(after);
        }
        *list = output;
    }

    fn list(&mut self, list: &mut InstructionsList) {
        let mut at = 0;
        while at < list.len() {
            let W::Loop { instructions, .. } = &list[at] else {
                crate::late_cleanup::for_each_list(&list[at], |nested| self.list(nested));
                at += 1;
                continue;
            };
            let instructions = instructions.clone();
            let mut body = instructions.borrow_mut();
            let mut tested = Vec::new();
            if contains_site(&body) {
                let mut written = NameSet::default();
                if !writes(&body, &mut written) {
                    self.rewrite(&mut body, &written, &mut tested);
                }
            }
            for local in &tested {
                self.active.insert(local.clone());
            }
            self.list(&mut body);
            drop(body);
            let mut header = Vec::with_capacity(tested.len() * 4);
            for local in &tested {
                self.active.remove(local);
                self.stats.locals += 1;
                let (flag, number) = self.pair(local);
                header.extend([
                    W::local_get(local),
                    W::call(self.test),
                    W::local_set(&flag),
                    W::local_set(&number),
                ]);
            }
            let count = header.len();
            list.splice(at..at, header);
            at += count + 1;
        }
    }
}

/// Run on one function, after `late_cleanup`'s Boolean tests have turned
/// `cast_ref_to_i32_bool` of a comparison into `i31.get_u`. `test` names the
/// helper the caller adds to the module (`number_test`) when the result
/// reports a tested local.
pub(crate) fn run(function: &mut WatFunction, test: &str) -> Stats {
    if !enabled() || function.name.as_str() == test.trim_start_matches('$') {
        return Stats::default();
    }
    let body = function.body.clone();
    let mut body = body.borrow_mut();
    if !crate::type_hints::contains_loop(&body) || !contains_site(&body) {
        return Stats::default();
    }
    let mut pass = Pass {
        test,
        locals: NameMap::new(),
        added: Vec::new(),
        active: NameSet::default(),
        temp_f64: false,
        temp_i32: false,
        stats: Stats::default(),
    };
    pass.list(&mut body);
    if stats() {
        eprintln!("ferroscript-loop-invariants: {} instructions={} locals={} sites={}", function.name,
            crate::global_records::instruction_count(&body), pass.stats.locals, pass.stats.sites);
    }
    drop(body);
    for (name, ty) in pass.added {
        function.add_local_exact(name, ty);
    }
    if pass.temp_f64 {
        function.add_local_exact(TEMP_F64, T::F64);
    }
    if pass.temp_i32 {
        function.add_local_exact(TEMP_I32, T::I32);
    }
    pass.stats
}

#[cfg(test)]
mod tests {
    use super::*;
    use tarnik_ast::Signature;

    fn function(body: InstructionsList) -> WatFunction {
        let mut function = WatFunction::new("f");
        function.add_param("$n", &T::Anyref);
        function.add_local_exact("$i", T::F64);
        function.add_local_exact("$k", T::Anyref);
        function.add_instructions(body);
        function
    }

    fn counting_loop(condition: InstructionsList, rest: InstructionsList) -> W {
        let mut body = condition;
        body.extend(rest);
        body.push(W::br("$again"));
        W::block("$exit", Signature::default(), vec![W::r#loop("$again", body)])
    }

    fn text(function: &WatFunction) -> String {
        function.body.borrow().iter().map(|w| w.to_string()).collect::<String>()
            .split_whitespace().collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn an_untyped_loop_bound_is_tested_once_before_the_loop() {
        let mut f = function(vec![counting_loop(
            vec![
                W::local_get("$i"),
                W::local_get("$n"),
                W::call("$fs_local_fs_unboxed_less_than_1"),
                W::I31GetU,
                W::I32Eqz,
                W::br_if("$exit"),
            ],
            vec![W::local_get("$i"), W::F64Const(1.0), W::F64Add, W::local_set("$i")],
        )]);
        assert_eq!(run(&mut f, UNIT_TEST), Stats { locals: 1, sites: 1 });
        assert_eq!(
            text(&f),
            "block $exit \
             local.get $n call $fs_local_number_test local.set $fs_inv_ok_0 local.set $fs_inv_num_0 \
             loop $again \
             local.get $fs_inv_ok_0 \
             if local.get $i local.get $fs_inv_num_0 f64.lt i32.eqz br_if $exit \
             else local.get $i local.get $n call $fs_local_fs_unboxed_less_than_1 i31.get_u i32.eqz br_if $exit end \
             local.get $i f64.const 1 f64.add local.set $i br $again end end"
        );
        assert_eq!(f.locals.get(tarnik_ast::NameText::new("$fs_inv_ok_0")), Some(&T::I32));
        assert_eq!(f.locals.get(tarnik_ast::NameText::new("$fs_inv_num_0")), Some(&T::F64));
    }

    #[test]
    fn the_test_returns_a_numbers_value_and_a_flag() {
        let test = number_test(MODULE_TEST);
        assert_eq!(test.name.as_str(), "fs_number_test");
        assert_eq!(test.results, vec![T::F64, T::I32]);
        assert_eq!(
            test.body.borrow().iter().map(|w| w.to_string()).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" "),
            "local.get $value ref.test (ref $Number) \
             if local.get $value ref.cast (ref $Number) struct.get $Number $value i32.const 1 return end \
             f64.const 0 i32.const 0"
        );
        // The helper itself has no loop, and is never its own caller.
        let mut own = number_test(UNIT_TEST);
        assert_eq!(run(&mut own, UNIT_TEST), Stats::default());
    }

    #[test]
    fn a_local_the_loop_writes_keeps_its_call() {
        let condition = vec![
            W::local_get("$i"),
            W::local_get("$k"),
            W::call("$fs_unboxed_less_than_1"),
            W::I31GetU,
            W::I32Eqz,
            W::br_if("$exit"),
        ];
        let mut f = function(vec![counting_loop(
            condition.clone(),
            vec![W::r#if(vec![W::ref_null_any(), W::local_set("$k")], None)],
        )]);
        let before = text(&f);
        assert_eq!(run(&mut f, MODULE_TEST), Stats::default());
        assert_eq!(text(&f), before);
        // Raw text could write any local.
        let mut f = function(vec![counting_loop(condition, vec![W::Identifier("nop".into())])]);
        assert_eq!(run(&mut f, MODULE_TEST), Stats::default());
    }

    #[test]
    fn an_inner_loop_tests_what_only_the_outer_loop_writes() {
        let inner = counting_loop(
            vec![
                W::local_get("$i"),
                W::local_get("$k"),
                W::call("$fs_unboxed_less_than_1"),
                W::I31GetU,
                W::I32Eqz,
                W::br_if("$exit"),
            ],
            vec![],
        );
        let outer = W::r#loop(
            "$outer",
            vec![
                W::local_get("$n"),
                W::local_set("$k"),
                inner,
                // `$n` is invariant in both loops: tested once, outside.
                W::local_get("$n"),
                W::local_get("$i"),
                W::call("$fs_unboxed_greater_than_2"),
                W::I31GetU,
                W::br_if("$outer"),
            ],
        );
        let mut f = function(vec![outer]);
        assert_eq!(run(&mut f, MODULE_TEST), Stats { locals: 2, sites: 2 });
        let text = text(&f);
        // `$n` before the outer loop, `$k` between its write and the inner loop.
        assert!(text.starts_with("local.get $n call $fs_number_test local.set $fs_inv_ok_0 local.set $fs_inv_num_0 loop $outer"), "{text}");
        assert!(text.contains("local.get $n local.set $k block $exit local.get $k call $fs_number_test local.set $fs_inv_ok_1"), "{text}");
        assert!(text.contains(
            "local.get $fs_inv_ok_0 if local.get $fs_inv_num_0 local.get $i f64.gt br_if $outer \
             else local.get $n local.get $i call $fs_unboxed_greater_than_2 i31.get_u br_if $outer end"
        ), "{text}");
        // The general arm inside the inner loop is not rewritten again.
        assert_eq!(text.matches("call $fs_unboxed_less_than_1").count(), 1);
    }

    #[test]
    fn longer_operands_and_number_results_use_the_temporaries() {
        let mut f = function(vec![W::r#loop(
            "$again",
            vec![
                // (i + 1) * n, then compared with n as a value.
                W::local_get("$i"),
                W::F64Const(1.0),
                W::F64Add,
                W::local_get("$n"),
                W::call("$fs_unboxed_mul_1"),
                W::local_get("$n"),
                W::call("$fs_unboxed_strict_equal_1"),
                W::local_set("$k"),
            ],
        )]);
        assert_eq!(run(&mut f, MODULE_TEST), Stats { locals: 1, sites: 2 });
        assert_eq!(
            text(&f),
            "local.get $n call $fs_number_test local.set $fs_inv_ok_0 local.set $fs_inv_num_0 \
             loop $again \
             local.get $i f64.const 1 f64.add local.set $fs_inv_f64 \
             local.get $fs_inv_ok_0 \
             if local.get $fs_inv_f64 local.get $fs_inv_num_0 f64.mul local.set $fs_inv_f64 \
             else local.get $fs_inv_f64 local.get $n call $fs_unboxed_mul_1 local.set $fs_inv_f64 end \
             local.get $fs_inv_ok_0 \
             if local.get $fs_inv_f64 local.get $fs_inv_num_0 f64.eq local.set $fs_inv_i32 \
             else local.get $fs_inv_f64 local.get $n call $fs_unboxed_strict_equal_1 i31.get_u local.set $fs_inv_i32 end \
             local.get $fs_inv_i32 ref.i31 local.set $k end"
        );
    }

    #[test]
    fn other_helpers_and_functions_without_loops_are_untouched() {
        let site = vec![
            W::local_get("$i"),
            W::local_get("$n"),
            W::call("$fs_unboxed_less_than_1"),
            W::I31GetU,
            W::Drop,
        ];
        let mut f = function(site.clone());
        assert_eq!(run(&mut f, MODULE_TEST), Stats::default());
        for name in ["$fs_unboxed_add_1", "$fs_unboxed_fs_bit_or_1", "$fs_unboxed_less_than_3", "$less_than"] {
            let mut f = function(vec![W::r#loop("$again", vec![W::local_get("$i"), W::local_get("$n"), W::call(name), W::Drop])]);
            assert_eq!(run(&mut f, MODULE_TEST), Stats::default(), "{name}");
        }
    }
}
