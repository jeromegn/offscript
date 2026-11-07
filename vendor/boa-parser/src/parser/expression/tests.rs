use crate::{
    parser::tests::{check_invalid_script, check_script_parser},
    Parser, Source,
};
use boa_ast::{
    declaration::{LexicalDeclaration, Variable},
    expression::{
        literal::Literal,
        operator::{
            assign::AssignOp,
            binary::{ArithmeticOp, BitwiseOp, LogicalOp, RelationalOp},
            Assign, Binary,
        },
        Call, Identifier, Parenthesized, RegExpLiteral,
    },
    function::{AsyncArrowFunction, FormalParameter, FormalParameterList, FunctionBody},
    Declaration, Expression, Statement,
};
use ferroscript_interner::{Interner, Sym};
use boa_macros::utf16;

/// Checks numeric operations
#[test]
fn check_numeric_operations() {
    let interner = &mut Interner::default();
    check_script_parser(
        "a + b",
        vec![Statement::Expression(Expression::from(Binary::new(
            ArithmeticOp::Add.into(),
            Identifier::new(interner.get_or_intern_static("a", utf16!("a"))).into(),
            Identifier::new(interner.get_or_intern_static("b", utf16!("b"))).into(),
        )))
        .into()],
        interner,
    );

    let interner = &mut Interner::default();
    check_script_parser(
        "a+1",
        vec![Statement::Expression(Expression::from(Binary::new(
            ArithmeticOp::Add.into(),
            Identifier::new(interner.get_or_intern_static("a", utf16!("a"))).into(),
            Literal::from(1).into(),
        )))
        .into()],
        interner,
    );

    let interner = &mut Interner::default();
    check_script_parser(
        "a - b",
        vec![Statement::Expression(Expression::from(Binary::new(
            ArithmeticOp::Sub.into(),
            Identifier::new(interner.get_or_intern_static("a", utf16!("a"))).into(),
            Identifier::new(interner.get_or_intern_static("b", utf16!("b"))).into(),
        )))
        .into()],
        interner,
    );

    let interner = &mut Interner::default();
    check_script_parser(
        "a-1",
        vec![Statement::Expression(Expression::from(Binary::new(
            ArithmeticOp::Sub.into(),
            Identifier::new(interner.get_or_intern_static("a", utf16!("a"))).into(),
            Literal::from(1).into(),
        )))
        .into()],
        interner,
    );

    let interner = &mut Interner::default();
    check_script_parser(
        "a / b",
        vec![Statement::Expression(Expression::from(Binary::new(
            ArithmeticOp::Div.into(),
            Identifier::new(interner.get_or_intern_static("a", utf16!("a"))).into(),
            Identifier::new(interner.get_or_intern_static("b", utf16!("b"))).into(),
        )))
        .into()],
        interner,
    );

    let interner = &mut Interner::default();
    check_script_parser(
        "a/2",
        vec![Statement::Expression(Expression::from(Binary::new(
            ArithmeticOp::Div.into(),
            Identifier::new(interner.get_or_intern_static("a", utf16!("a"))).into(),
            Literal::from(2).into(),
        )))
        .into()],
        interner,
    );

    let interner = &mut Interner::default();
    check_script_parser(
        "let myRegex = /=/;",
        vec![Declaration::Lexical(LexicalDeclaration::Let(
            vec![Variable::from_identifier(
                interner
                    .get_or_intern_static("myRegex", utf16!("myRegex"))
                    .into(),
                Some(
                    RegExpLiteral::new(
                        interner.get_or_intern_static("=", utf16!("=")),
                        Sym::EMPTY_STRING,
                    )
                    .into(),
                ),
            )]
            .try_into()
            .unwrap(),
        ))
        .into()],
        interner,
    );

    let interner = &mut Interner::default();
    check_script_parser(
        "fn(/=/);",
        vec![Statement::Expression(Expression::from(Call::new(
            Identifier::new(interner.get_or_intern_static("fn", utf16!("fn"))).into(),
            vec![RegExpLiteral::new(
                interner.get_or_intern_static("=", utf16!("=")),
                Sym::EMPTY_STRING,
            )
            .into()]
            .into(),
        )))
        .into()],
        interner,
    );

    let interner = &mut Interner::default();
    check_script_parser(
        "fn(a / b);",
        vec![Statement::Expression(Expression::from(Call::new(
            Identifier::new(interner.get_or_intern_static("fn", utf16!("fn"))).into(),
            vec![Expression::from(Binary::new(
                ArithmeticOp::Div.into(),
                Identifier::new(interner.get_or_intern_static("a", utf16!("a"))).into(),
                Identifier::new(interner.get_or_intern_static("b", utf16!("b"))).into(),
            ))]
            .into(),
        )))
        .into()],
        interner,
    );

    let interner = &mut Interner::default();
    check_script_parser(
        "fn(a) / b;",
        vec![Statement::Expression(Expression::from(Binary::new(
            ArithmeticOp::Div.into(),
            Call::new(
                Identifier::new(interner.get_or_intern_static("fn", utf16!("fn"))).into(),
                vec![Identifier::new(interner.get_or_intern_static("a", utf16!("a"))).into()]
                    .into(),
            )
            .into(),
            Identifier::new(interner.get_or_intern_static("b", utf16!("b"))).into(),
        )))
        .into()],
        interner,
    );

    let interner = &mut Interner::default();
    check_script_parser(
        "a * b",
        vec![Statement::Expression(Expression::from(Binary::new(
            ArithmeticOp::Mul.into(),
            Identifier::new(interner.get_or_intern_static("a", utf16!("a"))).into(),
            Identifier::new(interner.get_or_intern_static("b", utf16!("b"))).into(),
        )))
        .into()],
        interner,
    );

    let interner = &mut Interner::default();
    check_script_parser(
        "a*2",
        vec![Statement::Expression(Expression::from(Binary::new(
            ArithmeticOp::Mul.into(),
            Identifier::new(interner.get_or_intern_static("a", utf16!("a"))).into(),
            Literal::from(2).into(),
        )))
        .into()],
        interner,
    );

    let interner = &mut Interner::default();
    check_script_parser(
        "a ** b",
        vec![Statement::Expression(Expression::from(Binary::new(
            ArithmeticOp::Exp.into(),
            Identifier::new(interner.get_or_intern_static("a", utf16!("a"))).into(),
            Identifier::new(interner.get_or_intern_static("b", utf16!("b"))).into(),
        )))
        .into()],
        interner,
    );

    let interner = &mut Interner::default();
    check_script_parser(
        "a**2",
        vec![Statement::Expression(Expression::from(Binary::new(
            ArithmeticOp::Exp.into(),
            Identifier::new(interner.get_or_intern_static("a", utf16!("a"))).into(),
            Literal::from(2).into(),
        )))
        .into()],
        interner,
    );

    let interner = &mut Interner::default();
    check_script_parser(
        "a % b",
        vec![Statement::Expression(Expression::from(Binary::new(
            ArithmeticOp::Mod.into(),
            Identifier::new(interner.get_or_intern_static("a", utf16!("a"))).into(),
            Identifier::new(interner.get_or_intern_static("b", utf16!("b"))).into(),
        )))
        .into()],
        interner,
    );

    let interner = &mut Interner::default();
    check_script_parser(
        "a%2",
        vec![Statement::Expression(Expression::from(Binary::new(
            ArithmeticOp::Mod.into(),
            Identifier::new(interner.get_or_intern_static("a", utf16!("a"))).into(),
            Literal::from(2).into(),
        )))
        .into()],
        interner,
    );
}

