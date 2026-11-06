//! Elide the arguments object in a narrowly proven forwarding wrapper.
//!
//! The caller checks that this is an ordinary function with zero formal
//! parameters. Its entire body must be one call/return of x.apply(y, arguments).
//! The other expressions may only read literals, bindings, and named properties;
//! they cannot use arguments, create a closure, suspend, or invoke eval. There
//! are no parameter aliases, mutations, later reads, or other escapes to handle.
use crate::WasmTranslator;
use boa_ast::{
    expression::{
        access::{PropertyAccess, PropertyAccessField},
        Expression,
    },
    function::FunctionBody,
    statement::Statement,
    StatementListItem,
};
use tarnik_ast::{InstructionsList, WasmType, WatInstruction as W};

impl WasmTranslator {
    fn forwarding_operand(&self, expression: &Expression) -> bool {
        match expression {
            Expression::This | Expression::Literal(_) => true,
            Expression::Identifier(id) => {
                self.interner.resolve_expect(id.sym()).to_string() != "arguments"
            }
            Expression::PropertyAccess(PropertyAccess::Simple(access)) => {
                matches!(access.field(), PropertyAccessField::Const(_))
                    && self.forwarding_operand(access.target())
            }
            Expression::Parenthesized(p) => self.forwarding_operand(p.expression()),
            _ => false,
        }
    }

    pub(crate) fn translate_arguments_forwarder(
        &mut self,
        body: &FunctionBody,
    ) -> Option<InstructionsList> {
        let mut statements = body.statements().into_iter();
        let (expression, returns) = match statements.next()? {
            StatementListItem::Statement(Statement::Expression(expression)) => (expression, false),
            StatementListItem::Statement(Statement::Return(ret)) => (ret.target()?, true),
            _ => return None,
        };
        if statements.next().is_some() {
            return None;
        }
        let Expression::Call(call) = expression else {
            return None;
        };
        let [this_arg, Expression::Identifier(arguments)] = call.args() else {
            return None;
        };
        if self.interner.resolve_expect(arguments.sym()).to_string() != "arguments"
            || !self.forwarding_operand(this_arg)
        {
            return None;
        }
        let Expression::PropertyAccess(PropertyAccess::Simple(access)) = call.function() else {
            return None;
        };
        let PropertyAccessField::Const(key) = access.field() else {
            return None;
        };
        if self.interner.resolve_expect(*key).to_string() != "apply"
            || !self.forwarding_operand(access.target())
        {
            return None;
        }

        let receiver = self.translate_expression(access.target(), true);
        let this_arg = self.translate_expression(this_arg, true);
        Some(self.emit_arguments_forwarder(receiver, this_arg, returns))
    }

    pub(crate) fn emit_arguments_forwarder(
        &mut self,
        mut code: InstructionsList,
        this_arg: InstructionsList,
        returns: bool,
    ) -> InstructionsList {
        let receiver = self
            .current_function()
            .add_local("$forward_receiver", WasmType::Anyref);
        let method = self
            .current_function()
            .add_local("$forward_method", WasmType::Anyref);
        let offset = self.insert_data_string("apply").0;
        code.extend([
            W::local_tee(&receiver),
            W::i32_const(offset),
            W::call("$fs_get_call_property"),
            W::local_set(&method),
            W::local_get(&method),
            W::local_get(&receiver),
        ]);
        code.extend(this_arg);
        code.extend([W::local_get("$arguments"), W::call("$fs_forward_apply")]);
        code.push(if returns { W::Return } else { W::Drop });
        code
    }
}
