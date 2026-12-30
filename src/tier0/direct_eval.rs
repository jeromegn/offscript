//! Direct oxc class/object evaluation using the runtime's existing typed helpers.
use super::*;

// Stable indices are bytecode ABI. No argument arrays or host calls are needed:
// operands live in the interpreter's existing, bounded register window.
const CALLS: &[&str] = &[
    "$fs_tier0_initializer_name",
    "$fs_tier0_default_base_function",
    "$fs_tier0_default_derived_function",
    "$fs_tier0_class_setup",
    "$fs_nonconstructible_without_prototype",
    "$fs_define_class_method",
    "$fs_define_class_accessor",
    "$fs_define_literal_method",
    "$fs_define_literal_property",
    "$fs_define_literal_accessor_named",
    "$fs_set_function_home_object",
    "$fs_tier0_class_field",
    "$fs_define_class_static_field_str",
    "$call_function",
    "$fs_install_private_environment",
    "$fs_private_environment_at",
    "$fs_configure_private_descriptor",
    "$fs_define_private_callable",
    "$fs_define_private_field",
    "$fs_async_function",
    "$fs_generator_function",
    "$fs_async_generator_function",
    "$fs_define_literal_accessor",
    "$fs_async_resource_scope_create",
    "$fs_async_resource_scope_add_await",
    "$fs_async_resource_scope_add_sync",
    "$fs_async_stack_begin",
    "$fs_async_resource_next",
    "$fs_async_resource_is_sync",
    "$fs_async_resource_is_plain_sync",
    "$fs_async_resource_is_nullish",
    "$fs_async_resource_call",
    "$fs_async_resource_scope_suppressed_error",
    "$fs_async_resource_scope_rejected",
    "$fs_tier0_class_field_run",
    "$fs_define_class_method_named",
    "$fs_define_class_accessor_named",
    "$fs_annexb_call_assignment_error",
];

