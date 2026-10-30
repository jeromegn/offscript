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
//! A `new` of a class, through the class's own name, also remembers the
//! constructor it last saw with that constructor's prototype and its
//! construction metadata, when the constructor's own `prototype` is a
//! non-writable, non-configurable data property (as every class's is) and
//! it is neither bound, a Proxy nor a derived class: such a constructor's
//! prototype never changes, and nothing changes its metadata (only a
//! derived constructor's `super()` does). Another constructor (a
//! reassigned binding, another evaluation of the class) takes the general
//! path and replaces the remembered one when it qualifies.
//!
//! The helpers and caches are installed only into modules with classes, so
//! programs without classes compile as before.
use std::collections::BTreeSet;

use tarnik_ast::{
    Global, InstructionsListWrapped, WasmType, WatFunction, WatInstruction as W, WatModule,
};

const INITIAL: &str = "$fs_initial_fields";
const SHAPE: &str = "$fs_fields_shape";
const VALUE: &str = "$fs_initial_field";
const STATE: &str = "$fs_field_state";

const CACHEABLE: &str = "$fs_construct_cacheable";

#[derive(Debug, Default)]
pub(crate) struct Stats {
    /// Constructors whose leading fields are installed together.
    pub constructors: usize,
    /// Fields they install.
    pub fields: usize,
    /// `new` sites remembering their class's prototype and metadata.
    pub sites: usize,
}

/// A field value whose evaluation runs no code and observes nothing.
fn literal(value: &[W]) -> bool {
    match value {
        [W::RefNull(_)] => true,
        [W::GlobalGet(name)] => name.starts_with("$fs_constant_number_"),
        [W::F64Const(_), W::Call(call)] => call == "$new_number",
        [W::I32Const(_), W::RefI31] => true,
        [W::I32Const(_), W::Call(call)] => call == "$new_boolean",
        [W::I32Const(_), W::I32Const(_), W::Call(call)] => call == "$new_static_string",
        _ => false,
    }
}

/// A compact layout's most properties (`fs_property_transition`).
const MAX_FIELDS: usize = 16;