#[test]
fn async_call_cover_preserves_regexp_lexical_goal() {
    let interner = &mut Interner::default();
    check_script_parser(
        "async(/x/) / 2",
        vec![Statement::Expression(Expression::from(Binary::new(
            ArithmeticOp::Div.into(),
            Call::new(
                Identifier::new(interner.get_or_intern_static("async", utf16!("async"))).into(),
                vec![RegExpLiteral::new(
                    interner.get_or_intern_static("x", utf16!("x")),
                    Sym::EMPTY_STRING,
                )
                .into()]
                .into(),
            )
            .into(),
            Literal::from(2).into(),
        )))
        .into()],
        interner,
    );
}

fn async_call(interner: &mut Interner) -> Expression {
    Call::new(
        Identifier::new(interner.get_or_intern_static("async", utf16!("async"))).into(),
        vec![Literal::from(1).into()].into(),
    )
    .into()
}

fn check_async_call_binary<O>(source: &str, op: O, right: Expression, interner: &mut Interner)
where
    O: Into<boa_ast::expression::operator::binary::BinaryOp>,
{
    let left = async_call(interner);
    check_script_parser(
        source,
        vec![Statement::Expression(Binary::new(op.into(), left, right).into()).into()],
        interner,
    );
}

#[test]
fn async_call_cover_resumes_the_full_expression_precedence_grammar() {
    let interner = &mut Interner::default();
    check_async_call_binary(
        "async(1) + 2 * 3",
        ArithmeticOp::Add,
        Binary::new(
            ArithmeticOp::Mul.into(),
            Literal::from(2).into(),
            Literal::from(3).into(),
        )
        .into(),
        interner,
    );

    let interner = &mut Interner::default();
    check_async_call_binary(
        "async(1) | 2",
        BitwiseOp::Or,
        Literal::from(2).into(),
        interner,
    );

    let interner = &mut Interner::default();
    check_async_call_binary(
        "async(1) ** 2",
        ArithmeticOp::Exp,
        Literal::from(2).into(),
        interner,
    );

    let interner = &mut Interner::default();
    check_async_call_binary(
        "async(1) in object",
        RelationalOp::In,
        Identifier::new(interner.get_or_intern_static("object", utf16!("object"))).into(),
        interner,
    );

    let interner = &mut Interner::default();
    check_async_call_binary(
        "async(1) instanceof Object",
        RelationalOp::InstanceOf,
        Identifier::new(interner.get_or_intern_static("Object", utf16!("Object"))).into(),
        interner,
    );

    let interner = &mut Interner::default();
    check_async_call_binary(
        "async(1) && 2",
        LogicalOp::And,
        Literal::from(2).into(),
        interner,
    );

    let interner = &mut Interner::default();
    check_async_call_binary(
        "async(1) ?? 2",
        LogicalOp::Coalesce,
        Literal::from(2).into(),
        interner,
    );

    let interner = &mut Interner::default();
    check_async_call_binary(
        "async(1) / /x/",
        ArithmeticOp::Div,
        RegExpLiteral::new(
            interner.get_or_intern_static("x", utf16!("x")),
            Sym::EMPTY_STRING,
        )
        .into(),
        interner,
    );
}