/// Class definitions the interpreter compiled (OFFSCRIPT_TIER_STATS):
/// classes, those with an implicit base or derived constructor (a runtime
/// function, never interpreted), instance fields in literal runs, and
/// instance fields with an initialiser function (interpreted bodies that
/// never tier up: tier0::direct `emit_initializers`).
pub(crate) static CLASS_STATS: [std::sync::atomic::AtomicUsize; 5] = [const { std::sync::atomic::AtomicUsize::new(0) }; 5];
fn class_stat(index: usize) {
    CLASS_STATS[index].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

pub(super) fn install(module: &mut WatModule) {
    crate::ecmascript::raw(module, "fs_tier0_class_setup",
        &[("$constructor", T::r#ref("$Function")), ("$super", T::Anyref), ("$derived", T::I32)],
        Some(T::Anyref), &[("$prototype", T::Anyref), ("$parent", T::Anyref)],
        "local.get $constructor local.get $constructor struct.get $Function $strict i32.const 1 i32.or struct.set $Function $strict
        local.get $derived if
          local.get $constructor call $fs_mark_derived_class_constructor
          local.get $super call $is_null if
            i32.const 2 ref.i31 local.set $parent
          else
            local.get $super call $fs_require_constructor drop
            local.get $super call $fs_check_superclass
            local.get $super i32.const {{prototype}} call $get_property_value local.tee $parent call $fs_check_superclass_prototype
          end
          local.get $parent call $Object_create_simple local.set $prototype
          local.get $constructor i32.const {{prototype}} local.get $prototype call $set_property_value
          local.get $prototype local.get $constructor call $fs_define_class_constructor_link
          local.get $constructor local.get $super call $fs_set_class_heritage_prototype
        else
          local.get $constructor i32.const {{prototype}} call $get_property_value local.set $prototype
        end
        local.get $constructor call $fs_class_prototype_readonly
        local.get $constructor local.get $prototype call $fs_set_function_home_object");
    // Bind the static name through the same module prefix as all runtime code.
    // ecmascript::raw does not resolve interpolation markers.
    let (key, _) = module.add_data(
        "prototype"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect(),
    );
    let function = module.get_function_mut("fs_tier0_class_setup").unwrap();
    let mut body = function.body.borrow_mut();
    for instruction in body.iter_mut() {
        if let W::Identifier(text) = instruction {
            *text = text.replace("{{prototype}}", &key.to_string());
        }
    }
    drop(body);
    crate::ecmascript::raw(
        module,
        "fs_tier0_initializer_name",
        &[("$function", T::r#ref("$Function")), ("$key", T::Anyref)],
        Some(T::Anyref),
        &[],
        "local.get $function local.get $key struct.set $Function $this local.get $function",
    );
    let field = "$fs_direct_field";
    let fields = "$fs_direct_fields";
    module.add_type(
        field,
        T::Struct(vec![
            tarnik_ast::StructField {
                name: Some("$key".into()),
                ty: T::Anyref,
                mutable: false,
            },
            tarnik_ast::StructField {
                name: Some("$initializer".into()),
                ty: T::Anyref,
                mutable: false,
            },
            tarnik_ast::StructField {
                name: Some("$environment".into()),
                ty: T::Anyref,
                mutable: false,
            },
            tarnik_ast::StructField {
                name: Some("$flags".into()),
                ty: T::I32,
                mutable: false,
            },
            tarnik_ast::StructField {
                name: Some("$next".into()),
                ty: T::ref_null(field),
                mutable: true,
            },
        ]),
    );
    module.add_type(
        fields,
        T::Struct(vec![
            tarnik_ast::StructField {
                name: Some("$first".into()),
                ty: T::ref_null(field),
                mutable: true,
            },
            tarnik_ast::StructField {
                name: Some("$last".into()),
                ty: T::ref_null(field),
                mutable: true,
            },
        ]),
    );
    crate::ecmascript::raw(module, "fs_tier0_class_field",
        &[("$constructor", T::r#ref("$Function")), ("$key", T::Anyref), ("$initializer", T::Anyref), ("$environment", T::Anyref), ("$flags", T::I32)], None,
        &[("$fields", T::r#ref(fields)), ("$entry", T::r#ref(field)), ("$last", T::ref_null(field))],
        "local.get $constructor struct.get $Function $this ref.test (ref $fs_direct_fields) if (result (ref $fs_direct_fields))
           local.get $constructor struct.get $Function $this ref.cast (ref $fs_direct_fields)
         else
           ref.null $fs_direct_field ref.null $fs_direct_field struct.new $fs_direct_fields
         end local.set $fields
         local.get $constructor local.get $fields struct.set $Function $this
         local.get $key local.get $initializer local.get $environment local.get $flags ref.null $fs_direct_field struct.new $fs_direct_field local.set $entry
         local.get $fields struct.get $fs_direct_fields $last local.tee $last ref.is_null if
           local.get $fields local.get $entry struct.set $fs_direct_fields $first
         else
           local.get $last ref.as_non_null local.get $entry struct.set $fs_direct_field $next
         end
         local.get $fields local.get $entry struct.set $fs_direct_fields $last");
    // A field of a run (FieldDefineRun, flags 4): joins the class's last
    // entry when that is a run, else starts one. `fresh` is 0 for an ordinary
    // literal value, 1 for a fresh `{}` object in the class's definition realm,
    // or 2 for a fresh `[]` array in the class's definition realm.
    crate::ecmascript::raw(module, "fs_tier0_class_field_run",
        &[("$constructor", T::r#ref("$Function")), ("$key", T::I32), ("$value", T::Anyref), ("$fresh", T::I32)], None,
        &[("$last", T::ref_null(field))],
        "local.get $fresh i32.const 1 i32.eq if
           local.get $key i32.const 1073741824 i32.or local.set $key
           global.get $global_object_prototype local.set $value
         else local.get $fresh i32.const 2 i32.eq if
           local.get $key i32.const 536870912 i32.or local.set $key
           global.get $global_array_prototype local.set $value
         end end
         local.get $constructor struct.get $Function $this ref.test (ref $fs_direct_fields) if
           local.get $constructor struct.get $Function $this ref.cast (ref $fs_direct_fields) struct.get $fs_direct_fields $last local.tee $last
           ref.is_null i32.eqz if
             local.get $last ref.as_non_null struct.get $fs_direct_field $flags i32.const 4 i32.eq if
               local.get $last ref.as_non_null struct.get $fs_direct_field $environment ref.cast (ref $FieldDefineRun)
               local.get $key local.get $value call $fs_field_define_run_add
               return
             end
           end
         end
         local.get $constructor ref.null any ref.null any local.get $key local.get $value call $fs_field_define_run_new
         i32.const 4 call $fs_tier0_class_field");
    crate::ecmascript::raw(module, "fs_tier0_direct_initialize_fields",
        &[("$constructor", T::r#ref("$Function")), ("$this", T::Anyref)], None,
        &[("$entry", T::ref_null(field)), ("$initializer", T::Anyref), ("$value", T::Anyref)],
        "local.get $constructor struct.get $Function $this ref.cast (ref $fs_direct_fields) struct.get $fs_direct_fields $first local.set $entry
         block $done loop $next
           local.get $entry ref.is_null br_if $done
           local.get $entry ref.as_non_null struct.get $fs_direct_field $flags i32.const 4 i32.eq if
             local.get $this local.get $entry ref.as_non_null struct.get $fs_direct_field $environment ref.cast (ref $FieldDefineRun)
             call $fs_field_define_run
           else
           local.get $entry ref.as_non_null struct.get $fs_direct_field $flags i32.const 2 i32.and if
             local.get $this local.get $entry ref.as_non_null struct.get $fs_direct_field $environment ref.cast (ref $PrivateEnvironment)
             local.get $entry ref.as_non_null struct.get $fs_direct_field $key call $fs_tier0_recipe_int call $fs_brand_private_element
           else
           local.get $entry ref.as_non_null struct.get $fs_direct_field $initializer local.tee $initializer ref.is_null if
             ref.null any local.set $value
           else
             local.get $initializer local.get $this global.get $fs_empty_js_args ref.null any call $call_function local.set $value
           end
           local.get $entry ref.as_non_null struct.get $fs_direct_field $flags i32.const 8 i32.eq if
             local.get $this local.get $entry ref.as_non_null struct.get $fs_direct_field $key call $fs_tier0_recipe_int
             local.get $value call $fs_define_field
           else
           local.get $entry ref.as_non_null struct.get $fs_direct_field $flags i32.const 1 i32.and if
             local.get $this local.get $entry ref.as_non_null struct.get $fs_direct_field $environment ref.cast (ref $PrivateEnvironment)
             local.get $entry ref.as_non_null struct.get $fs_direct_field $key call $fs_tier0_recipe_int local.get $value call $fs_define_private_field
           else
             local.get $this local.get $entry ref.as_non_null struct.get $fs_direct_field $key local.get $value call $fs_define_class_field
           end end end end
           local.get $entry ref.as_non_null struct.get $fs_direct_field $next local.set $entry br $next
         end end");

    let mut handlers = Vec::new();
    for name in CALLS {
        let Some(function) = module.get_function_exact(name) else {
            handlers.push("unreachable".to_string());
            continue;
        };
        let mut code = String::new();
        for (i, (_, ty)) in function.params.iter().enumerate() {
            code.push_str(&format!(
                "local.get $base i32.const {i} i32.add table.get $fs_tier0_registers "
            ));
            match ty {
                T::I32 => code.push_str("call $fs_tier0_recipe_int "),
                T::Anyref => {}
                other => code.push_str(&format!("ref.cast {other} ")),
            }
        }
        code.push_str(&format!("call {name} "));
        match function.results.first() {
            Some(T::I32) => code.push_str("call $fs_tier0_recipe_box "),
            None => code.push_str("ref.null any "),
            _ => {}
        }
        code.push_str("return ");
        handlers.push(code);
    }
    let mut code = String::new();
    for i in 0..handlers.len() {
        code.push_str(&format!("block $call_{i} "));
    }
    code.push_str("local.get $call br_table ");
    for i in 0..handlers.len() {
        code.push_str(&format!("$call_{i} "));
    }
    code.push_str("$call_0 ");
    for handler in handlers.iter().rev() {
        code.push_str("end ");
        code.push_str(handler);
    }
    code.push_str("unreachable");
    crate::ecmascript::raw(
        module,
        "fs_tier0_intrinsic",
        &[("$call", T::I32), ("$base", T::I32)],
        Some(T::Anyref),
        &[],
        &code,
    );
}

/// Whether a class element's literal key can be passed as an interned name:
/// nonempty, and not starting with a digit or '-' (so never an array index or
/// other canonical numeric string, whose property order and handling stay on
/// the string path).
fn plain_class_name(name: &str) -> bool {
    match name.as_bytes().first() {
        None => false,
        Some(first) => !first.is_ascii_digit() && *first != b'-',
    }
}

#[derive(Clone, Copy)]
pub(super) enum Arg<'a> {
    Register(u16),
    Integer(u32),
    Name(&'a str),
    Scope,
    Undefined,
}
impl<'a> Emitter<'a, '_> {
    pub(super) fn intrinsic(&mut self, name: &str, args: &[Arg<'a>]) -> Option<()> {
        let mark = self.next;
        for arg in args {
            let slot = self.temp()?;
            match *arg {
                Arg::Register(register) => self.reg_op(Op::Load, register),
                Arg::Integer(integer) => {
                    self.op(Op::Integer);
                    self.body.code.extend(integer.to_le_bytes());
                }
                Arg::Name(name) => self.name(Op::Integer, name),
                Arg::Scope => self.op(Op::CurrentScope),
                Arg::Undefined => self.op(Op::Undefined),
            }
            self.reg_op(Op::Store, slot);
        }
        self.op(Op::Intrinsic);
        self.body.code.push(
            CALLS
                .iter()
                .position(|&candidate| candidate == name)
                .expect("intrinsic ABI") as u8,
        );
        self.word(mark);
        for register in mark..self.next {
            self.clear(register);
        }
        self.next = mark;
        Some(())
    }
    fn method_closure(&mut self, f: &'a Function<'a>) -> Option<()> {
        let id = self.field_captures.scopes[f.scope_id.get()?.index()].function;
        let record = &self.field_captures.functions[id as usize];
        self.closure(oxc_span::Span::new(record.start.byte, record.end.byte));
        Some(())
    }
    fn class_key(&mut self, key: &'a PropertyKey<'a>, computed: bool) -> Option<u16> {
        if !computed {
            if let PropertyKey::StaticIdentifier(id) = key {
                self.string(id.name.encode_utf16().collect());
            } else {
                self.expr(key.as_expression()?)?;
            }
        } else {
            self.expr(key.as_expression()?)?;
        }
        self.op(Op::PropertyKey);
        let register = self.temp()?;
        self.reg_op(Op::Store, register);
        Some(register)
    }
    pub(super) fn direct_object_method(
        &mut self,
        property: &'a ObjectProperty<'a>,
        object: u16,
    ) -> Option<()> {
        let mark = self.next;
        let key = self.class_key(&property.key, property.computed)?;
        let Expression::FunctionExpression(function) = &property.value else {
            return self.unsupported("literal method body");
        };
        let generator = function.generator;
        self.method_closure(function)?;
        let function = self.temp()?;
        self.reg_op(Op::Store, function);
        if !generator {
            self.intrinsic(
                "$fs_nonconstructible_without_prototype",
                &[Arg::Register(function)],
            )?;
        }
        self.reg_op(Op::Store, function);
        if property.kind == PropertyKind::Init {
            self.intrinsic(
                "$fs_define_literal_method",
                &[
                    Arg::Register(object),
                    Arg::Register(key),
                    Arg::Register(function),
                ],
            )?;
        } else {
            self.intrinsic(
                "$fs_define_literal_accessor",
                &[
                    Arg::Register(object),
                    Arg::Register(key),
                    Arg::Register(function),
                    Arg::Integer(u32::from(property.kind == PropertyKind::Set)),
                ],
            )?;
        }
        for register in mark..self.next {
            self.clear(register);
        }
        self.next = mark;
        Some(())
    }
    pub(super) fn named_initializer(&mut self, expression: &'a Expression<'a>) -> Option<()> {
        let mark = self.next;
        self.op(Op::InitializerName);
        let key = self.temp()?;
        self.reg_op(Op::Store, key);
        self.direct_key_expr(expression, key)?;
        if Self::anonymous(expression) {
            self.reg_op(Op::FunctionKey, key);
        }
        self.clear(key);
        self.next = mark;
        Some(())
    }
    pub(super) fn direct_key_expr(
        &mut self,
        expression: &'a Expression<'a>,
        key: u16,
    ) -> Option<()> {
        match expression {
            Expression::ParenthesizedExpression(p) => self.direct_key_expr(&p.expression, key),
            Expression::ClassExpression(class) => self.direct_class_inner(class, None, Some(key)),
            _ => self.expr(expression),
        }
    }
    pub(super) fn direct_class(
        &mut self,
        class: &'a Class<'a>,
        inferred: Option<&'a str>,
    ) -> Option<()> {
        let result = self.direct_class_inner(class, inferred, None);
        if result.is_none() && crate::lazy::stats() {
            eprintln!(
                "offscript-direct-class-blocker: {}..{}",
                class.span.start, class.span.end
            );
        }
        result
    }
    fn direct_class_inner(
        &mut self,
        class: &'a Class<'a>,
        inferred: Option<&'a str>,
        inferred_key: Option<u16>,
    ) -> Option<()> {
        // Unsupported elements retain the complete class evaluation context.
        if (inferred.is_some() || inferred_key.is_some())
            && self
                .field_captures
                .native_classes
                .contains(&class.span.start)
        {
            return self.unsupported("contextual class named evaluation");
        }
        if self
            .field_captures
            .native_classes
            .contains(&class.span.start)
            || class.body.body.iter().any(|e| {
                !matches!(
                    e,
                    ClassElement::MethodDefinition(_)
                        | ClassElement::PropertyDefinition(_)
                        | ClassElement::StaticBlock(_)
                )
            })
        {
            self.op(Op::Closure);
            self.body.islands.push((
                self.body.code.len(),
                1,
                0,
                self.heap_environments(),
                (class.span.start, class.span.end),
            ));
            self.body.code.extend(0u32.to_le_bytes());
            return Some(());
        }
        let mut private = Vec::new();
        for element in &class.body.body {
            let (key, kind, is_static) = match element {
                ClassElement::MethodDefinition(m) => (
                    &m.key,
                    if matches!(
                        m.kind,
                        MethodDefinitionKind::Get | MethodDefinitionKind::Set
                    ) {
                        5
                    } else {
                        3
                    },
                    m.r#static,
                ),
                ClassElement::PropertyDefinition(p) => (&p.key, 1, p.r#static),
                _ => continue,
            };
            if let PropertyKey::PrivateIdentifier(id) = key {
                if !private.iter().any(|(name, _, _)| *name == id.name.as_str()) {
                    private.push((id.name.as_str(), kind + u32::from(is_static), is_static));
                }
            }
        }
        let mark = self.next;
        let entered = if let Some(id) = &class.id {
            let key = self.name_index(id.name.as_str());
            self.enter_layout(LexicalLayout {
                bindings: vec![LexicalBinding {
                    key,
                    flags: 1,
                    release: false, symbol: u32::MAX,
                }],
                captured: true, stats: 0, frame: None,
            })?
        } else if !private.is_empty() {
            self.enter_layout(LexicalLayout {
                bindings: Vec::new(),
                captured: true, stats: 0, frame: None,
            })?
        } else {
            false
        };
        let superclass = self.temp()?;
        if let Some(heritage) = &class.heritage {
            self.expr(&heritage.expression)?;
        } else {
            self.op(Op::Undefined);
        }
        self.reg_op(Op::Store, superclass);
        let constructor = self.temp()?;
        let mut constructor_record = None;
        class_stat(0);
        if let Some(method) = class.body.body.iter().find_map(|e| match e {
            ClassElement::MethodDefinition(m) if m.kind == MethodDefinitionKind::Constructor => {
                Some(m)
            }
            _ => None,
        }) {
            constructor_record =
                Some(self.field_captures.scopes[method.value.scope_id.get()?.index()].function);
            self.method_closure(&method.value)?;
        } else {
            class_stat(if class.heritage.is_some() { 2 } else { 1 });
            self.intrinsic(
                if class.heritage.is_some() {
                    "$fs_tier0_default_derived_function"
                } else {
                    "$fs_tier0_default_base_function"
                },
                &[Arg::Scope, Arg::Undefined],
            )?;
        }
        self.op(Op::ClassSource);
        self.body.class_sources.push((
            self.body.code.len(),
            class.span.start,
            class.span.end,
            constructor_record,
        ));
        self.body.code.extend(0u32.to_le_bytes());
        if let Some(name) = class.id.as_ref().map(|id| id.name.as_str()).or(inferred) {
            self.function_name(name);
        } else if let Some(key) = inferred_key {
            self.reg_op(Op::FunctionKey, key);
        }
        self.reg_op(Op::Store, constructor);
        self.intrinsic(
            "$fs_tier0_class_setup",
            &[
                Arg::Register(constructor),
                Arg::Register(superclass),
                Arg::Integer(u32::from(class.heritage.is_some())),
            ],
        )?;
        self.reg_op(Op::Load, constructor);
        self.name(Op::Get, "prototype");
        let prototype = self.temp()?;
        self.reg_op(Op::Store, prototype);
        let environment = self.temp()?;
        if !private.is_empty() {
            let instance_slots = private.iter().filter(|(_, _, stat)| !*stat).count() as u32;
            self.intrinsic(
                "$fs_install_private_environment",
                &[
                    Arg::Scope,
                    Arg::Integer(private.len() as u32),
                    Arg::Integer(instance_slots),
                    Arg::Integer(private.len() as u32 - instance_slots),
                ],
            )?;
            self.intrinsic("$fs_private_environment_at", &[Arg::Scope, Arg::Integer(0)])?;
            self.reg_op(Op::Store, environment);
            let mut slots = [0, 0];
            for (slot, &(_, kind, is_static)) in private.iter().enumerate() {
                let storage = &mut slots[usize::from(is_static)];
                self.intrinsic(
                    "$fs_configure_private_descriptor",
                    &[
                        Arg::Register(environment),
                        Arg::Integer(slot as u32),
                        Arg::Integer(kind),
                        Arg::Integer(*storage),
                    ],
                )?;
                *storage += 1;
                if !is_static && matches!(kind, 3 | 5) {
                    self.intrinsic(
                        "$fs_tier0_class_field",
                        &[
                            Arg::Register(constructor),
                            Arg::Integer(slot as u32),
                            Arg::Undefined,
                            Arg::Register(environment),
                            Arg::Integer(2),
                        ],
                    )?;
                }
            }
        } else {
            self.op(Op::Undefined);
            self.reg_op(Op::Store, environment);
        }
        let mut static_fields = Vec::new();
        for element in &class.body.body {
            if let ClassElement::StaticBlock(block) = element {
                self.closure(block.span);
                let initializer = self.temp()?;
                self.reg_op(Op::Store, initializer);
                self.intrinsic(
                    "$fs_set_function_home_object",
                    &[Arg::Register(initializer), Arg::Register(constructor)],
                )?;
                static_fields.push((0, initializer, true, Some(u32::MAX)));
                continue;
            }
            if let ClassElement::PropertyDefinition(property) = element {
                let saved = self.next;
                // A public instance field named by an identifier or non-index
                // string literal, with a literal/empty-container value or none:
                // part of a run (FieldDefineRun), no Tier-0 initialiser closure.
                let run_kind = |value: &Expression<'_>| -> Option<u32> {
                    match value.get_inner_expression() {
                        Expression::NumericLiteral(_)
                        | Expression::StringLiteral(_)
                        | Expression::BooleanLiteral(_)
                        | Expression::NullLiteral(_) => Some(0),
                        Expression::UnaryExpression(u)
                            if u.operator == oxc_syntax::operator::UnaryOperator::UnaryNegation
                                && matches!(u.argument, Expression::NumericLiteral(_)) =>
                        {
                            Some(0)
                        }
                        Expression::ObjectExpression(o) if o.properties.is_empty() => Some(1),
                        Expression::ArrayExpression(a) if a.elements.is_empty() => Some(2),
                        _ => None,
                    }
                };
                let run_name = match &property.key {
                    PropertyKey::StaticIdentifier(id) => Some(id.name.as_str()),
                    PropertyKey::StringLiteral(s) => s.value.as_str().filter(|&name| {
                        name != "-0" && !name.bytes().next().is_some_and(|b| b.is_ascii_digit())
                    }),
                    _ => None,
                };
                if let Some(field_name) = run_name
                    && !property.r#static
                    && !property.computed
                    && property.decorators.is_empty()
                    && field_name != "__proto__"
                    && let Some(fresh) = match &property.value {
                        Some(v) => run_kind(v),
                        None => Some(0),
                    }
                {
                    match (&property.value, fresh) {
                        (Some(value), 0) => self.expr(value)?,
                        _ => self.op(Op::Undefined),
                    }
                    let value = self.temp()?;
                    self.reg_op(Op::Store, value);
                    self.intrinsic(
                        "$fs_tier0_class_field_run",
                        &[
                            Arg::Register(constructor),
                            Arg::Name(field_name),
                            Arg::Register(value),
                            Arg::Integer(fresh),
                        ],
                    )?;
                    class_stat(3);
                    for register in saved..self.next {
                        self.clear(register);
                    }
                    self.next = saved;
                    continue;
                }
                let private_slot = if let PropertyKey::PrivateIdentifier(id) = &property.key {
                    Some(
                        private
                            .iter()
                            .position(|&(name, _, _)| name == id.name.as_str())?
                            as u32,
                    )
                } else {
                    None
                };
                let key = if let Some(slot) = private_slot {
                    let key = self.temp()?;
                    self.op(Op::Integer);
                    self.body.code.extend(slot.to_le_bytes());
                    self.reg_op(Op::Store, key);
                    key
                } else {
                    self.class_key(&property.key, property.computed)?
                };
                let initializer = self.temp()?;
                if let Some(&record) = self
                    .field_captures
                    .field_initializers
                    .get(&(property.span.start, property.span.end))
                {
                    if !property.r#static { class_stat(4); }
                    let f = &self.field_captures.functions[record as usize];
                    self.closure(oxc_span::Span::new(f.start.byte, f.end.byte));
                    self.reg_op(Op::Store, initializer);
                    self.intrinsic(
                        "$fs_set_function_home_object",
                        &[
                            Arg::Register(initializer),
                            Arg::Register(if property.r#static {
                                constructor
                            } else {
                                prototype
                            }),
                        ],
                    )?;
                } else {
                    self.op(Op::Undefined);
                }
                self.reg_op(Op::Store, initializer);
                if self
                    .field_captures
                    .initializer_names
                    .contains(&property.span.start)
                {
                    let name = if let PropertyKey::PrivateIdentifier(id) = &property.key {
                        self.string(format!("#{}", id.name).encode_utf16().collect());
                        self.op(Op::PropertyKey);
                        let name = self.temp()?;
                        self.reg_op(Op::Store, name);
                        name
                    } else {
                        key
                    };
                    self.intrinsic(
                        "$fs_tier0_initializer_name",
                        &[Arg::Register(initializer), Arg::Register(name)],
                    )?;
                    self.reg_op(Op::Store, initializer);
                    if name != key {
                        self.clear(name);
                        self.next = name;
                    }
                }
                if property.r#static {
                    static_fields.push((key, initializer, property.value.is_some(), private_slot));
                    continue;
                } else if let PropertyKey::StaticIdentifier(id) = &property.key
                    && !property.computed && id.name != "__proto__"
                {
                    // An identifier name: its interned key, defined through
                    // fs_define_field (flags 8).
                    self.intrinsic(
                        "$fs_tier0_class_field",
                        &[
                            Arg::Register(constructor),
                            Arg::Name(id.name.as_str()),
                            Arg::Register(initializer),
                            Arg::Register(environment),
                            Arg::Integer(8),
                        ],
                    )?;
                } else {
                    self.intrinsic(
                        "$fs_tier0_class_field",
                        &[
                            Arg::Register(constructor),
                            Arg::Register(key),
                            Arg::Register(initializer),
                            Arg::Register(environment),
                            Arg::Integer(u32::from(private_slot.is_some())),
                        ],
                    )?;
                }
                for register in saved..self.next {
                    self.clear(register);
                }
                self.next = saved;
                continue;
            }
            let ClassElement::MethodDefinition(method) = element else {
                unreachable!()
            };
            if method.kind == MethodDefinitionKind::Constructor {
                continue;
            }
            let saved = self.next;
            let private_slot = if let PropertyKey::PrivateIdentifier(id) = &method.key {
                Some((
                    private
                        .iter()
                        .position(|&(name, _, _)| name == id.name.as_str())?
                        as u32,
                    id.name.as_str(),
                ))
            } else {
                None
            };
            // A non-computed identifier or string key that is not an array
            // index or other numeric-looking string: the interned name, as
            // native code passes it, without a string constant or
            // ToPropertyKey (fs_define_class_method_named).
            let named = if private_slot.is_none() && !method.computed {
                match &method.key {
                    PropertyKey::StaticIdentifier(id) => Some(id.name.as_str()),
                    PropertyKey::StringLiteral(text) => text.value.as_str(),
                    _ => None,
                }
                .filter(|name| plain_class_name(name))
            } else {
                None
            };
            let key = if private_slot.is_none() && named.is_none() {
                Some(self.class_key(&method.key, method.computed)?)
            } else {
                None
            };
            self.method_closure(&method.value)?;
            let function = self.temp()?;
            self.reg_op(Op::Store, function);
            if !method.value.generator {
                self.intrinsic(
                    "$fs_nonconstructible_without_prototype",
                    &[Arg::Register(function)],
                )?;
            }
            self.reg_op(Op::Store, function);
            let target = if method.r#static {
                constructor
            } else {
                prototype
            };
            if let Some((slot, name)) = private_slot {
                self.intrinsic(
                    "$fs_define_private_callable",
                    &[
                        Arg::Register(target),
                        Arg::Register(environment),
                        Arg::Integer(slot),
                        Arg::Register(function),
                        Arg::Integer(match method.kind {
                            MethodDefinitionKind::Get => 1,
                            MethodDefinitionKind::Set => 2,
                            _ => 0,
                        }),
                        Arg::Name(name),
                    ],
                )?;
            } else if let Some(name) = named {
                if matches!(method.kind, MethodDefinitionKind::Get | MethodDefinitionKind::Set) {
                    self.intrinsic(
                        "$fs_define_class_accessor_named",
                        &[
                            Arg::Register(target),
                            Arg::Name(name),
                            Arg::Register(function),
                            Arg::Integer(u32::from(method.kind == MethodDefinitionKind::Set)),
                        ],
                    )?;
                } else {
                    self.intrinsic(
                        "$fs_define_class_method_named",
                        &[Arg::Register(target), Arg::Name(name), Arg::Register(function)],
                    )?;
                }
            } else if matches!(
                method.kind,
                MethodDefinitionKind::Get | MethodDefinitionKind::Set
            ) {
                self.intrinsic(
                    "$fs_define_class_accessor",
                    &[
                        Arg::Register(target),
                        Arg::Register(key?),
                        Arg::Register(function),
                        Arg::Integer(u32::from(method.kind == MethodDefinitionKind::Set)),
                    ],
                )?;
            } else {
                self.intrinsic(
                    "$fs_define_class_method",
                    &[
                        Arg::Register(target),
                        Arg::Register(key?),
                        Arg::Register(function),
                    ],
                )?;
            }
            for register in saved..self.next {
                self.clear(register);
            }
            self.next = saved;
        }
        if let Some(id) = &class.id {
            self.reg_op(Op::Load, constructor);
            self.name(Op::InitLexical, id.name.as_str());
            self.body.code.push(1);
        }
        for (key, initializer, has_value, private_slot) in static_fields {
            if has_value {
                let empty = self.temp()?;
                self.op(Op::EmptyArguments);
                self.reg_op(Op::Store, empty);
                self.intrinsic(
                    "$call_function",
                    &[
                        Arg::Register(initializer),
                        Arg::Register(constructor),
                        Arg::Register(empty),
                        Arg::Undefined,
                    ],
                )?;
                self.clear(empty);
                self.next = empty;
            } else {
                self.op(Op::Undefined);
            }
            self.reg_op(Op::Store, initializer);
            if private_slot == Some(u32::MAX) {
                continue;
            }
            if let Some(slot) = private_slot {
                self.intrinsic(
                    "$fs_define_private_field",
                    &[
                        Arg::Register(constructor),
                        Arg::Register(environment),
                        Arg::Integer(slot),
                        Arg::Register(initializer),
                    ],
                )?;
            } else {
                self.intrinsic(
                    "$fs_define_class_static_field_str",
                    &[
                        Arg::Register(constructor),
                        Arg::Register(key),
                        Arg::Register(initializer),
                    ],
                )?;
            }
        }
        self.reg_op(Op::Load, constructor);
        self.leave_block(entered)?;
        for register in mark..self.next {
            self.clear(register);
        }
        self.next = mark;
        Some(())
    }
}
