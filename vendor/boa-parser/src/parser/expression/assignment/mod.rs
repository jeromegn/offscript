//! Assignment operator parsing.
//!
//! More information:
//!  - [MDN documentation][mdn]
//!  - [ECMAScript specification][spec]
//!
//! [mdn]: https://developer.mozilla.org/en-US/docs/Web/JavaScript/Reference/Operators/Assignment_Operators#Assignment
//! [spec]: https://tc39.es/ecma262/#sec-assignment-operators

mod arrow_function;
mod async_arrow_function;
mod conditional;
mod exponentiation;
mod r#yield;

use crate::{
    lexer::{
        token::{ContainsEscapeSequence, Numeric},
        Error as LexError, InputElement, Token, TokenKind,
    },
    parser::{
        expression::assignment::{
            arrow_function::{ArrowFunction, ConciseBody},
            async_arrow_function::AsyncArrowFunction,
            conditional::ConditionalExpression,
            r#yield::YieldExpression,
        },
        expression::{
            primary::expression_to_formal_parameters, Arguments, LeftHandSideExpression,
            UpdateExpression,
        },
        name_in_lexically_declared_names, AllowAwait, AllowIn, AllowYield, Cursor, OrAbrupt,
        ParseResult, TokenParser,
    },
    source::ReadChar,
    Error,
};
use std::ops::ControlFlow;

use boa_ast::{
    declaration::Variable,
    expression::operator::assign::{Assign, AssignOp, AssignTarget},
    expression::{literal::Literal, Call},
    function::{
        AsyncFunctionDeclaration, AsyncFunctionExpression, AsyncGeneratorDeclaration,
        AsyncGeneratorExpression, ClassElement, ClassElementName, FormalParameter,
        FormalParameterList, FunctionDeclaration, FunctionExpression, GeneratorDeclaration,
        GeneratorExpression,
    },
    operations::{bound_names, contains, lexically_declared_names, ContainsSymbol},
    visitor::{VisitWith, Visitor},
    Expression, Keyword, Punctuator, Span,
};
use ferroscript_interner::{Interner, Sym};
use boa_profiler::Profiler;

pub(super) use exponentiation::ExponentiationExpression;