#[test]
fn async_call_cover_rejects_nested_await_bindings_without_rejecting_calls() {
    check_invalid_script("async(a = (await) => {}) => {}; ");
    check_invalid_script("async(a = ({ [(await) => {}]() {} })) => {}; ");
    check_invalid_script("async(a = class { field = (await) => {}; }) => {}; ");
    check_invalid_script("async(a = await) => {}; ");
    check_invalid_script("async(a = ({ await })) => {}; ");
    check_invalid_script("async(a = object[await]) => {}; ");
    check_invalid_script("async(a = `${await}`) => {}; ");
    check_invalid_script("async(a = (x = await) => {}) => {}; ");
    check_invalid_script("async(a = ({ [await]() {} })) => {}; ");
    check_invalid_script("async(a = class { [await]() {} }) => {}; ");
    check_invalid_script("async(a = class { [(await) => {}]() {} }) => {}; ");
    check_invalid_script("async(a = class { field = await; }) => {}; ");

    let interner = &mut Interner::default();
    check_script_parser(
        "async(await);",
        vec![Statement::Expression(Expression::from(Call::new(
            Identifier::new(interner.get_or_intern_static("async", utf16!("async"))).into(),
            vec![
                Identifier::new(interner.get_or_intern_static("await", utf16!("await"))).into(),
            ]
            .into(),
        )))
        .into()],
        interner,
    );

    let source = "async(a = function(await) {}) => {};";
    assert!(Parser::new(Source::from_bytes(source))
        .parse_script(&boa_ast::scope::Scope::new_global(), &mut Interner::default())
        .is_ok());

    let source = "async(a = class { method(await) {} }) => {};";
    assert!(Parser::new(Source::from_bytes(source))
        .parse_script(&boa_ast::scope::Scope::new_global(), &mut Interner::default())
        .is_ok());

    let source = "async(a = ({ method(await) {} })) => {};";
    assert!(Parser::new(Source::from_bytes(source))
        .parse_script(&boa_ast::scope::Scope::new_global(), &mut Interner::default())
        .is_ok());

    // Cover parsing must preserve `await` used as an ordinary property name.
    for source in [
        "async(a = object.await) => {};",
        "async(a = ({ await: 1 }).await) => {};",
        "async(a = `await`) => {};",
        "async(a = ({ await() {} })) => {};",
        "async(a = class { await() {} }) => {};",
        "async(a = class { await = 1; }) => {};",
    ] {
        assert!(Parser::new(Source::from_bytes(source))
            .parse_script(&boa_ast::scope::Scope::new_global(), &mut Interner::default())
            .is_ok());
    }
}

