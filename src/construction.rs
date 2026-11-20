//! Instances that start with their class's fields in place.
//!
//! A class constructor defines its instance fields first, one
//! CreateDataPropertyOrThrow each (`fs_define_field`), and every new
//! instance walks the same shape transitions to the same compact layout.
//! When a constructor's leading fields have no initializer or a primitive
//! literal one, the first construction records the shape those definitions
//! produce, and later constructions whose receiver is a fresh ordinary
//! object (no own properties, extensible, not a Proxy or exotic object)
//! receive that shape and the literal values directly. Any other receiver,
//! and the first construction, run the definitions as before. The result is
//! the same object: the same own keys in the same order, all writable,
//! enumerable and configurable, with the same values; literal values run no
//! code, so defining them together is not observable either.
//!
//! (Every `new` site remembers its constructor's prototype record and
//! metadata itself: `NewSite` in the runtime, `translate_new`.)
//!
//! Field helpers and caches are installed only into modules with classes.
//! The shared constructor guard also keeps allocating failures out of its hot
//! path; independently linked units import that guard from their runtime.
use tarnik_ast::{
    Global, WasmType, WatFunction, WatInstruction as W, WatModule,
};

const INITIAL: &str = "$fs_initial_fields";
const SHAPE: &str = "$fs_fields_shape";
const VALUE: &str = "$fs_initial_field";
const STATE: &str = "$fs_field_state";
pub(crate) const GUARD_COLD: &str = "$fs_require_constructor_slow";
pub(crate) const GUARD_TYPE: &str = "$fs_constructor_guard_type";