/// Checks await references and nested arrow parameter lists occurring in a
/// prospective async arrow's parameter initializers. `Await` is inherited by
/// those arrow parameter lists, but an ordinary function creates a new grammar
/// boundary.
fn async_arrow_parameters_contain_await_binding_or_reference(
    parameters: &FormalParameterList,
) -> bool {
    struct AwaitBindingVisitor;

    impl<'ast> Visitor<'ast> for AwaitBindingVisitor {
        type BreakTy = ();

        fn visit_identifier(
            &mut self,
            node: &'ast boa_ast::expression::Identifier,
        ) -> ControlFlow<Self::BreakTy> {
            if node.sym() == Sym::AWAIT {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        }

        fn visit_arrow_function(
            &mut self,
            node: &'ast boa_ast::function::ArrowFunction,
        ) -> ControlFlow<Self::BreakTy> {
            if bound_names(node.parameters())
                .iter()
                .any(|name| *name == Sym::AWAIT)
            {
                return ControlFlow::Break(());
            }
            node.parameters().visit_with(self)
        }

        fn visit_async_arrow_function(
            &mut self,
            node: &'ast boa_ast::function::AsyncArrowFunction,
        ) -> ControlFlow<Self::BreakTy> {
            if bound_names(node.parameters())
                .iter()
                .any(|name| *name == Sym::AWAIT)
            {
                return ControlFlow::Break(());
            }
            node.parameters().visit_with(self)
        }

        fn visit_function_expression(
            &mut self,
            _node: &'ast FunctionExpression,
        ) -> ControlFlow<Self::BreakTy> {
            ControlFlow::Continue(())
        }

        fn visit_function_declaration(
            &mut self,
            _node: &'ast FunctionDeclaration,
        ) -> ControlFlow<Self::BreakTy> {
            ControlFlow::Continue(())
        }

        fn visit_generator_expression(
            &mut self,
            _node: &'ast GeneratorExpression,
        ) -> ControlFlow<Self::BreakTy> {
            ControlFlow::Continue(())
        }

        fn visit_generator_declaration(
            &mut self,
            _node: &'ast GeneratorDeclaration,
        ) -> ControlFlow<Self::BreakTy> {
            ControlFlow::Continue(())
        }

        fn visit_async_function_expression(
            &mut self,
            _node: &'ast AsyncFunctionExpression,
        ) -> ControlFlow<Self::BreakTy> {
            ControlFlow::Continue(())
        }

        fn visit_async_function_declaration(
            &mut self,
            _node: &'ast AsyncFunctionDeclaration,
        ) -> ControlFlow<Self::BreakTy> {
            ControlFlow::Continue(())
        }

        fn visit_async_generator_expression(
            &mut self,
            _node: &'ast AsyncGeneratorExpression,
        ) -> ControlFlow<Self::BreakTy> {
            ControlFlow::Continue(())
        }

        fn visit_async_generator_declaration(
            &mut self,
            _node: &'ast AsyncGeneratorDeclaration,
        ) -> ControlFlow<Self::BreakTy> {
            ControlFlow::Continue(())
        }

        fn visit_object_method_definition(
            &mut self,
            node: &'ast boa_ast::expression::literal::ObjectMethodDefinition,
        ) -> ControlFlow<Self::BreakTy> {
            node.name().visit_with(self)
        }

        fn visit_class_element(
            &mut self,
            node: &'ast ClassElement,
        ) -> ControlFlow<Self::BreakTy> {
            match node {
                ClassElement::MethodDefinition(method) => match method.name() {
                    ClassElementName::PropertyName(name) => name.visit_with(self),
                    ClassElementName::PrivateName(_) => ControlFlow::Continue(()),
                },
                ClassElement::FieldDefinition(field)
                | ClassElement::StaticFieldDefinition(field) => {
                    if let ControlFlow::Break(value) = field.name().visit_with(self) {
                        return ControlFlow::Break(value);
                    }
                    if let Some(initializer) = field.field() {
                        initializer.visit_with(self)
                    } else {
                        ControlFlow::Continue(())
                    }
                }
                ClassElement::PrivateFieldDefinition(field) => {
                    if let Some(initializer) = field.field() {
                        initializer.visit_with(self)
                    } else {
                        ControlFlow::Continue(())
                    }
                }
                ClassElement::PrivateStaticFieldDefinition(_, initializer) => {
                    if let Some(initializer) = initializer {
                        initializer.visit_with(self)
                    } else {
                        ControlFlow::Continue(())
                    }
                }
                ClassElement::StaticBlock(_) => ControlFlow::Continue(()),
            }
        }
    }

    parameters.visit_with(&mut AwaitBindingVisitor).is_break()
}

fn call_arguments_to_formal_parameters(
    arguments: &[Expression],
    trailing_comma: bool,
    strict: bool,
    span: Span,
) -> ParseResult<FormalParameterList> {
    let mut parameters = Vec::with_capacity(arguments.len());
    for (index, argument) in arguments.iter().enumerate() {
        if let Expression::Spread(spread) = argument {
            if index + 1 != arguments.len() {
                return Err(Error::general(
                    "rest parameter must be last formal parameter",
                    span.start(),
                ));
            }
            let variable = match spread.target() {
                Expression::Identifier(identifier) => Variable::from_identifier(*identifier, None),
                Expression::ObjectLiteral(object) => Variable::from_pattern(
                    object
                        .to_pattern(strict)
                        .ok_or_else(|| {
                            Error::general("invalid object rest parameter", span.start())
                        })?
                        .into(),
                    None,
                ),
                Expression::ArrayLiteral(array) => Variable::from_pattern(
                    array
                        .to_pattern(strict)
                        .ok_or_else(|| {
                            Error::general("invalid array rest parameter", span.start())
                        })?
                        .into(),
                    None,
                ),
                _ => {
                    return Err(Error::general(
                        "invalid rest parameter in async arrow function",
                        span.start(),
                    ));
                }
            };
            parameters.push(FormalParameter::new(variable, true));
        } else {
            expression_to_formal_parameters(argument, &mut parameters, strict, span)?;
        }
    }
    let parameters = FormalParameterList::from(parameters);
    if trailing_comma && parameters.has_rest_parameter() {
        return Err(Error::general(
            "rest parameter must be last and cannot have a trailing comma",
            span.start(),
        ));
    }
    for name in bound_names(&parameters) {
        if name == Sym::AWAIT {
            return Err(Error::general(
                "await is not a valid binding name in an async arrow function",
                span.start(),
            ));
        }
        if strict && (name == Sym::EVAL || name == Sym::ARGUMENTS) {
            return Err(Error::general(
                "eval and arguments are not valid binding names in strict mode",
                span.start(),
            ));
        }
    }
    if async_arrow_parameters_contain_await_binding_or_reference(&parameters) {
        return Err(Error::general(
            "await is not a valid binding name in an async arrow function",
            span.start(),
        ));
    }
    Ok(parameters)
}

/// Assignment expression parsing.
///
/// This can be one of the following:
///
///  - [`ConditionalExpression`](../conditional_operator/struct.ConditionalExpression.html)
///  - `YieldExpression`
///  - [`ArrowFunction`](../../function/arrow_function/struct.ArrowFunction.html)
///  - `AsyncArrowFunction`
///  - [`LeftHandSideExpression`][lhs] `=` `AssignmentExpression`
///  - [`LeftHandSideExpression`][lhs] `AssignmentOperator` `AssignmentExpression`
///
/// More information:
///  - [MDN documentation][mdn]
///  - [ECMAScript specification][spec]
///
/// [mdn]: https://developer.mozilla.org/en-US/docs/Web/JavaScript/Reference/Operators/Assignment_Operators#Assignment
/// [spec]: https://tc39.es/ecma262/#prod-AssignmentExpression
/// [lhs]: ../lhs_expression/struct.LeftHandSideExpression.html
#[derive(Debug, Clone, Copy)]
pub(in crate::parser) struct AssignmentExpression {
    allow_in: AllowIn,
    allow_yield: AllowYield,
    allow_await: AllowAwait,
}

impl AssignmentExpression {
    /// Creates a new `AssignmentExpression` parser.
    pub(in crate::parser) fn new<I, Y, A>(allow_in: I, allow_yield: Y, allow_await: A) -> Self
    where
        I: Into<AllowIn>,
        Y: Into<AllowYield>,
        A: Into<AllowAwait>,
    {
        Self {
            allow_in: allow_in.into(),
            allow_yield: allow_yield.into(),
            allow_await: allow_await.into(),
        }
    }
}

impl<R> TokenParser<R> for AssignmentExpression
where
    R: ReadChar,
{
    type Output = Expression;

    fn parse(self, cursor: &mut Cursor<R>, interner: &mut Interner) -> ParseResult<Expression> {
        let _timer = Profiler::global().start_event("AssignmentExpression", "Parsing");
        cursor.set_goal(InputElement::RegExp);
        let mut prefetched_lhs = None;

        // FerroScript: a literal followed by `,`, `}`, `]` or `)` is the
        // whole expression, as `PrimaryExpression` would make it: skip the
        // precedence levels between, each of which would peek past it. Data
        // in scripts (array and object literals) is mostly such values. A
        // token after a literal is lexed with the division goal, as the
        // levels it skips would.
        let literal = match cursor.peek(0, interner).or_abrupt()?.kind() {
            TokenKind::StringLiteral((sym, _)) => Some(Literal::from(*sym)),
            TokenKind::NumericLiteral(Numeric::Integer(value)) => Some(Literal::from(*value)),
            TokenKind::NumericLiteral(Numeric::Rational(value)) => Some(Literal::from(*value)),
            TokenKind::BooleanLiteral((value, ContainsEscapeSequence(false))) => Some(Literal::from(*value)),
            TokenKind::NullLiteral(ContainsEscapeSequence(false)) => Some(Literal::Null),
            _ => None,
        };
        if let Some(literal) = literal {
            cursor.set_goal(InputElement::Div);
            let ends = matches!(
                cursor.peek(1, interner)?.map(Token::kind),
                Some(TokenKind::Punctuator(
                    Punctuator::Comma | Punctuator::CloseBlock | Punctuator::CloseBracket | Punctuator::CloseParen
                ))
            );
            if ends {
                cursor.advance(interner);
                return Ok(literal.into());
            }
            cursor.set_goal(InputElement::RegExp);
        }

        match cursor.peek(0, interner).or_abrupt()?.kind() {
            // [+Yield]YieldExpression[?In, ?Await]
            TokenKind::Keyword((Keyword::Yield, _)) if self.allow_yield.0 => {
                return YieldExpression::new(self.allow_in, self.allow_await)
                    .parse(cursor, interner)
            }
            // ArrowFunction[?In, ?Yield, ?Await] -> ArrowParameters[?Yield, ?Await] -> BindingIdentifier[?Yield, ?Await]
            TokenKind::IdentifierName(_)
            | TokenKind::Keyword((Keyword::Yield | Keyword::Await, _)) => {
                cursor.set_goal(InputElement::Div);

                // Because we already peeked the identifier token, there may be a line terminator before the identifier token.
                // In that case we have to skip an additional token on the next peek.
                let skip_n = if cursor.peek_is_line_terminator(0, interner).or_abrupt()? {
                    2
                } else {
                    1
                };
                if let Ok(tok) =
                    cursor.peek_expect_no_lineterminator(skip_n, "assignment expression", interner)
                {
                    if tok.kind() == &TokenKind::Punctuator(Punctuator::Arrow) {
                        return ArrowFunction::new(
                            self.allow_in,
                            self.allow_yield,
                            self.allow_await,
                        )
                        .parse(cursor, interner)
                        .map(Expression::ArrowFunction);
                    }
                }
            }
            //  AsyncArrowFunction[?In, ?Yield, ?Await]
            TokenKind::Keyword((Keyword::Async, false)) => {
                let skip_n = if cursor.peek_is_line_terminator(0, interner).or_abrupt()? {
                    2
                } else {
                    1
                };

                let peek_1 = cursor.peek(1, interner).or_abrupt()?.kind().clone();
                if matches!(peek_1, TokenKind::Punctuator(Punctuator::OpenParen))
                    && !cursor
                        .peek_is_line_terminator(skip_n, interner)
                        .or_abrupt()?
                {
                    let params_span = cursor.peek(1, interner).or_abrupt()?.span();
                    let async_position = cursor.peek(0, interner).or_abrupt()?.span().start();
                    cursor.expect((Keyword::Async, false), "async call/arrow head", interner)?;
                    let (arguments, trailing_comma) =
                        Arguments::new(self.allow_yield, self.allow_await)
                            .parse_with_trailing_comma(cursor, interner)?;
                    let has_arrow = cursor.peek(0, interner)?.map(Token::kind)
                        == Some(&TokenKind::Punctuator(Punctuator::Arrow))
                        && !cursor.peek_is_line_terminator(0, interner).or_abrupt()?;
                    if has_arrow {
                        let parameters = call_arguments_to_formal_parameters(
                            &arguments,
                            trailing_comma,
                            cursor.strict(),
                            params_span,
                        )?;
                        let function = AsyncArrowFunction::new(self.allow_in, self.allow_yield)
                            .parse_after_parameters(
                                parameters,
                                params_span.start(),
                                async_position,
                                cursor,
                                interner,
                            )?;
                        return Ok(function.into());
                    }
                    let call = Call::new(
                        Expression::Identifier(interner.get_or_intern("async").into()),
                        arguments,
                    )
                    .into();
                    let call = LeftHandSideExpression::parse_call_tail(
                        self.allow_yield,
                        self.allow_await,
                        call,
                        cursor,
                        interner,
                    )?;
                    prefetched_lhs =
                        Some(
                            UpdateExpression::new(self.allow_yield, self.allow_await)
                                .parse_from_lhs(call, async_position, cursor, interner)?,
                        );
                } else if matches!(
                    peek_1,
                    TokenKind::IdentifierName(_)
                        | TokenKind::Keyword((Keyword::Yield | Keyword::Await | Keyword::Of, _))
                ) && !cursor
                    .peek_is_line_terminator(skip_n, interner)
                    .or_abrupt()?
                    && matches!(
                        cursor.peek(2, interner).or_abrupt()?.kind(),
                        TokenKind::Punctuator(Punctuator::Arrow)
                    )
                {
                    return Ok(AsyncArrowFunction::new(self.allow_in, self.allow_yield)
                        .parse(cursor, interner)?
                        .into());
                }
            }
            _ => {}
        }

        cursor.set_goal(InputElement::Div);

        let position = cursor.peek(0, interner).or_abrupt()?.span().start();
        let mut lhs = if let Some(expression) = prefetched_lhs {
            ConditionalExpression::new(self.allow_in, self.allow_yield, self.allow_await)
                .parse_from(expression, cursor, interner)?
        } else {
            ConditionalExpression::new(self.allow_in, self.allow_yield, self.allow_await)
                .parse(cursor, interner)?
        };

        // If the left hand side is a parameter list, we must parse an arrow function.
        if let Expression::FormalParameterList(parameters) = lhs {
            cursor.peek_expect_no_lineterminator(0, "arrow function", interner)?;

            cursor.expect(
                TokenKind::Punctuator(Punctuator::Arrow),
                "arrow function",
                interner,
            )?;
            let arrow = cursor.arrow();
            cursor.set_arrow(true);
            let body = ConciseBody::new(self.allow_in).parse(cursor, interner)?;
            cursor.set_arrow(arrow);

            // Early Error: ArrowFormalParameters are UniqueFormalParameters.
            if parameters.has_duplicates() {
                return Err(Error::lex(LexError::Syntax(
                    "Duplicate parameter name not allowed in this context".into(),
                    position,
                )));
            }

            // Early Error: It is a Syntax Error if ArrowParameters Contains YieldExpression is true.
            if contains(&parameters, ContainsSymbol::YieldExpression) {
                return Err(Error::lex(LexError::Syntax(
                    "Yield expression not allowed in this context".into(),
                    position,
                )));
            }

            // Early Error: It is a Syntax Error if ArrowParameters Contains AwaitExpression is true.
            if contains(&parameters, ContainsSymbol::AwaitExpression) {
                return Err(Error::lex(LexError::Syntax(
                    "Await expression not allowed in this context".into(),
                    position,
                )));
            }

            // Early Error: It is a Syntax Error if ConciseBodyContainsUseStrict of ConciseBody is true
            // and IsSimpleParameterList of ArrowParameters is false.
            if body.strict() && !parameters.is_simple() {
                return Err(Error::lex(LexError::Syntax(
                    "Illegal 'use strict' directive in function with non-simple parameter list"
                        .into(),
                    position,
                )));
            }

            // It is a Syntax Error if any element of the BoundNames of ArrowParameters
            // also occurs in the LexicallyDeclaredNames of ConciseBody.
            // https://tc39.es/ecma262/#sec-arrow-function-definitions-static-semantics-early-errors
            name_in_lexically_declared_names(
                &bound_names(&parameters),
                &lexically_declared_names(&body),
                position,
                interner,
            )?;

            let body = body.with_source_span(cursor.span_since(position));
            return Ok(boa_ast::function::ArrowFunction::new(None, parameters, body).into());
        }

        // Review if we are trying to assign to an invalid left hand side expression.
        if let Some(tok) = cursor.peek(0, interner)?.cloned() {
            match tok.kind() {
                TokenKind::Punctuator(Punctuator::Assign) => {
                    cursor.advance(interner);
                    cursor.set_goal(InputElement::RegExp);

                    let annex_b_call = if cursor.strict() {
                        None
                    } else {
                        fn is_call(expression: &Expression) -> bool {
                            match expression {
                                Expression::Call(_) => true,
                                Expression::Parenthesized(parenthesized) => {
                                    is_call(parenthesized.expression())
                                }
                                _ => false,
                            }
                        }
                        is_call(&lhs).then(|| AssignTarget::AnnexBCall(lhs.clone()))
                    };
                    if let Some(target) =
                        AssignTarget::from_expression(&lhs, cursor.strict()).or(annex_b_call)
                    {
                        let expr = self.parse(cursor, interner)?;
                        // Keep source anonymity intact in the AST. The runtime
                        // evaluator performs NamedEvaluation at the assignment
                        // reference, where it can distinguish inferred names
                        // from explicitly named function expressions.
                        lhs = Assign::new(AssignOp::Assign, target, expr).into();
                    } else {
                        return Err(Error::lex(LexError::Syntax(
                            "Invalid left-hand side in assignment".into(),
                            tok.span().start(),
                        )));
                    }
                }
                TokenKind::Punctuator(p) if p.as_assign_op().is_some() => {
                    cursor.advance(interner);
                    let assignop = p.as_assign_op().expect("assignop disappeared");
                    let normal_target = AssignTarget::from_expression_simple(&lhs, cursor.strict());
                    let annex_b_target = if cursor.strict()
                        || matches!(
                            assignop,
                            AssignOp::BoolAnd | AssignOp::BoolOr | AssignOp::Coalesce
                        ) {
                        None
                    } else {
                        fn is_call(expression: &Expression) -> bool {
                            match expression {
                                Expression::Call(_) => true,
                                Expression::Parenthesized(parenthesized) => {
                                    is_call(parenthesized.expression())
                                }
                                _ => false,
                            }
                        }
                        is_call(&lhs).then(|| AssignTarget::AnnexBCall(lhs.clone()))
                    };
                    if let Some(target) = normal_target.or(annex_b_target) {
                        let rhs = self.parse(cursor, interner)?;
                        lhs = Assign::new(assignop, target, rhs).into();
                    } else {
                        return Err(Error::lex(LexError::Syntax(
                            "Invalid left-hand side in assignment".into(),
                            tok.span().start(),
                        )));
                    }
                }
                _ => {}
            }
        }

        Ok(lhs)
    }
}