#[test]
fn async_single_parameter_arrow_requires_no_line_terminator_after_async() {
    // A line terminator makes `async` an identifier and leaves the following
    // ordinary arrow as a separate expression statement.
    for source in [
        "async\nx => {};",
        "function f() {\nasync\nx => {};}",
        "function f() { async\nx => {};}",
    ] {
        assert!(Parser::new(Source::from_bytes(source))
            .parse_script(&boa_ast::scope::Scope::new_global(), &mut Interner::default())
            .is_ok());
    }

    // The no-line-terminator form remains an async arrow.
    assert!(Parser::new(Source::from_bytes("async x => {};"))
        .parse_script(&boa_ast::scope::Scope::new_global(), &mut Interner::default())
        .is_ok());

    check_invalid_script("async x\n=> {}; ");
}

// Checks complex numeric operations.
#[test]
fn check_complex_numeric_operations() {
    let interner = &mut Interner::default();
    check_script_parser(
        "a + d*(b-3)+1",
        vec![Statement::Expression(Expression::from(Binary::new(
            ArithmeticOp::Add.into(),
            Binary::new(
                ArithmeticOp::Add.into(),
                Identifier::new(interner.get_or_intern_static("a", utf16!("a"))).into(),
                Binary::new(
                    ArithmeticOp::Mul.into(),
                    Identifier::new(interner.get_or_intern_static("d", utf16!("d"))).into(),
                    Parenthesized::new(
                        Binary::new(
                            ArithmeticOp::Sub.into(),
                            Identifier::new(interner.get_or_intern_static("b", utf16!("b"))).into(),
                            Literal::from(3).into(),
                        )
                        .into(),
                    )
                    .into(),
                )
                .into(),
            )
            .into(),
            Literal::from(1).into(),
        )))
        .into()],
        interner,
    );
}

/// Checks bitwise operations.
#[test]
fn check_bitwise_operations() {
    let interner = &mut Interner::default();
    check_script_parser(
        "a & b",
        vec![Statement::Expression(Expression::from(Binary::new(
            BitwiseOp::And.into(),
            Identifier::new(interner.get_or_intern_static("a", utf16!("a"))).into(),
            Identifier::new(interner.get_or_intern_static("b", utf16!("b"))).into(),
        )))
        .into()],
        interner,
    );

    let interner = &mut Interner::default();
    check_script_parser(
        "a&b",
        vec![Statement::Expression(Expression::from(Binary::new(
            BitwiseOp::And.into(),
            Identifier::new(interner.get_or_intern_static("a", utf16!("a"))).into(),
            Identifier::new(interner.get_or_intern_static("b", utf16!("b"))).into(),
        )))
        .into()],
        interner,
    );

    let interner = &mut Interner::default();
    check_script_parser(
        "a | b",
        vec![Statement::Expression(Expression::from(Binary::new(
            BitwiseOp::Or.into(),
            Identifier::new(interner.get_or_intern_static("a", utf16!("a"))).into(),
            Identifier::new(interner.get_or_intern_static("b", utf16!("b"))).into(),
        )))
        .into()],
        interner,
    );

    let interner = &mut Interner::default();
    check_script_parser(
        "a|b",
        vec![Statement::Expression(Expression::from(Binary::new(
            BitwiseOp::Or.into(),
            Identifier::new(interner.get_or_intern_static("a", utf16!("a"))).into(),
            Identifier::new(interner.get_or_intern_static("b", utf16!("b"))).into(),
        )))
        .into()],
        interner,
    );

    let interner = &mut Interner::default();
    check_script_parser(
        "a ^ b",
        vec![Statement::Expression(Expression::from(Binary::new(
            BitwiseOp::Xor.into(),
            Identifier::new(interner.get_or_intern_static("a", utf16!("a"))).into(),
            Identifier::new(interner.get_or_intern_static("b", utf16!("b"))).into(),
        )))
        .into()],
        interner,
    );

    let interner = &mut Interner::default();
    check_script_parser(
        "a^b",
        vec![Statement::Expression(Expression::from(Binary::new(
            BitwiseOp::Xor.into(),
            Identifier::new(interner.get_or_intern_static("a", utf16!("a"))).into(),
            Identifier::new(interner.get_or_intern_static("b", utf16!("b"))).into(),
        )))
        .into()],
        interner,
    );

    let interner = &mut Interner::default();
    check_script_parser(
        "a << b",
        vec![Statement::Expression(Expression::from(Binary::new(
            BitwiseOp::Shl.into(),
            Identifier::new(interner.get_or_intern_static("a", utf16!("a"))).into(),
            Identifier::new(interner.get_or_intern_static("b", utf16!("b"))).into(),
        )))
        .into()],
        interner,
    );

    let interner = &mut Interner::default();
    check_script_parser(
        "a<<b",
        vec![Statement::Expression(Expression::from(Binary::new(
            BitwiseOp::Shl.into(),
            Identifier::new(interner.get_or_intern_static("a", utf16!("a"))).into(),
            Identifier::new(interner.get_or_intern_static("b", utf16!("b"))).into(),
        )))
        .into()],
        interner,
    );

    let interner = &mut Interner::default();
    check_script_parser(
        "a >> b",
        vec![Statement::Expression(Expression::from(Binary::new(
            BitwiseOp::Shr.into(),
            Identifier::new(interner.get_or_intern_static("a", utf16!("a"))).into(),
            Identifier::new(interner.get_or_intern_static("b", utf16!("b"))).into(),
        )))
        .into()],
        interner,
    );

    let interner = &mut Interner::default();
    check_script_parser(
        "a>>b",
        vec![Statement::Expression(Expression::from(Binary::new(
            BitwiseOp::Shr.into(),
            Identifier::new(interner.get_or_intern_static("a", utf16!("a"))).into(),
            Identifier::new(interner.get_or_intern_static("b", utf16!("b"))).into(),
        )))
        .into()],
        interner,
    );
}

