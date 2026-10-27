//! Reject known missing lowering before entering the legacy panic sites.
//! This is capability reporting, never a substitute for frontend syntax errors.
use boa_ast::{
    Script, Statement, try_break,
    expression::{
        Call, Expression, OptionalOperationKind,
        access::PropertyAccess,
        literal::PropertyDefinition,
    },
    visitor::{VisitWith, Visitor},
};
use boa_interner::{Interner, ToInternedString};
use std::ops::ControlFlow;

pub(crate) fn check(script: &Script, interner: &Interner) -> anyhow::Result<()> {
    struct Check<'i>(&'i Interner);
    impl<'ast> Visitor<'ast> for Check<'_> {
        type BreakTy = &'static str;
        fn visit_expression(&mut self, value: &'ast Expression) -> ControlFlow<Self::BreakTy> {
            let missing = match value {
                Expression::RegExpLiteral(_) => Some("regular expression literals"),
                Expression::Spread(_) => Some("spread expressions outside supported positions"),
                Expression::SuperCall(_) => Some("super constructor calls"),
                Expression::ImportCall(_) => Some("dynamic import()"),
                Expression::Optional(optional) => {
                    let mut target = optional.target();
                    while let Expression::Parenthesized(inner) = target { target = inner.expression(); }
                    if optional.chain().iter().any(|op| matches!(op.kind(), OptionalOperationKind::PrivatePropertyAccess { .. }))
                        || matches!(target, Expression::PropertyAccess(PropertyAccess::Private(_) | PropertyAccess::Super(_))) {
                        Some("optional private or super references")
                    } else if target.to_interned_string(self.0) == "eval" {
                        Some("eval")
                    } else { None }
                }
                Expression::TaggedTemplate(template)
                    if template.raws().len() > i32::MAX as usize
                        || template.cookeds().len() != template.raws().len()
                        || template.exprs().len().checked_add(1) != Some(template.raws().len())
                        || template.raws().iter().any(|s| self.0.resolve_expect(*s).utf16().len() > i32::MAX as usize)
                        || template.cookeds().iter().flatten().any(|s| self.0.resolve_expect(*s).utf16().len() > i32::MAX as usize) =>
                    Some("tagged template representation limit"),
                Expression::ImportMeta => Some("import.meta"),
                Expression::BinaryInPrivate(_) => Some("private brand checks"),
                _ => None,
            };
            if let Some(feature) = missing {
                return ControlFlow::Break(feature);
            }
            value.visit_with(self)
        }
        fn visit_statement(&mut self, value: &'ast Statement) -> ControlFlow<Self::BreakTy> {
            match value {
                Statement::With(_) => ControlFlow::Break("with statements"),
                _ => value.visit_with(self),
            }
        }
        fn visit_call(&mut self, value: &'ast Call) -> ControlFlow<Self::BreakTy> {
            if value.function().to_interned_string(self.0) == "eval" {
                return ControlFlow::Break("eval");
            }
            try_break!(self.visit_expression(value.function()));
            for argument in value.args() {
                if let Expression::Spread(spread) = argument {
                    try_break!(self.visit_expression(spread.target()));
                } else {
                    try_break!(self.visit_expression(argument));
                }
            }
            ControlFlow::Continue(())
        }
        fn visit_array_literal(&mut self, value: &'ast boa_ast::expression::literal::ArrayLiteral) -> ControlFlow<Self::BreakTy> {
            for element in value.as_ref() {
                match element {
                    Some(Expression::Spread(spread)) => try_break!(self.visit_expression(spread.target())),
                    Some(expression) => try_break!(self.visit_expression(expression)),
                    None => (),
                }
            }
            ControlFlow::Continue(())
        }
        fn visit_optional_operation_kind(
            &mut self,
            value: &'ast boa_ast::expression::OptionalOperationKind,
        ) -> ControlFlow<Self::BreakTy> {
            if let OptionalOperationKind::Call { args } = value {
                for argument in args {
                    if let Expression::Spread(spread) = argument {
                        try_break!(self.visit_expression(spread.target()));
                    } else {
                        try_break!(self.visit_expression(argument));
                    }
                }
                ControlFlow::Continue(())
            } else {
                value.visit_with(self)
            }
        }
        fn visit_property_definition(
            &mut self,
            value: &'ast PropertyDefinition,
        ) -> ControlFlow<Self::BreakTy> {
            match value {
                PropertyDefinition::SpreadObject(_) => ControlFlow::Break("object spread"),
                _ => value.visit_with(self),
            }
        }
    }
    if let ControlFlow::Break(feature) = script.visit_with(&mut Check(interner)) {
        anyhow::bail!("unsupported JavaScript lowering: {feature}");
    }
    Ok(())
}
