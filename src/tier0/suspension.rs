//! Heap state belongs to one invocation, never to a mutable function entry.
//! The exact register window is allocated once on first suspension, reused,
//! and cleared while executing. Completed frames release all guest roots.
use anyhow::Result;
use tarnik_ast::{StructField, WasmType as T, WatInstruction as W, WatModule};

pub(super) fn install(module: &mut WatModule) -> Result<()> {
    let mut fields = Vec::new();
    for name in [
        "record",
        "identity",
        "pc",
        "handler",
        "handler_slot",
        "done",
        "resume_kind",
        // The source descriptor of the generator's function, for stack
        // traces (fs_tier0_push).
        "descriptor",
    ] {
        fields.push(StructField {
            name: Some(format!("${name}").into()),
            ty: T::I32,
            mutable: true,
        });
    }
    for name in [
        "scope",
        "function_scope",
        "var_scope",
        "this",
        "arguments",
        "meta",
        "registers",
        "callback",
        "promise",
    ] {
        fields.push(StructField {
            name: Some(format!("${name}").into()),
            ty: T::Anyref,
            mutable: true,
        });
    }
    module.add_type("$fs_tier0_frame", T::Struct(fields));
    let frame = T::r#ref("$fs_tier0_frame");
    crate::ecmascript::raw(module, "fs_tier0_new_frame",
        &[("$record", T::I32), ("$scope", T::r#ref("$Scope")), ("$this", T::Anyref), ("$arguments", T::r#ref("$JSArgs")), ("$identity", T::I32), ("$meta", T::Anyref), ("$promise", T::Anyref)], Some(frame.clone()),
        &[("$frame", frame.clone())],
        "struct.new_default $fs_tier0_frame local.set $frame
         local.get $frame local.get $record struct.set $fs_tier0_frame $record
         local.get $frame local.get $identity struct.set $fs_tier0_frame $identity
         local.get $frame local.get $scope struct.set $fs_tier0_frame $scope
         local.get $frame local.get $scope struct.set $fs_tier0_frame $function_scope
         local.get $frame local.get $scope struct.set $fs_tier0_frame $var_scope
         local.get $frame local.get $this struct.set $fs_tier0_frame $this
         local.get $frame local.get $record i32.load offset=20 i32.const 1 i32.and
         if (result anyref) local.get $arguments else global.get $fs_empty_js_args end struct.set $fs_tier0_frame $arguments
         local.get $frame local.get $meta struct.set $fs_tier0_frame $meta
         local.get $frame local.get $promise struct.set $fs_tier0_frame $promise
         local.get $frame i32.const 1 struct.set $fs_tier0_frame $done");
    // Keep ref.func structured so code-table and call-protocol lowering see it.
    let new_frame = module.get_function_mut("fs_tier0_new_frame").unwrap();
    new_frame.add_instructions(vec![
        W::local_get("$frame"),
        W::global_get("$global_scope"),
        W::ref_cast(T::r#ref("$Scope")),
        W::ref_func("$fs_tier0_resume"),
        W::local_get("$frame"),
        W::call("$new_function"),
        W::global_get("$global_strict_mode"),
        W::call("$fs_function_with_strict"),
        W::global_get("$current_home_object"),
        W::call("$fs_set_function_execution_context"),
        W::call("$fs_async_continuation"),
        W::struct_set("$fs_tier0_frame", "$callback"),
        W::local_get("$frame"),
    ]);
    crate::ecmascript::raw(module, "fs_tier0_save",
        &[("$frame", frame.clone()), ("$pc", T::I32), ("$base", T::I32), ("$scope", T::r#ref("$Scope")), ("$var_scope", T::r#ref("$Scope")), ("$handler", T::I32), ("$handler_slot", T::I32), ("$done", T::I32)], None,
        &[("$registers", T::r#ref("$AnyrefArray")), ("$size", T::I32), ("$i", T::I32)],
        "local.get $frame struct.get $fs_tier0_frame $record i32.load local.set $size
         local.get $frame struct.get $fs_tier0_frame $registers ref.is_null
         if local.get $frame local.get $size i32.eqz if (result (ref $AnyrefArray)) global.get $fs_empty_array_elements else ref.null any local.get $size array.new $AnyrefArray end struct.set $fs_tier0_frame $registers end
         local.get $frame struct.get $fs_tier0_frame $registers ref.cast (ref $AnyrefArray) local.set $registers
         block $done loop $copy
           local.get $i local.get $size i32.ge_u br_if $done
           local.get $registers local.get $i local.get $base local.get $i i32.add table.get $fs_tier0_registers array.set $AnyrefArray
           local.get $i i32.const 1 i32.add local.set $i br $copy
         end end
         local.get $frame local.get $pc struct.set $fs_tier0_frame $pc
         local.get $frame local.get $scope struct.set $fs_tier0_frame $scope
         local.get $frame local.get $var_scope struct.set $fs_tier0_frame $var_scope
         local.get $frame local.get $handler struct.set $fs_tier0_frame $handler
         local.get $frame local.get $handler_slot local.get $base i32.sub struct.set $fs_tier0_frame $handler_slot
         local.get $frame local.get $done struct.set $fs_tier0_frame $done");
    let mut dispose = String::from("local.get $frame struct.get $fs_tier0_frame $callback ref.is_null i32.eqz if
        local.get $frame struct.get $fs_tier0_frame $callback ref.cast (ref $Function) ref.null any struct.set $Function $this
        local.get $frame struct.get $fs_tier0_frame $callback ref.cast (ref $Function) ref.null any struct.set $Function $home_object end
");
    for name in [
        "scope",
        "function_scope",
        "var_scope",
        "this",
        "arguments",
        "meta",
        "registers",
        "callback",
        "promise",
    ] {
        dispose.push_str(&format!(
            "local.get $frame ref.null any struct.set $fs_tier0_frame ${name}\n"
        ));
    }
    crate::ecmascript::raw(
        module,
        "fs_tier0_dispose",
        &[("$frame", frame.clone())],
        None,
        &[],
        &dispose,
    );
    // Called after the initial prologue/body has returned. Generators stop at
    // GeneratorStart; async functions run immediately until await/completion.
    crate::ecmascript::raw(module, "fs_tier0_started",
        &[("$frame", frame.clone()), ("$result", T::Anyref)], Some(T::Anyref), &[],
        "local.get $frame struct.get $fs_tier0_frame $done i32.const 5 i32.eq
         if
           local.get $frame struct.get $fs_tier0_frame $record i32.load offset=20 i32.const 512 i32.and
           if local.get $frame struct.get $fs_tier0_frame $callback ref.cast (ref $Function) call $fs_create_async_generator return
           else local.get $frame struct.get $fs_tier0_frame $callback ref.cast (ref $Function) call $create_generator_from_current_function return end
         end
         local.get $frame local.get $result call $fs_tier0_async_finish");
    crate::ecmascript::raw(
        module,
        "fs_tier0_async_finish",
        &[("$frame", frame.clone()), ("$result", T::Anyref)],
        Some(T::Anyref),
        &[("$promise", T::Anyref)],
        "local.get $frame struct.get $fs_tier0_frame $promise local.set $promise",
    );
    // PromiseResolve may throw before a job is queued. Reenter the saved pc
    // with a throw completion, iteratively, so repeated failed awaits do not
    // consume the JS/Wasm call stack.
    let finish = module.get_function_mut("fs_tier0_async_finish").unwrap();
    let retry = W::r#try(
        vec![W::Identifier(crate::allocator::flat_body(
            "local.get $result local.get $frame struct.get $fs_tier0_frame $callback ref.cast (ref $Function) call $fs_async_await drop local.get $promise return",
        ))],
        vec![(
            "$JSException".into(),
            vec![
                W::Identifier(crate::allocator::flat_body(
                    "local.set $result local.get $frame i32.const 2 struct.set $fs_tier0_frame $resume_kind",
                )),
                W::r#try(
                    vec![W::Identifier(crate::allocator::flat_body(
                        "local.get $frame local.get $result call $fs_tier0_step local.set $result",
                    ))],
                    vec![(
                        "$JSException".into(),
                        vec![W::Identifier(crate::allocator::flat_body(
                            "local.set $result local.get $frame call $fs_tier0_dispose local.get $promise i32.const 0 local.get $result call $fs_async_settle local.get $promise return",
                        ))],
                    )],
                    None,
                ),
                W::br("$again"),
            ],
        )],
        None,
    );
    finish.add_instruction(W::r#loop("$again", vec![
        W::Identifier(crate::allocator::flat_body(
            "local.get $frame struct.get $fs_tier0_frame $pc i32.eqz if local.get $frame call $fs_tier0_dispose local.get $promise i32.const 1 local.get $result call $fs_async_settle local.get $promise return end")),
        retry,
    ]));
    finish.add_instruction(W::Identifier("unreachable\n".into()));
    // Reentry copies the saved window into a fresh stack window. Its array is
    // cleared immediately, avoiding two live representations during execution.
    crate::ecmascript::raw(module, "fs_tier0_step",
        &[("$frame", frame.clone()), ("$value", T::Anyref)], Some(T::Anyref),
        &[("$base", T::I32), ("$size", T::I32), ("$record", T::I32), ("$pc", T::I32), ("$i", T::I32), ("$scope", T::r#ref("$Scope")), ("$current_scope", T::r#ref("$Scope")), ("$result", T::Anyref), ("$registers", T::r#ref("$AnyrefArray"))],
        "local.get $frame struct.get $fs_tier0_frame $record local.tee $record i32.load local.tee $size local.get $frame struct.get $fs_tier0_frame $descriptor local.get $record call $fs_tier0_push local.set $base
         local.get $frame struct.get $fs_tier0_frame $pc local.set $pc
         local.get $frame i32.const 0 struct.set $fs_tier0_frame $pc
         local.get $frame i32.const 1 struct.set $fs_tier0_frame $done
         local.get $frame struct.get $fs_tier0_frame $function_scope ref.cast (ref $Scope) local.set $scope
         local.get $frame struct.get $fs_tier0_frame $registers ref.cast (ref $AnyrefArray) local.set $registers
         block $done loop $copy
           local.get $i local.get $size i32.ge_u br_if $done
           local.get $base local.get $i i32.add local.get $registers local.get $i array.get $AnyrefArray table.set $fs_tier0_registers
           local.get $i i32.const 1 i32.add local.set $i br $copy
         end end
         local.get $registers i32.const 0 ref.null any local.get $size array.fill $AnyrefArray");
    let cleanup = "local.get $record i32.load offset=20 i32.const 32 i32.and if local.get $base local.get $size i32.add i32.const 1 i32.sub table.get $fs_tier0_registers ref.cast (ref $Scope) local.set $current_scope block $done loop $unwind local.get $current_scope local.get $scope ref.eq br_if $done local.get $current_scope call $fs_tier0_leave_scope local.set $current_scope br $unwind end end end local.get $record i32.load offset=20 i32.const 24 i32.and if local.get $scope local.get $record call $fs_tier0_release end local.get $base local.get $size call $fs_tier0_pop";
    let sample = super::profiling::argument("local.get $frame struct.get $fs_tier0_frame $descriptor");
    let invoke = crate::allocator::flat_body(&format!(
        "local.get $pc local.get $record local.get $frame struct.get $fs_tier0_frame $identity
         ref.null any local.get $base
         local.get $frame struct.get $fs_tier0_frame $scope ref.cast (ref $Scope)
         local.get $frame struct.get $fs_tier0_frame $this
         local.get $frame struct.get $fs_tier0_frame $arguments ref.cast (ref $JSArgs)
         local.get $frame struct.get $fs_tier0_frame $meta local.get $frame struct.get $fs_tier0_frame $var_scope ref.cast (ref $Scope) local.get $frame local.get $value {sample}call $fs_tier0_loop local.set $result"));
    let step = module.get_function_mut("fs_tier0_step").unwrap();
    step.add_instruction(W::r#try(vec![W::Identifier(invoke)],
        ["$JSException", "$GeneratorReturn"].into_iter().map(|tag| (tag.into(), vec![W::Identifier(crate::allocator::flat_body(&format!(
            "local.set $result {cleanup} local.get $frame call $fs_tier0_dispose local.get $result throw {tag}")))])).collect(), None));
    step.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
        "local.get $frame struct.get $fs_tier0_frame $pc
         if local.get $base local.get $size call $fs_tier0_pop
         else {cleanup} end local.get $result"
    ))));
    crate::ecmascript::raw(module, "fs_tier0_resume",
        &[("$holder", T::r#ref("$Scope")), ("$this", T::Anyref), ("$arguments", T::r#ref("$JSArgs")), ("$meta", T::Anyref)], Some(T::Anyref),
        &[("$frame", frame.clone()), ("$value", T::Anyref), ("$result", T::Anyref), ("$promise", T::Anyref), ("$callback", T::r#ref("$Function")), ("$kind", T::I32), ("$done", T::I32)],
        "local.get $this ref.cast (ref $fs_tier0_frame) local.set $frame
         local.get $frame struct.get $fs_tier0_frame $record i32.load offset=20 i32.const 8 i32.shr_u i32.const 3 i32.and local.set $kind
         local.get $frame struct.get $fs_tier0_frame $promise local.set $promise
         local.get $frame struct.get $fs_tier0_frame $callback ref.cast (ref $Function) local.set $callback
         local.get $kind i32.const 2 i32.eq
         if global.get $fs_async_resume_value local.set $value
           local.get $frame i32.const 1 global.get $fs_async_resume_ok i32.sub i32.const 2 i32.mul struct.set $fs_tier0_frame $resume_kind
         else
           local.get $arguments call $first_argument_or_null local.set $value
           local.get $value ref.test (ref $GeneratorResume)
           if local.get $frame local.get $value ref.cast (ref $GeneratorResume) struct.get $GeneratorResume $kind struct.set $fs_tier0_frame $resume_kind
             local.get $value ref.cast (ref $GeneratorResume) struct.get $GeneratorResume $value local.set $value end
         end");
    let resume = module.get_function_mut("fs_tier0_resume").unwrap();
    resume.add_instruction(W::r#try(vec![W::Identifier(crate::allocator::flat_body(
        "local.get $frame local.get $value call $fs_tier0_step local.set $result"))],
        vec![("$JSException".into(), vec![W::Identifier(crate::allocator::flat_body(
            "local.set $result local.get $frame call $fs_tier0_dispose local.get $kind i32.const 2 i32.eq
             if local.get $promise i32.const 0 local.get $result call $fs_async_settle ref.null any return end
             local.get $result throw $JSException"))])], None));
    resume.add_instruction(W::Identifier(crate::allocator::flat_body(
        "local.get $kind i32.const 2 i32.eq
         if local.get $frame local.get $result call $fs_tier0_async_finish return end
         local.get $frame struct.get $fs_tier0_frame $done local.set $done
         local.get $frame struct.get $fs_tier0_frame $pc i32.eqz if local.get $frame call $fs_tier0_dispose end
         local.get $callback local.get $result local.get $done struct.new $GeneratorResult")));
    Ok(())
}