/// Checks assignment operations.
#[test]
fn check_assign_operations() {
    let interner = &mut Interner::default();
    check_script_parser(
        "a += b",
        vec![Statement::Expression(Expression::from(Assign::new(
            AssignOp::Add,
            Identifier::new(interner.get_or_intern_static("a", utf16!("a"))).into(),
            Identifier::new(interner.get_or_intern_static("b", utf16!("b"))).into(),
        )))
        .into()],
        interner,
    );

    let interner = &mut Interner::default();
    check_script_parser(
        "a -= b",
        vec![Statement::Expression(Expression::from(Assign::new(
            AssignOp::Sub,
            Identifier::new(interner.get_or_intern_static("a", utf16!("a"))).into(),
            Identifier::new(interner.get_or_intern_static("b", utf16!("b"))).into(),
        )))
        .into()],
        interner,
    );

    let interner = &mut Interner::default();
    check_script_parser(
        "a *= b",
        vec![Statement::Expression(Expression::from(Assign::new(
            AssignOp::Mul,
            Identifier::new(interner.get_or_intern_static("a", utf16!("a"))).into(),
            Identifier::new(interner.get_or_intern_static("b", utf16!("b"))).into(),
        )))
        .into()],
        interner,
    );

    let interner = &mut Interner::default();
    check_script_parser(
        "a **= b",
        vec![Statement::Expression(Expression::from(Assign::new(
            AssignOp::Exp,
            Identifier::new(interner.get_or_intern_static("a", utf16!("a"))).into(),
            Identifier::new(interner.get_or_intern_static("b", utf16!("b"))).into(),
        )))
        .into()],
        interner,
    );

    let interner = &mut Interner::default();
    check_script_parser(
        "a /= b",
        vec![Statement::Expression(Expression::from(Assign::new(
            AssignOp::Div,
            Identifier::new(interner.get_or_intern_static("a", utf16!("a"))).into(),
            Identifier::new(interner.get_or_intern_static("b", utf16!("b"))).into(),
        )))
        .into()],
        interner,
    );

    let interner = &mut Interner::default();
    check_script_parser(
        "a %= b",
        vec![Statement::Expression(Expression::from(Assign::new(
            AssignOp::Mod,
            Identifier::new(interner.get_or_intern_static("a", utf16!("a"))).into(),
            Identifier::new(interner.get_or_intern_static("b", utf16!("b"))).into(),
        )))
        .into()],
        interner,
    );

    let interner = &mut Interner::default();
    check_script_parser(
        "a &= b",
        vec![Statement::Expression(Expression::from(Assign::new(
            AssignOp::And,
            Identifier::new(interner.get_or_intern_static("a", utf16!("a"))).into(),
            Identifier::new(interner.get_or_intern_static("b", utf16!("b"))).into(),
        )))
        .into()],
        interner,
    );

    let interner = &mut Interner::default();
    check_script_parser(
        "a |= b",
        vec![Statement::Expression(Expression::from(Assign::new(
            AssignOp::Or,
            Identifier::new(interner.get_or_intern_static("a", utf16!("a"))).into(),
            Identifier::new(interner.get_or_intern_static("b", utf16!("b"))).into(),
        )))
        .into()],
        interner,
    );

    let interner = &mut Interner::default();
    check_script_parser(
        "a ^= b",
        vec![Statement::Expression(Expression::from(Assign::new(
            AssignOp::Xor,
            Identifier::new(interner.get_or_intern_static("a", utf16!("a"))).into(),
            Identifier::new(interner.get_or_intern_static("b", utf16!("b"))).into(),
        )))
        .into()],
        interner,
    );

    let interner = &mut Interner::default();
    check_script_parser(
        "a <<= b",
        vec![Statement::Expression(Expression::from(Assign::new(
            AssignOp::Shl,
            Identifier::new(interner.get_or_intern_static("a", utf16!("a"))).into(),
            Identifier::new(interner.get_or_intern_static("b", utf16!("b"))).into(),
        )))
        .into()],
        interner,
    );

    let interner = &mut Interner::default();
    check_script_parser(
        "a >>= b",
        vec![Statement::Expression(Expression::from(Assign::new(
            AssignOp::Shr,
            Identifier::new(interner.get_or_intern_static("a", utf16!("a"))).into(),
            Identifier::new(interner.get_or_intern_static("b", utf16!("b"))).into(),
        )))
        .into()],
        interner,
    );

    let interner = &mut Interner::default();
    check_script_parser(
        "a >>>= b",
        vec![Statement::Expression(Expression::from(Assign::new(
            AssignOp::Ushr,
            Identifier::new(interner.get_or_intern_static("a", utf16!("a"))).into(),
            Identifier::new(interner.get_or_intern_static("b", utf16!("b"))).into(),
        )))
        .into()],
        interner,
    );

    let interner = &mut Interner::default();
    check_script_parser(
        "a %= 10 / 2",
        vec![Statement::Expression(Expression::from(Assign::new(
            AssignOp::Mod,
            Identifier::new(interner.get_or_intern_static("a", utf16!("a"))).into(),
            Binary::new(
                ArithmeticOp::Div.into(),
                Literal::from(10).into(),
                Literal::from(2).into(),
            )
            .into(),
        )))
        .into()],
        interner,
    );

    let interner = &mut Interner::default();
    check_script_parser(
        "a ??= b",
        vec![Statement::Expression(Expression::from(Assign::new(
            AssignOp::Coalesce,
            Identifier::new(interner.get_or_intern_static("a", utf16!("a"))).into(),
            Identifier::new(interner.get_or_intern_static("b", utf16!("b"))).into(),
        )))
        .into()],
        interner,
    );
}

