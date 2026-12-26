//! Leaving optimized code in the middle of a body.
//!
//! `fs_tier0_deopt` continues one activation of an optimized function in the
//! interpreter, at the instruction whose check failed. Nothing before that
//! instruction runs again: the caller supplies the accumulator and the whole
//! register window as they are at that point. The prologue (`fs_tier0_init`)
//! does not run either, so a body whose prologue or epilogue does more than
//! place parameters cannot resume here (`RESUMABLE`).
//!
//! The native frame stays on the stack below the interpreter's: it owns the
//! call budget level and is the activation's line in a stack trace. Callers
//! must therefore `call` this function, never `return_call` it.
use tarnik_ast::{Global, WasmType as T, WatInstruction as W, WatModule};

/// Region exits (resumptions and restarts) since the Store started, wrapping (`global/fs_tier0_deopts`).
const COUNT: &str = "$fs_tier0_deopts";
pub(super) fn install(module: &mut WatModule) {
    module.globals.insert(
        COUNT.into(),
        Global {
            name: COUNT.into(),
            ty: T::I32,
            mutable: true,
            init: vec![W::i32_const(0)],
        },
    );
    let function = T::ref_null("$Function");
    // The checks precede every effect. Resuming a body that needs an epilogue
    // would clear or unwind the closure's own scope, and a short window would
    // read as undefined, so a planner's mistake stops here instead.
    //
    // The strictness is read for its effect on call_protocol::runtime_effects.
    // The interpreter's loop also sets that global, which hides its reads from
    // the analysis. A caller must run with its own strictness (no AGNOSTIC
    // mark), because the rest of its body now runs in the loop.
    crate::ecmascript::raw(
        module,
        "fs_tier0_deopt",
        &[
            ("$record", T::I32),
            ("$offset", T::I32),
            ("$scope", T::r#ref("$Scope")),
            ("$this", T::Anyref),
            ("$arguments", T::r#ref("$JSArgs")),
            ("$meta", T::Anyref),
            ("$identity", T::I32),
            ("$acc", T::Anyref),
            ("$regs", T::r#ref("$JSArgs")),
        ],
        Some(T::Anyref),
        &[
            ("$base", T::I32),
            ("$size", T::I32),
            ("$index", T::I32),
            ("$result", T::Anyref),
            ("$current", function),
        ],
        &format!(
            "global.get $global_strict_mode drop
         local.get $record i32.load offset=20 i32.const {rejected} i32.and
         local.get $offset i32.const 36 i32.lt_u i32.or
         local.get $record i32.load local.tee $size local.get $regs array.len i32.ne i32.or
         if unreachable end
         global.get {COUNT} i32.const 1 i32.add global.set {COUNT}",
            rejected = !super::super::speculation::RESUMABLE as i32
        ),
    );
    let deopt = module.get_function_mut("fs_tier0_deopt").unwrap();
    // A failed push throws before it moves the stack top, so only the loop
    // needs cleanup. Descriptor -1 makes a stack trace pass over the loop's
    // frame: the native frame below it already stands for this activation.
    deopt.add_instruction(W::Identifier(crate::allocator::flat_body(
        "global.get $current_function local.set $current
         local.get $size i32.const -1 local.get $record call $fs_tier0_push local.set $base
         block $done loop $copy
           local.get $index local.get $size i32.ge_u br_if $done
           local.get $base local.get $index i32.add local.get $regs local.get $index array.get $JSArgs
           table.set $fs_tier0_registers
           local.get $index i32.const 1 i32.add local.set $index br $copy
         end end")));
    // The loop puts its $function in $current_function after calls it makes
    // itself. The native caller's callers expect the value from entry. This
    // write also makes the analysis treat the helper as part of the protocol,
    // so calling it does not cost a function its PLAIN mark.
    let cleanup = "local.get $base local.get $size call $fs_tier0_pop
         local.get $current global.set $current_function";
    // PLAIN calls need not set current_function. Pass null as the loop's
    // identity so a strict tail call cannot mistake a caller for itself.
    let sample = super::super::profiling::argument("i32.const -1");
    let resume = W::Identifier(crate::allocator::flat_body(&format!(
        "local.get $record local.get $offset i32.add local.get $record local.get $identity ref.null any
         local.get $base local.get $scope local.get $this local.get $arguments local.get $meta local.get $scope
         ref.null $fs_tier0_frame local.get $acc {sample}call $fs_tier0_loop local.set $result")));
    // The landing-pad pass restores the call budget first in each handler.
    let catches = ["$JSException", "$GeneratorReturn"]
        .into_iter()
        .map(|tag| {
            (
                tag.into(),
                vec![W::Identifier(crate::allocator::flat_body(&format!(
                    "local.set $result {cleanup} local.get $result throw {tag}"
                )))],
            )
        })
        .collect();
    deopt.add_instruction(W::r#try(vec![resume], catches, None));
    deopt.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
        "{cleanup} local.get $result"
    ))));
}