/// The leading `fs_define_field` calls of a constructor body after its
/// prologue: `(start, end, [(name, value)])`, stopping at the first field
/// whose value is not a literal or whose name repeats.
fn leading_fields(body: &[W]) -> Option<(usize, usize, Vec<(i32, Vec<W>)>)> {
    let start = body
        .iter()
        .position(|w| matches!(w, W::Call(name) if name == "$arguments_declared"))?
        + 1;
    let mut at = start;
    let mut fields: Vec<(i32, Vec<W>)> = Vec::new();
    'fields: while fields.len() < MAX_FIELDS {
        let [W::LocalGet(this), W::I32Const(name), rest @ ..] = &body[at..] else {
            break;
        };
        if this != "$this" || fields.iter().any(|(known, _)| known == name) {
            break;
        }
        for length in 1..=3 {
            if rest.get(length) == Some(&W::call("$fs_define_field")) && literal(&rest[..length]) {
                fields.push((*name, rest[..length].to_vec()));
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
    sites(module, functions, &mut stats);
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

/// The data offsets of UTF-16 strings in `wanted`.
fn names(module: &WatModule, wanted: &BTreeSet<String>) -> BTreeSet<i32> {
    module
        .data
        .iter()
        .filter(|(_, bytes)| bytes.len() % 2 == 0)
        .filter(|(_, bytes)| {
            let units: Vec<u16> = bytes
                .chunks_exact(2)
                .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                .collect();
            String::from_utf16(&units).is_ok_and(|name| wanted.contains(&name))
        })
        .filter_map(|(offset, _)| i32::try_from(*offset).ok())
        .collect()
}

/// The locals of a `new` site as `translate_new` lowers it, from its
/// `fs_require_constructor` call: constructor, prototype, new instance,
/// metadata, and the number of instructions the site spans.
struct Site {
    constructor: String,
    defer: String,
    prototype: String,
    instance: String,
    metadata: String,
}

const SITE_LENGTH: usize = 12;

fn site(code: &[W]) -> Option<Site> {
    let [
        W::Call(require),
        W::LocalTee(constructor),
        W::RefCast(_),
        W::Call(defer_test),
        W::LocalSet(defer),
        W::LocalGet(defer_again),
        W::I32Eqz,
        W::If {
            then,
            r#else: Some(otherwise),
        },
        W::LocalGet(constructor_again),
        W::RefCast(_),
        W::Call(create_metadata),
        W::LocalSet(metadata),
        ..,
    ] = code
    else {
        return None;
    };
    if require != "$fs_require_constructor"
        || defer_test != "$fs_should_defer_receiver_allocation"
        || create_metadata != "$fs_create_constructor_metadata"
        || defer != defer_again
        || constructor != constructor_again
    {
        return None;
    }
    let then = then.borrow();
    let [
        W::LocalGet(c),
        W::RefCast(_),
        W::Call(prototype_of),
        W::LocalSet(prototype),
        W::Call(create),
        W::LocalSet(instance),
        W::LocalGet(i),
        W::RefCast(_),
        W::LocalGet(p),
        W::Call(initialize),
    ] = then.as_slice()
    else {
        return None;
    };
    let otherwise = otherwise.borrow();
    let [W::RefNull(_), W::LocalSet(no_instance)] = otherwise.as_slice() else {
        return None;
    };
    (c == constructor
        && prototype_of == "$fs_constructor_prototype"
        && create == "$create_object"
        && initialize == "$initialize_instance_prototype"
        && i == instance
        && p == prototype
        && no_instance == instance)
        .then(|| Site {
            constructor: constructor.clone(),
            defer: defer.clone(),
            prototype: prototype.clone(),
            instance: instance.clone(),
            metadata: metadata.clone(),
        })
}

/// Whether the callee local read just before `at` was last set, in this
/// list, from a read of one of `classes` by name.
fn class_callee(list: &[W], at: usize, classes: &BTreeSet<i32>) -> bool {
    let Some(W::LocalGet(callee)) = at.checked_sub(1).map(|i| &list[i]) else {
        return false;
    };
    let Some(set) = list[..at - 1]
        .iter()
        .rposition(|w| *w == W::local_set(callee))
    else {
        return false;
    };
    matches!(list.get(set.wrapping_sub(3)..set),
        Some([W::LocalGet(scope), W::I32Const(id), W::Call(read)])
            if scope == "$scope" && read == "$get_variable" && classes.contains(id))
}

fn cached_site(site: &Site, index: usize) -> Vec<W> {
    let constructor = || W::local_get(&site.constructor);
    let function = || W::ref_cast(WasmType::r#ref("$Function"));
    let [cached_constructor, cached_prototype, cached_metadata] = site_globals(index);
    vec![
        W::call("$fs_require_constructor"),
        W::local_tee(&site.constructor),
        function(),
        W::call("$fs_should_defer_receiver_allocation"),
        W::local_set(&site.defer),
        W::local_get(&site.defer),
        W::I32Eqz,
        W::r#if(
            vec![
                constructor(),
                W::global_get(&cached_constructor),
                W::RefEq,
                W::r#if(
                    vec![
                        W::global_get(&cached_prototype),
                        W::local_set(&site.prototype),
                        W::global_get(&cached_metadata),
                        W::local_set(&site.metadata),
                    ],
                    Some(vec![
                        constructor(),
                        function(),
                        W::call("$fs_constructor_prototype"),
                        W::local_set(&site.prototype),
                        constructor(),
                        function(),
                        W::call("$fs_create_constructor_metadata"),
                        W::local_set(&site.metadata),
                        constructor(),
                        W::call(CACHEABLE),
                        W::r#if(
                            vec![
                                constructor(),
                                W::global_set(&cached_constructor),
                                W::local_get(&site.prototype),
                                W::global_set(&cached_prototype),
                                W::local_get(&site.metadata),
                                W::global_set(&cached_metadata),
                            ],
                            None,
                        ),
                    ]),
                ),
                W::call("$create_object"),
                W::local_set(&site.instance),
                W::local_get(&site.instance),
                W::ref_cast(WasmType::r#ref("$Object")),
                W::local_get(&site.prototype),
                W::call("$initialize_instance_prototype"),
            ],
            Some(vec![
                W::ref_null(WasmType::ref_null("$Object")),
                W::local_set(&site.instance),
                constructor(),
                function(),
                W::call("$fs_create_constructor_metadata"),
                W::local_set(&site.metadata),
            ]),
        ),
    ]
}

fn site_globals(index: usize) -> [String; 3] {
    [
        format!("$fs_new_constructor_{index}"),
        format!("$fs_new_prototype_{index}"),
        format!("$fs_new_metadata_{index}"),
    ]
}

fn rewrite_sites(list: &InstructionsListWrapped, classes: &BTreeSet<i32>, next: &mut usize) {
    let mut code = list.borrow_mut();
    let mut at = 0;
    while at < code.len() {
        if let Some(site) = site(&code[at..])
            && class_callee(&code, at, classes)
        {
            let cached = cached_site(&site, *next);
            *next += 1;
            let length = cached.len();
            code.splice(at..at + SITE_LENGTH, cached);
            at += length;
            continue;
        }
        match &code[at] {
            W::Block { instructions, .. } | W::Loop { instructions, .. } => {
                rewrite_sites(instructions, classes, next)
            }
            W::If { then, r#else } => {
                rewrite_sites(then, classes, next);
                if let Some(otherwise) = r#else {
                    rewrite_sites(otherwise, classes, next);
                }
            }
            W::Try {
                try_block,
                catches,
                catch_all,
            } => {
                rewrite_sites(try_block, classes, next);
                for (_, clause) in catches {
                    rewrite_sites(clause, classes, next);
                }
                if let Some(clause) = catch_all {
                    rewrite_sites(clause, classes, next);
                }
            }
            _ => {}
        }
        at += 1;
    }
}

fn sites(module: &mut WatModule, functions: &[String], stats: &mut Stats) {
    // Class constructors reject calls without `new` near their start (a
    // top-level test); their generated names start with the class's name.
    let rejects_calls = |list: &[W]| {
        list.iter().take(16).any(|w| {
            matches!(w, W::If { then, .. }
                if matches!(then.borrow().as_slice(),
                    [W::Call(name)] if name == "$fs_class_constructor_call_error"))
        })
    };
    let classes: BTreeSet<String> = functions
        .iter()
        .filter(|name| {
            module
                .get_function(name)
                .is_some_and(|f| rejects_calls(&f.body.borrow()))
        })
        .filter_map(|name| name.rsplit_once('-').map(|(class, _)| class.to_owned()))
        .collect();
    if classes.is_empty() {
        return;
    }
    let ids = names(module, &classes);
    let Some(prototype) = names(module, &BTreeSet::from(["prototype".to_owned()]))
        .into_iter()
        .next()
    else {
        return;
    };
    let mut next = 0;
    let top = crate::backend::top_level(module);
    for name in functions.iter().chain(&top).map(String::as_str) {
        if let Some(function) = module.get_function_mut(name) {
            rewrite_sites(&function.body, &ids, &mut next);
        }
    }
    for index in 0..next {
        let types = [
            WasmType::ref_null("$Function"),
            WasmType::Anyref,
            WasmType::ref_null("$FunctionMetadata"),
        ];
        for (global, ty) in site_globals(index).into_iter().zip(types) {
            let init = vec![if ty == WasmType::Anyref {
                W::ref_null_any()
            } else {
                W::ref_null(ty.clone())
            }];
            module.globals.insert(
                global.clone(),
                Global {
                    name: global,
                    ty,
                    mutable: true,
                    init,
                },
            );
        }
    }
    if next != 0 {
        // `(constructor) -> i32`: whether its prototype can never change.
        module.add_function(helper(
            CACHEABLE,
            &[("$constructor", WasmType::ref_null("$Function"))],
            Some(WasmType::I32),
            &[("$property", WasmType::ref_null("$Property"))],
            &format!(
                "local.get $constructor ref.as_non_null struct.get $Function $builtin
                i32.const 16 i32.and
                if i32.const 0 return end
                local.get $constructor ref.as_non_null call $fs_function_properties
                i32.const {prototype} call $propertymap_get local.tee $property ref.is_null
                if i32.const 0 return end
                local.get $property ref.as_non_null struct.get $Property $flags
                i32.const 29 i32.and i32.eqz"
            ),
        ));
    }
    stats.sites = next;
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
            ("$keys", WasmType::ref_null("$I32Array")),
            ("$count", WasmType::I32),
            ("$i", WasmType::I32),
            ("$filter", WasmType::I64),
        ],
        "local.get $this ref.test (ref $Object) i32.eqz
        if i32.const 0 return end
        local.get $this ref.cast (ref $Object) local.tee $object
        struct.get $Object $value ref.is_null i32.eqz
        if i32.const 0 return end
        local.get $object struct.get $Object $properties local.tee $map
        struct.get $PropertyMap $shape global.get $fs_empty_property_shape ref.eq i32.eqz
        if i32.const 0 return end
        local.get $map struct.get $PropertyMap $identity i32.const 0 i32.lt_s
        if i32.const 0 return end
        local.get $map struct.get $PropertyMap $interner ref.is_null i32.eqz
        if i32.const 0 return end
        local.get $cached ref.is_null
        if i32.const 2 return end
        local.get $cached ref.as_non_null struct.get $PropertyShape $keys local.tee $keys
        array.len local.set $count
        block $done loop $bits
            local.get $i local.get $count i32.ge_u br_if $done
            local.get $filter
            local.get $keys local.get $i array.get $I32Array call $fs_property_key_bit
            i64.or local.set $filter
            local.get $i i32.const 1 i32.add local.set $i
            br $bits
        end end
        local.get $map local.get $filter struct.set $PropertyMap $key_filter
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
            local.get $this ref.cast (ref $Object) struct.get $Object $properties local.tee $map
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
        "local.get $this ref.cast (ref $Object) struct.get $Object $properties
        struct.get $PropertyMap $values local.get $slot local.get $value
        array.set $PropertyValuesArray",
    ));
}