#[test]
fn check_relational_operations() {
    let interner = &mut Interner::default();
    check_script_parser(
        "a < b",
        vec![Statement::Expression(Expression::from(Binary::new(
            RelationalOp::LessThan.into(),
            Identifier::new(interner.get_or_intern_static("a", utf16!("a"))).into(),
            Identifier::new(interner.get_or_intern_static("b", utf16!("b"))).into(),
        )))
        .into()],
        interner,
    );

    let interner = &mut Interner::default();
    check_script_parser(
        "a > b",
        vec![Statement::Expression(Expression::from(Binary::new(
            RelationalOp::GreaterThan.into(),
            Identifier::new(interner.get_or_intern_static("a", utf16!("a"))).into(),
            Identifier::new(interner.get_or_intern_static("b", utf16!("b"))).into(),
        )))
        .into()],
        interner,
    );

    let interner = &mut Interner::default();
    check_script_parser(
        "a <= b",
        vec![Statement::Expression(Expression::from(Binary::new(
            RelationalOp::LessThanOrEqual.into(),
            Identifier::new(interner.get_or_intern_static("a", utf16!("a"))).into(),
            Identifier::new(interner.get_or_intern_static("b", utf16!("b"))).into(),
        )))
        .into()],
        interner,
    );

    let interner = &mut Interner::default();
    check_script_parser(
        "a >= b",
        vec![Statement::Expression(Expression::from(Binary::new(
            RelationalOp::GreaterThanOrEqual.into(),
            Identifier::new(interner.get_or_intern_static("a", utf16!("a"))).into(),
            Identifier::new(interner.get_or_intern_static("b", utf16!("b"))).into(),
        )))
        .into()],
        interner,
    );

    let interner = &mut Interner::default();
    check_script_parser(
        "p in o",
        vec![Statement::Expression(Expression::from(Binary::new(
            RelationalOp::In.into(),
            Identifier::new(interner.get_or_intern_static("p", utf16!("p"))).into(),
            Identifier::new(interner.get_or_intern_static("o", utf16!("o"))).into(),
        )))
        .into()],
        interner,
    );
}

