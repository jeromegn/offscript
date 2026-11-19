//! Host entry points for independently linked Browser runtimes.
use crate::ecmascript::raw;
use tarnik_ast::{WasmType as T, WatInstruction as W, WatModule};

pub(super) fn install(m: &mut WatModule) {
    raw(
        m,
        "page_listener_list",
        &[("$n", T::I32)],
        Some(T::Anyref),
        &[],
        "local.get $n array.new_default $JSArgs",
    );
    raw(
        m,
        "page_listener_set",
        &[("$list", T::Anyref), ("$i", T::I32), ("$fn", T::Anyref)],
        None,
        &[],
        "local.get $list ref.cast (ref $JSArgs) local.get $i local.get $fn array.set $JSArgs",
    );
    raw(
        m,
        "page_restore_realm",
        &[("$previous", T::Anyref)],
        None,
        &[],
        "local.get $previous ref.cast (ref null $Realm) call $fs_realm_restore",
    );
    // Null represents a missing receiver. The scalar frontend also supplies
    // the lexical receiver for arrows and materializes JSArgs on its cold path.
    let params = [
        ("$fn", T::Anyref),
        ("$this", T::Anyref),
        ("$arg", T::Anyref),
        ("$count", T::I32),
    ];
    let (args, call0) = if m.get_function("fs_call_scalar").is_some() {
        (
            "local.get $this local.get $arg ref.null any ref.null any ref.null any local.get $count ref.null any call $fs_call_scalar",
            "local.get $fn ref.null any ref.null any ref.null any ref.null any ref.null any i32.const 0 ref.null any call $fs_call_scalar",
        )
    } else {
        // The unoptimized Browser runtime has only the JSArgs calling
        // convention. Preserve the distinction between no argument and undefined.
        (
            "local.get $this local.get $count if (result (ref $JSArgs)) local.get $arg call $create_arguments_1 else call $create_arguments_0 end ref.null any call $call_function",
            "local.get $fn ref.null any call $create_arguments_0 ref.null any call $call_function",
        )
    };
    raw(
        m,
        "page_notify",
        &[params[0].clone()],
        None,
        &[],
        &format!("{call0} drop"),
    );
    raw(
        m,
        "page_call_i32",
        &[params[0].clone()],
        Some(T::I32),
        &[("$result", T::Anyref)],
        &format!(
            "{call0} local.tee $result call $fs_is_small_integer if (result i32) local.get $result call $fs_small_integer_value else local.get $result call $ToInt32 end"
        ),
    );
    raw(
        m,
        "page_call_listener",
        &params,
        Some(T::Anyref),
        &[],
        &format!("local.get $fn {args}"),
    );
    raw(m, "page_dispatch_listeners", &[("$listeners", T::Anyref), params[1].clone(), params[2].clone(), params[3].clone()],
        None, &[("$list", T::r#ref("$JSArgs")), ("$i", T::I32), ("$end", T::I32)],
        &format!("local.get $listeners ref.cast (ref $JSArgs) local.tee $list array.len local.tee $end i32.eqz if return end
             loop $next local.get $list local.get $i array.get $JSArgs {args} drop
                 local.get $i i32.const 1 i32.add local.tee $i local.get $end i32.lt_u br_if $next end"));
    // Export the actual producer state, including optional Web groups. A
    // missing subsystem contributes an immutable zero to the idle predicate.
    let zero = "$bp_idle_zero".to_owned();
    m.globals.insert(
        zero.clone(),
        tarnik_ast::Global {
            name: zero.clone(),
            ty: T::I32,
            mutable: false,
            init: vec![W::i32_const(0)],
        },
    );
    for (name, global) in [
        ("page_idle_abort", "$fs_web_abort_pending_watchers"),
        ("page_idle_task", "$fs_web_task_head"),
        ("page_idle_rejections", "$fs_web_error_pending"),
        ("page_idle_fetch", "$fs_web_fetch_watch_serial"),
    ] {
        m.add_export(
            name,
            "global",
            if m.globals.contains_key(global) {
                global
            } else {
                &zero
            },
        );
    }
    // Hosts with their own JS checkpoint continue to use page_jobs. This
    // entry performs the engine checkpoint, preserving a thrown JS value.
    raw(m, "page_drain_jobs", &[], None, &[], "");
    m.get_function_mut("page_drain_jobs")
        .unwrap()
        .set_body(vec![
            W::r#try(
                vec![W::call("$fs_promise_drain")],
                vec![(
                    "$JSException".into(),
                    vec![
                        W::call("$fs_weak_job_checkpoint"),
                        W::Throw("$JSException".into()),
                    ],
                )],
                None,
            ),
            W::call("$fs_weak_job_checkpoint"),
        ]);
    for name in [
        "page_listener_list",
        "page_notify",
        "page_restore_realm",
        "page_call_i32",
        "page_listener_set",
        "page_call_listener",
        "page_dispatch_listeners",
        "page_drain_jobs",
    ] {
        m.add_export(name, "func", format!("${name}"));
    }
}
