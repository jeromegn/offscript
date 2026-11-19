//! Prove a descriptor binding private to two adjacent statements. Only
//! identifier operands are allowed to observe the scope between the query and
//! the read. A changed callee retains the original, fully general JS result.
use oxc_ast::ast::*;

pub struct Projection<'a, 'b> {
    pub call: &'b CallExpression<'a>,
    pub target: &'b Expression<'a>,
    pub key: &'b Expression<'a>,
    pub getter: bool,
    pub tail: Tail<'a, 'b>,
}

pub enum Tail<'a, 'b> {
    Field,
    Conditional {
        test: &'b Expression<'a>,
        absent: &'b Expression<'a>,
    },
    Guard {
        test: &'b Expression<'a>,
        has: &'b Expression<'a>,
        expected: &'b Expression<'a>,
    },
}

pub fn projection<'a, 'b>(statements: &'b [Statement<'a>]) -> Option<Projection<'a, 'b>> {
    let [Statement::VariableDeclaration(declaration), Statement::ReturnStatement(ret)] = statements
    else {
        return None;
    };
    let [binding] = declaration.declarations.as_slice() else {
        return None;
    };
    if declaration.kind != VariableDeclarationKind::Const {
        return None;
    }
    let BindingPattern::BindingIdentifier(id) = &binding.id else {
        return None;
    };
    let name = id.name.as_str();
    let identifier = |e: &Expression| matches!(e, Expression::Identifier(i) if i.name != name);
    let bound = |e: &Expression| matches!(e, Expression::Identifier(i) if i.name == name);
    let undefined = |e: &Expression| {
        identifier(e) && matches!(e, Expression::Identifier(i) if i.name == "undefined")
    };
    let field = |e: &Expression| {
        let Expression::StaticMemberExpression(m) = e else {
            return None;
        };
        if m.optional || !bound(&m.object) {
            return None;
        }
        match m.property.name.as_str() {
            "get" => Some(true),
            "value" => Some(false),
            _ => None,
        }
    };
    let Expression::CallExpression(call) = binding.init.as_ref()? else {
        return None;
    };
    if call.optional || call.arguments.len() != 2 {
        return None;
    }
    match &call.callee {
        Expression::Identifier(i) if i.name != "eval" && i.name != name => {}
        Expression::StaticMemberExpression(m) if !m.optional && identifier(&m.object) => {}
        _ => return None,
    }
    let target = call.arguments[0].as_expression()?;
    let key = call.arguments[1].as_expression()?;
    if !identifier(target) || !(identifier(key) || matches!(key, Expression::StringLiteral(_))) {
        return None;
    }
    let returned = ret.argument.as_ref()?.get_inner_expression();
    let (getter, tail) = match returned {
        Expression::ConditionalExpression(c) => {
            let Expression::BinaryExpression(test) = &c.test else {
                return None;
            };
            if test.operator.as_str() != "==="
                || !bound(&test.left)
                || !undefined(&test.right)
                || !undefined(&c.consequent)
            {
                return None;
            }
            (
                field(&c.alternate)?,
                Tail::Conditional {
                    test: &test.right,
                    absent: &c.consequent,
                },
            )
        }
        Expression::LogicalExpression(end) if end.operator.as_str() == "&&" => {
            let Expression::LogicalExpression(start) = &end.left else {
                return None;
            };
            let Expression::BinaryExpression(test) = &start.left else {
                return None;
            };
            let Expression::CallExpression(has) = &start.right else {
                return None;
            };
            let Expression::BinaryExpression(eq) = &end.right else {
                return None;
            };
            if start.operator.as_str() != "&&"
                || test.operator.as_str() != "!=="
                || !bound(&test.left)
                || !undefined(&test.right)
                || has.optional
                || !identifier(&has.callee)
                || matches!(&has.callee, Expression::Identifier(i) if i.name=="eval")
                || has.arguments.len() != 2
                || !bound(has.arguments[0].as_expression()?)
                || !matches!(has.arguments[1].as_expression()?, Expression::StringLiteral(s) if s.value.as_str()==Some("value"))
                || eq.operator.as_str() != "==="
                || field(&eq.left)?
                || !identifier(&eq.right)
            {
                return None;
            }
            (
                false,
                Tail::Guard {
                    test: &test.right,
                    has: &has.callee,
                    expected: &eq.right,
                },
            )
        }
        e => (field(e)?, Tail::Field),
    };
    Some(Projection {
        call,
        target,
        key,
        getter,
        tail,
    })
}