/// Preserve the original validation/error body behind an indirect cold exit.
/// Direct calls let Wasmtime inline both allocating error paths into every
/// successful constructor check, giving it a large frame and GC spills. The
/// reference keeps that code out of the guard while preserving its exceptions.
pub(crate) fn outline_constructor_guard(module: &mut WatModule) {
    const GUARD: &str = "fs_require_constructor";
    const COLD: &str = "fs_require_constructor_slow";
    const TYPE: &str = GUARD_TYPE;
    const REFERENCE: &str = "$fs_constructor_guard_slow";
    if module.is_frozen(GUARD) || module.get_function(COLD).is_some() { return; }
    let Some(original) = module.get_function(GUARD) else { return; };
    if original.params.len() != 1 || original.params[0].1 != WasmType::Anyref
        || original.results != [WasmType::r#ref("$Function")] { return; }
    let mut cold = original.clone();
    cold.name = COLD.into();
    {
        let body = original.body.borrow();
        // Both rejected kinds throw the same error. Keep one copy of that
        // allocation path rather than moving two copies into the cold body.
        if let [W::LocalGet(value), W::RefTest(ty), W::I32Eqz, W::If { then, r#else: None }, rest @ ..] = body.as_slice()
            && original.params[0].0.as_ref() == Some(value)
            && *ty == WasmType::r#ref("$Function")
        {
            let mut branches = rest.iter().filter_map(|instruction| match instruction {
                W::If { then, r#else: None } => Some(then),
                _ => None,
            });
            if let Some(other) = branches.next()
                && branches.next().is_none() && *then.borrow() == *other.borrow()
            {
                cold.set_body(then.borrow().clone());
            }
        }
    }
    let mut guard = WatFunction::new(GUARD);
    guard.add_param("$value", &WasmType::Anyref);
    guard.add_result(WasmType::r#ref("$Function"));
    guard.add_local_exact("$function", WasmType::r#ref("$Function"));
    guard.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
        "block $slow (result anyref)
           local.get $value br_on_cast_fail $slow anyref (ref $Function)
           local.tee $function struct.get $Function $builtin i32.const 2 i32.and
           if local.get $function br $slow end
           local.get $function return
         end
         global.get {REFERENCE} return_call_ref {TYPE}",
    ))));
    module.add_type(TYPE, WasmType::Func {
        name: None,
        signature: Box::new(tarnik_ast::Signature {
            params: vec![(None, WasmType::Anyref)],
            result: Some(WasmType::r#ref("$Function")),
        }),
    });
    module.globals.insert(REFERENCE.into(), Global {
        name: REFERENCE.into(), ty: WasmType::r#ref(TYPE), mutable: false,
        init: vec![W::RefFunc(format!("${COLD}").into())],
    });
    module.get_function_mut(GUARD).unwrap().replace(guard);
    module.add_function(cold);
    if let Some(cached) = module.get_function_mut("fs_new_site_defer_receiver") {
        // Identity needs only an eq reference, not a second concrete Function
        // type test. Extern/undefined values and null still reach the original
        // constructor validator. The cached constructor itself is non-null.
        // A tail exit also keeps receiver traversal out of this guard's frame.
        cached.locals.clear();
        cached.locals_counters.clear();
        cached.set_body(vec![W::Identifier(crate::allocator::flat_body(
            "block $miss
               local.get $site ref.is_null br_if $miss
               block $not_eq (result anyref)
                 local.get $value br_on_cast_fail $not_eq anyref (ref eq)
                 local.get $site ref.as_non_null struct.get $NewSite $constructor
                 ref.eq
                 if i32.const 0 return end
                 br $miss
               end
               drop
             end
             local.get $value call $fs_require_constructor
             return_call $fs_should_defer_receiver_allocation",
        ))]);
    }
}

#[derive(Debug, Default)]
pub(crate) struct Stats {
    /// Constructors whose leading fields are installed together.
    pub constructors: usize,
    /// Fields they install.
    pub fields: usize,
}

/// A field value whose evaluation runs no code and observes nothing.
fn literal(value: &[W]) -> bool {
    match value {
        [W::RefNull(_)] => true,
        [W::GlobalGet(name)] => name.starts_with("$fs_constant_number_"),
        [W::F64Const(_), W::Call(call)] => call == "$new_number",
        [W::I32Const(_), W::RefI31] => true,
        [W::I32Const(_), W::Call(call)] => call == "$new_boolean",
        [address, W::I32Const(_), W::Call(call)] => address.data_identity().is_some() && call == "$new_static_string",
        _ => false,
    }
}

/// A compact layout's most properties (`fs_property_transition`).
const MAX_FIELDS: usize = 16;

/// The leading `fs_define_field` calls of a constructor body after its
/// prologue: `(start, end, [(name, value)])`, stopping at the first field
/// whose value is not a literal or whose name repeats.
fn leading_fields(body: &[W]) -> Option<(usize, usize, Vec<(i32, Vec<W>)>)> {
    // Base fields precede parameter initialization. Keep their shape fast
    // path at that position; older/derived layouts use the ordinary marker.
    let base = body.windows(4).position(|w| w[..3] == [W::local_get("$meta"), W::call("$is_new_target"), W::I32Eqz]
        && matches!(&w[3], W::If { then, r#else: None } if then.borrow().as_slice() == [W::call("$fs_class_constructor_call_error")]));
    let start = base.map(|at| at + 4).filter(|&at| matches!(body.get(at), Some(W::LocalGet(name)) if name == "$this"))
        .or_else(|| body.iter().position(|w| matches!(w, W::Call(name) if name == "$arguments_declared")).map(|at| at + 1))?;
    let mut at = start;
    let mut fields: Vec<(i32, Vec<W>)> = Vec::new();
    'fields: while fields.len() < MAX_FIELDS {
        let [W::LocalGet(this), key, rest @ ..] = &body[at..] else {
            break;
        };
        let Some(name) = key.data_identity() else { break };
        if this != "$this" || fields.iter().any(|(known, _)| *known == name) {
            break;
        }
        for length in 1..=3 {
            if rest.get(length) == Some(&W::call("$fs_define_field")) && literal(&rest[..length]) {
                fields.push((name, rest[..length].to_vec()));
                at += 2 + length + 1;
                continue 'fields;
            }
        }
        break;
    }
    (!fields.is_empty()).then_some((start, at, fields))
}

pub(crate) fn install(module: &mut WatModule, functions: &[String]) -> Stats {
    let mut stats = Stats::default();
    fields(module, functions, &mut stats);
    stats
}

fn fields(module: &mut WatModule, functions: &[String], stats: &mut Stats) {
    for name in functions {
        let Some(function) = module.get_function_mut(name) else {
            continue;
        };
        let rewritten = {
            let body = function.body.borrow();
            let Some((start, end, fields)) = leading_fields(&body) else {
                continue;
            };
            let cache = format!("$fs_field_shape_{name}");
            let state = || W::local_get(STATE);
            // Installed: the literal values, by position.
            let mut installed = Vec::new();
            for (slot, (_, value)) in fields.iter().enumerate() {
                if value != &[W::ref_null_any()] {
                    installed.push(W::local_get("$this"));
                    installed.extend(value.iter().cloned());
                    installed.extend([W::i32_const(slot as i32), W::call(VALUE)]);
                }
            }
            // Otherwise the definitions as they were, and on a fresh
            // receiver, the shape they produced.
            let mut defined = body[start..end].to_vec();
            defined.extend([
                state(),
                W::i32_const(2),
                W::I32Eq,
                W::r#if(
                    vec![
                        W::local_get("$this"),
                        W::i32_const(fields.len() as i32),
                        W::call(SHAPE),
                        W::global_set(&cache),
                    ],
                    None,
                ),
            ]);
            let mut code = body[..start].to_vec();
            code.extend([
                W::local_get("$this"),
                W::global_get(&cache),
                W::call(INITIAL),
                W::local_tee(STATE),
                W::i32_const(1),
                W::I32Eq,
                W::r#if(installed, Some(defined)),
            ]);
            code.extend(body[end..].iter().cloned());
            stats.constructors += 1;
            stats.fields += fields.len();
            (code, cache)
        };
        let (code, cache) = rewritten;
        function.add_local_exact(STATE, WasmType::I32);
        function.set_body(code);
        module.globals.insert(
            cache.clone(),
            Global {
                name: cache,
                ty: WasmType::ref_null("$PropertyShape"),
                mutable: true,
                init: vec![W::ref_null(WasmType::ref_null("$PropertyShape"))],
            },
        );
    }
    if stats.constructors != 0 {
        install_helpers(module);
    }
}

fn helper(
    name: &str,
    params: &[(&str, WasmType)],
    result: Option<WasmType>,
    locals: &[(&str, WasmType)],
    body: &str,
) -> WatFunction {
    let mut function = WatFunction::new(name.trim_start_matches('$'));
    for (param, ty) in params {
        function.add_param(*param, ty);
    }
    if let Some(result) = result {
        function.add_result(result);
    }
    for (local, ty) in locals {
        function.add_local_exact(*local, ty.clone());
    }
    function.add_instruction(W::Identifier(crate::allocator::flat_body(body)));
    function
}

fn install_helpers(module: &mut WatModule) {
    // `(this, cached shape) -> state`: 0 when the receiver is not a fresh
    // ordinary object, 2 when it is but no shape is known yet, and 1 after
    // giving it the cached shape with undefined values.
    module.add_function(helper(
        INITIAL,
        &[
            ("$this", WasmType::Anyref),
            ("$cached", WasmType::ref_null("$PropertyShape")),
        ],
        Some(WasmType::I32),
        &[
            ("$object", WasmType::ref_null("$Object")),
            ("$map", WasmType::ref_null("$PropertyMap")),
            ("$count", WasmType::I32),
        ],
        "local.get $this ref.test (ref $Object) i32.eqz
        if i32.const 0 return end
        local.get $this ref.cast (ref $Object) local.tee $object
        struct.get $Object $value ref.is_null i32.eqz
        if i32.const 0 return end
        local.get $object local.tee $map
        struct.get $PropertyMap $shape global.get $fs_empty_property_shape ref.eq i32.eqz
        if i32.const 0 return end
        local.get $map struct.get $PropertyMap $identity i32.const 0 i32.lt_s
        if i32.const 0 return end
        local.get $map struct.get $PropertyMap $interner ref.is_null i32.eqz
        if i32.const 0 return end
        local.get $cached ref.is_null
        if i32.const 2 return end
        local.get $cached ref.as_non_null struct.get $PropertyShape $count i32.const 127 i32.and local.set $count
        local.get $map ref.null any local.get $count array.new $PropertyValuesArray
        struct.set $PropertyMap $values
        local.get $map local.get $count struct.set $PropertyMap $size
        local.get $map local.get $cached struct.set $PropertyMap $shape
        i32.const 1",
    ));
    // `(this, count) -> shape`: the receiver's compact shape when it has
    // exactly `count` properties, or null.
    module.add_function(helper(
        SHAPE,
        &[("$this", WasmType::Anyref), ("$count", WasmType::I32)],
        Some(WasmType::ref_null("$PropertyShape")),
        &[("$map", WasmType::ref_null("$PropertyMap"))],
        "local.get $this ref.test (ref $Object)
        if
            local.get $this ref.cast (ref $Object) local.tee $map
            struct.get $PropertyMap $size local.get $count i32.eq
            if local.get $map struct.get $PropertyMap $shape return end
        end
        ref.null $PropertyShape",
    ));
    // `(this, value, slot)`: a field's literal value in an installed shape.
    module.add_function(helper(
        VALUE,
        &[
            ("$this", WasmType::Anyref),
            ("$value", WasmType::Anyref),
            ("$slot", WasmType::I32),
        ],
        None,
        &[],
        "local.get $this ref.cast (ref $Object)
        struct.get $PropertyMap $values local.get $slot local.get $value
        array.set $PropertyValuesArray",
    ));
}