#[test]
fn check_logical_expressions() {
    let interner = &mut Interner::default();
    check_script_parser(
        "a && b || c && d || e",
        vec![Statement::Expression(Expression::from(Binary::new(
            LogicalOp::Or.into(),
            Binary::new(
                LogicalOp::And.into(),
                Identifier::new(interner.get_or_intern_static("a", utf16!("a"))).into(),
                Identifier::new(interner.get_or_intern_static("b", utf16!("b"))).into(),
            )
            .into(),
            Binary::new(
                LogicalOp::Or.into(),
                Binary::new(
                    LogicalOp::And.into(),
                    Identifier::new(interner.get_or_intern_static("c", utf16!("c"))).into(),
                    Identifier::new(interner.get_or_intern_static("d", utf16!("d"))).into(),
                )
                .into(),
                Identifier::new(interner.get_or_intern_static("e", utf16!("e"))).into(),
            )
            .into(),
        )))
        .into()],
        interner,
    );

    let interner = &mut Interner::default();
    check_script_parser(
        "a ?? b ?? c",
        vec![Statement::Expression(Expression::from(Binary::new(
            LogicalOp::Coalesce.into(),
            Binary::new(
                LogicalOp::Coalesce.into(),
                Identifier::new(interner.get_or_intern_static("a", utf16!("a"))).into(),
                Identifier::new(interner.get_or_intern_static("b", utf16!("b"))).into(),
            )
            .into(),
            Identifier::new(interner.get_or_intern_static("c", utf16!("c"))).into(),
        )))
        .into()],
        interner,
    );

    check_invalid_script("a ?? b && c");
    check_invalid_script("a && b ?? c");
    check_invalid_script("a ?? b || c");
    check_invalid_script("a || b ?? c");
}

#[test]
fn parse_async_arrow_function_named_of() {
    let interner = &mut Interner::default();
    check_script_parser(
        "async of => {}",
        vec![
            Statement::Expression(Expression::from(AsyncArrowFunction::new(
                None,
                FormalParameterList::from_parameters(vec![FormalParameter::new(
                    Variable::from_identifier(
                        Identifier::new(interner.get_or_intern_static("of", utf16!("of"))),
                        None,
                    ),
                    false,
                )]),
                FunctionBody::default(),
            )))
            .into(),
        ],
        interner,
    );
}

macro_rules! check_non_reserved_identifier {
    ($keyword:literal) => {{
        let interner = &mut Interner::default();
        check_script_parser(
            format!("({})", $keyword).as_str(),
            vec![Statement::Expression(
                Parenthesized::new(
                    Identifier::new(interner.get_or_intern_static($keyword, utf16!($keyword)))
                        .into(),
                )
                .into(),
            )
            .into()],
            interner,
        );
    }};
}

#[test]
fn check_non_reserved_identifiers() {
    // https://tc39.es/ecma262/#sec-keywords-and-reserved-words
    // Those that are always allowed as identifiers, but also appear as
    // keywords within certain syntactic productions, at places where
    // Identifier is not allowed: as, async, from, get, meta, of, set,
    // and target.

    check_non_reserved_identifier!("as");
    check_non_reserved_identifier!("async");
    check_non_reserved_identifier!("from");
    check_non_reserved_identifier!("get");
    check_non_reserved_identifier!("meta");
    check_non_reserved_identifier!("of");
    check_non_reserved_identifier!("set");
    check_non_reserved_identifier!("target");
}
