//! Optional chains retain references until a call or delete consumes them.
use super::*;

#[derive(Clone, Copy)]
enum Link<'a, 'b> {
    Value(&'b Expression<'a>),
    /// A member whose name is known: object, name and whether it is optional.
    Named(&'b Expression<'a>, &'b str, bool),
    Computed(&'b ComputedMemberExpression<'a>),
    Private(&'b PrivateFieldExpression<'a>),
    Call(&'b CallExpression<'a>),
}
fn computed<'a, 'b>(m: &'b ComputedMemberExpression<'a>) -> Link<'a, 'b> {
    match constant_key(&m.expression) {
        Some(name) => Link::Named(&m.object, name, m.optional),
        None => Link::Computed(m),
    }
}
fn link<'a, 'b>(e: &'b Expression<'a>) -> Link<'a, 'b> {
    match e.get_inner_expression() {
        Expression::StaticMemberExpression(m) => Link::Named(&m.object, m.property.name.as_str(), m.optional),
        Expression::ComputedMemberExpression(m) => computed(m),
        Expression::PrivateFieldExpression(m) => Link::Private(m),
        Expression::CallExpression(c) => Link::Call(c),
        e => Link::Value(e),
    }
}
fn root<'a, 'b>(e: &'b ChainExpression<'a>) -> Option<Link<'a, 'b>> {
    Some(match &e.expression {
        ChainElement::StaticMemberExpression(m) => Link::Named(&m.object, m.property.name.as_str(), m.optional),
        ChainElement::ComputedMemberExpression(m) => computed(m),
        ChainElement::PrivateFieldExpression(m) => Link::Private(m),
        ChainElement::CallExpression(c) => Link::Call(c),
        _ => return None,
    })
}
fn supported(l: Link<'_, '_>) -> bool {
    match l {
        Link::Named(object, ..) => matches!(object, Expression::Super(_)) || supported(link(object)),
        Link::Computed(m) => (matches!(m.object, Expression::Super(_)) || supported(link(&m.object))) && expression(&m.expression),
        Link::Private(m) => supported(link(&m.object)),
        Link::Call(c) => (matches!(c.callee, Expression::Super(_)) || supported(link(&c.callee))) && c.arguments.iter().all(argument),
        Link::Value(e) => expression(e),
    }
}
pub(super) fn supports(e: &ChainExpression<'_>) -> bool { root(e).is_some_and(supported) }

impl WasmTranslator {
    pub(super) fn oxc_chain(&mut self, e: &ChainExpression<'_>, deletion: bool, keep_receiver: bool)
        -> (InstructionsList, tarnik_ast::Name) {
        let value = self.current_function().add_local("$chain_value", WasmType::Anyref);
        let receiver = self.current_function().add_local("$chain_receiver", WasmType::Anyref);
        let label = self.fresh_block_name();
        let body = self.oxc_chain_link(root(e).expect("supported chain"), &value, &receiver, &label, deletion, deletion);
        let mut code = vec![W::block(&label, Signature::default(), body), W::local_get(&value), W::ref_null_any(), W::local_set(&value)];
        if !keep_receiver { code.extend([W::ref_null_any(), W::local_set(&receiver)]); }
        (code, receiver)
    }
    fn oxc_chain_check(value: &str, receiver: &str, label: &str, deletion: bool) -> InstructionsList {
        let mut bail = if deletion { vec![W::i32_const(1), W::ref_i31()] } else { vec![W::ref_null_any()] };
        bail.extend([W::local_set(value), W::ref_null_any(), W::local_set(receiver), W::br(label)]);
        vec![W::local_get(value), W::call("$is_null_or_undefined"), W::r#if(bail, None)]
    }
    fn oxc_chain_link(&mut self, l: Link<'_, '_>, value: &str, receiver: &str, label: &str, delete: bool, bail_delete: bool) -> InstructionsList {
        let (object, optional) = match l {
            Link::Named(object, _, optional) => (object, optional),
            Link::Computed(m) => (&m.object, m.optional),
            Link::Private(m) => (&m.object, m.optional),
            Link::Call(c) => {
                if matches!(c.callee, Expression::Super(_)) || (!c.optional && self.direct_eval && matches!(c.callee.get_inner_expression(), Expression::Identifier(id) if id.name == "eval")) {
                    let mut code = self.oxc_call(c, None);
                    code.extend([W::local_set(value), W::ref_null_any(), W::local_set(receiver)]);
                    if delete { code.extend([W::i32_const(1), W::ref_i31(), W::local_set(value)]); }
                    return code;
                }
                let mut code = self.oxc_chain_link(link(&c.callee), value, receiver, label, false, bail_delete);
                if c.optional { code.extend(Self::oxc_chain_check(value, receiver, label, bail_delete)); }
                let args = self.current_function().add_local("$chain_arguments", WasmType::ref_null("$JSArgs"));
                code.extend(self.oxc_arguments(&c.arguments));
                code.extend([W::local_set(&args), W::local_get(value), W::ref_null_any(), W::local_set(value),
                    W::local_get(receiver), W::ref_null_any(), W::local_set(receiver)]);
                code.extend(Self::oxc_take_arguments(&args));
                code.extend([W::ref_null_any(), W::call("$call_function"), W::local_set(value)]);
                if delete { code.extend([W::i32_const(1), W::ref_i31(), W::local_set(value)]); }
                return code;
            }
            Link::Value(e) => {
                let (mut code, base) = if let Expression::ChainExpression(chain) = e {
                    let (code, base) = self.oxc_chain(chain, false, true);
                    (code, Some(base))
                } else if let Expression::Identifier(id) = e {
                    if self.with_depth > 0 {
                        let id = crate::Identifier::new(self.interner.get_or_intern(id.name.as_str()));
                        let (code, base) = self.with_identifier_callee(&id);
                        let mut code = code;
                        code.extend([W::local_set(value), base, W::local_set(receiver)]);
                        return code;
                    }
                    (self.oxc_expression(e), None)
                } else { (self.oxc_expression(e), None) };
                code.push(W::local_set(value));
                if let Some(base) = base {
                    code.extend([W::local_get(&base), W::local_set(receiver), W::ref_null_any(), W::local_set(base)]);
                } else { code.extend([W::ref_null_any(), W::local_set(receiver)]); }
                return code;
            }
        };
        let is_super = matches!(object, Expression::Super(_));
        let mut code = if is_super { self.oxc_super_guard() }
            else { self.oxc_chain_link(link(object), value, receiver, label, false, bail_delete) };
        if optional { code.extend(Self::oxc_chain_check(value, receiver, label, bail_delete)); }
        if is_super { code.extend([self.oxc_super_receiver(), W::local_set(receiver)]); }
        else { code.extend([W::local_get(value), W::local_set(receiver)]); }
        match l {
            Link::Named(_, name, _) => {
                let key = self.oxc_key(name);
                if is_super {
                    if delete { code.push(W::call("$fs_delete_super_reference")); }
                    else { code.extend([W::call("$get_super"), self.module.data_address(key), W::local_get(receiver), W::call("$fs_get_named_property_with_receiver")]); }
                } else if delete {
                    code.push(W::local_get(receiver));
                    code.extend(self.oxc_units(name.encode_utf16()));
                    code.push(W::call("$fs_delete_property_value"));
                } else {
                    // Only an optional link proves its receiver non-nullish.
                    // A mandatory link after it can observe a nullish value.
                    code.extend([W::local_get(receiver), self.module.data_address(key),
                        W::call(if optional { "$get_property_value" } else { "$fs_read_named_property" })]);
                }
            }
            Link::Computed(m) => {
                let key = self.current_function().add_local("$chain_key", WasmType::Anyref);
                code.extend(self.oxc_expression(&m.expression));
                code.push(W::local_set(&key));
                if is_super {
                    if delete { code.push(W::call("$fs_delete_super_reference")); }
                    else { code.extend([W::call("$get_super"), W::local_get(&key), W::call("$ToPropertyKey"), W::local_get(receiver), W::call("$fs_get_property_with_receiver")]); }
                } else { code.extend([W::local_get(receiver), W::local_get(&key), W::call(if delete { "$fs_delete_property_value" } else { "$get_property_or_array_value" })]); }
                code.extend([W::ref_null_any(), W::local_set(key)]);
            }
            Link::Private(m) => {
                assert!(!delete, "validated private deletion");
                let sym = self.interner.get_or_intern(m.field.name.as_str());
                let (depth, slot) = self.resolve_private_name(sym).expect("validated private name");
                code.push(W::local_get(receiver));
                code.extend(self.private_environment_instructions(depth));
                code.extend([W::i32_const(slot), W::call("$fs_get_private_field")]);
            }
            _ => unreachable!(),
        }
        code.push(W::local_set(value));
        code
    }
}
