//! Replace closed immutable records with saved field values. Each field's
//! initializer executes once, in place and in source order. Virtual aliases
//! share an Rc DAG, avoiding recursive expansion of shared nested records.
//!
//! Eligibility relies on immutable records without observable identity. Values
//! passed to functions, returned, or stored in collections stay materialized.
//! Whole-record runtime uses and their descendants additionally stay generic.
use std::rc::Rc;

use anyhow::{Context, Result, ensure};

use crate::ir::{
    Condition, Expression, ExpressionKind as E, Function, Local, LocalId, Program, Record,
    Statement as S,
};

pub fn replace(program: &Program) -> Result<Program> {
    let mut records = program.records.clone();
    for record in &mut records {
        record.scalar_replaced =
            !record.escapes && !record.materialized && !program.shapes[record.shape].recursive;
    }
    Ok(Program {
        functions: program
            .functions
            .iter()
            .map(|function| Rewriter::rewrite(function, &records))
            .collect::<Result<_>>()?,
        main: Rewriter::rewrite(&program.main, &records)?,
        records,
        shapes: program.shapes.clone(),
        arrays: program.arrays.clone(),
        buffers: program.buffers.clone(),
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn deeply_shared_records_have_compact_optimized_ir() {
        let mut source = String::from("const r0 = { value: 7 };\n");
        for i in 1..=24 {
            source.push_str(&format!(
                "const r{i} = {{ left: r{}, right: r{} }};\n",
                i - 1,
                i - 1
            ));
        }
        source.push_str(&format!("console.log(r24{}.value);", ".left".repeat(24)));
        let region = tsrs_core::arena::Region::new(1 << 20);
        let _scope = region.enter();
        let checked = crate::frontend::check(&source).unwrap();
        let mut checker = checked
            .program
            .get_type_checker_for_file(&checked.context, checked.file);
        let program = crate::ir::build(checked.file, &mut checker).unwrap();
        let optimized = super::replace(&program).unwrap();
        // A tree expansion would contain 2^24 leaf values. The optimized IR
        // should stay small and read the one saved value at its final use.
        // Includes separate shape and provenance tables; both remain linear.
        assert!(format!("{optimized:#?}").len() < 50_000);
        assert_eq!(optimized.main.locals.len(), 1);
        assert!(optimized.records.iter().all(|r| r.scalar_replaced));
    }
}

#[derive(Clone)]
enum Value {
    Runtime(Expression),
    Record(Rc<Vec<Value>>),
}

struct Rewritten {
    effects: Vec<S>,
    value: Value,
}

impl Rewritten {
    fn runtime(expression: Expression) -> Self {
        Self {
            effects: Vec::new(),
            value: Value::Runtime(expression),
        }
    }

    fn into_runtime(self) -> Result<Expression> {
        let Value::Runtime(value) = self.value else {
            anyhow::bail!("internal error: scalar record reached a runtime value boundary");
        };
        Ok(if self.effects.is_empty() {
            value
        } else {
            Expression {
                ty: value.ty.clone(),
                kind: E::Sequence {
                    statements: self.effects,
                    value: Box::new(value),
                },
            }
        })
    }
}

struct Rewriter<'a> {
    source: &'a Function,
    records: &'a [Record],
    bindings: Vec<Option<Value>>,
    locals: Vec<Local>,
}

impl<'a> Rewriter<'a> {
    fn rewrite(source: &'a Function, records: &'a [Record]) -> Result<Function> {
        let mut rewriter = Self {
            source,
            records,
            bindings: vec![None; source.locals.len()],
            locals: Vec::new(),
        };
        for id in 0..source.parameters {
            let local = rewriter.add_local(source.locals[id].clone());
            rewriter.bindings[id] = Some(Value::Runtime(local));
        }
        let body = rewriter.statements(&source.body)?;
        Ok(Function {
            name: source.name.clone(),
            parameters: source.parameters,
            return_type: source.return_type.clone(),
            locals: rewriter.locals,
            body,
        })
    }

    fn add_local(&mut self, local: Local) -> Expression {
        let expression = Expression {
            ty: local.ty.clone(),
            kind: E::Local(self.locals.len()),
        };
        self.locals.push(local);
        expression
    }

    fn binding(&self, id: LocalId) -> Result<Value> {
        self.bindings[id]
            .clone()
            .context("internal error: scalar pass read an unbound local")
    }

    fn statements(&mut self, statements: &[S]) -> Result<Vec<S>> {
        let mut output = Vec::new();
        for statement in statements {
            match statement {
                S::FieldWrite {
                    object,
                    index,
                    value,
                } => output.push(S::FieldWrite {
                    object: self.expression(object)?.into_runtime()?,
                    index: *index,
                    value: self.expression(value)?.into_runtime()?,
                }),
                S::If {
                    condition,
                    then_body,
                    else_body,
                } => output.push(S::If {
                    condition: self.condition(condition)?,
                    then_body: self.statements(then_body)?,
                    else_body: self.statements(else_body)?,
                }),
                S::BufferWrite {
                    buffer,
                    index,
                    value,
                } => output.push(S::BufferWrite {
                    buffer: self.expression(buffer)?.into_runtime()?,
                    index: self.expression(index)?.into_runtime()?,
                    value: self.expression(value)?.into_runtime()?,
                }),
                S::Bind(id, expression) => {
                    let rewritten = self.expression(expression)?;
                    output.extend(rewritten.effects);
                    match rewritten.value {
                        Value::Record(fields) => {
                            ensure!(
                                !self.source.locals[*id].mutable,
                                "internal error: cannot replace a mutable record binding"
                            );
                            self.bindings[*id] = Some(Value::Record(fields));
                        }
                        Value::Runtime(value) => {
                            let local = self.add_local(self.source.locals[*id].clone());
                            let E::Local(new_id) = local.kind else {
                                unreachable!()
                            };
                            output.push(S::Bind(new_id, value));
                            self.bindings[*id] = Some(Value::Runtime(local));
                        }
                    }
                }
                S::Assign(id, expression) => {
                    let value = self.expression(expression)?.into_runtime()?;
                    let Value::Runtime(Expression {
                        kind: E::Local(id), ..
                    }) = self.binding(*id)?
                    else {
                        anyhow::bail!("internal error: scalar assignment target is not a local");
                    };
                    output.push(S::Assign(id, value));
                }
                S::Evaluate(expression) => {
                    let rewritten = self.expression(expression)?;
                    output.extend(rewritten.effects);
                    if let Value::Runtime(value) = rewritten.value {
                        output.push(S::Evaluate(value));
                    }
                }
                S::Log(expression) => {
                    output.push(S::Log(self.expression(expression)?.into_runtime()?));
                }
                S::Return(expression) => {
                    output.push(S::Return(self.expression(expression)?.into_runtime()?));
                }
                S::Block(body) => output.push(S::Block(self.statements(body)?)),
                S::Push { array, value } => output.push(S::Push {
                    array: self.expression(array)?.into_runtime()?,
                    value: self.expression(value)?.into_runtime()?,
                }),
                S::ForEach {
                    array,
                    binding,
                    body,
                } => {
                    let array = self.expression(array)?.into_runtime()?;
                    let local = self.add_local(self.source.locals[*binding].clone());
                    let E::Local(id) = local.kind else {
                        unreachable!()
                    };
                    self.bindings[*binding] = Some(Value::Runtime(local));
                    let body = self.statements(body)?;
                    output.push(S::ForEach {
                        array,
                        binding: id,
                        body,
                    });
                }
                S::For {
                    initializer,
                    condition,
                    update,
                    body,
                } => {
                    let initializer = self.statements(initializer)?;
                    // Effects in a condition stay inside the condition: they
                    // run on every test, including the final false test.
                    let condition = self.condition(condition)?;
                    let body = self.statements(body)?;
                    let update = Box::new(S::Block(self.statements(std::slice::from_ref(update))?));
                    output.push(S::For {
                        initializer,
                        condition,
                        update,
                        body,
                    });
                }
            }
        }
        Ok(output)
    }

    fn condition(&mut self, condition: &Condition) -> Result<Condition> {
        Ok(match condition {
            Condition::IsNull { value, negate } => Condition::IsNull {
                value: self.expression(value)?.into_runtime()?,
                negate: *negate,
            },
            Condition::Compare { op, left, right } => Condition::Compare {
                op: *op,
                left: self.expression(left)?.into_runtime()?,
                right: self.expression(right)?.into_runtime()?,
            },
            Condition::And(a, b) => {
                Condition::And(Box::new(self.condition(a)?), Box::new(self.condition(b)?))
            }
            Condition::Or(a, b) => {
                Condition::Or(Box::new(self.condition(a)?), Box::new(self.condition(b)?))
            }
        })
    }

    fn expression(&mut self, expression: &Expression) -> Result<Rewritten> {
        let kind = match &expression.kind {
            E::NewBuffer { id, length } => E::NewBuffer {
                id: *id,
                length: *length,
            },
            E::BufferLength(v) => E::BufferLength(Box::new(self.expression(v)?.into_runtime()?)),
            E::BufferRead { buffer, index } => E::BufferRead {
                buffer: Box::new(self.expression(buffer)?.into_runtime()?),
                index: Box::new(self.expression(index)?.into_runtime()?),
            },
            E::ToNumber(v) => E::ToNumber(Box::new(self.expression(v)?.into_runtime()?)),
            E::ToInt32(v) => E::ToInt32(Box::new(self.expression(v)?.into_runtime()?)),
            E::Sqrt(v) => E::Sqrt(Box::new(self.expression(v)?.into_runtime()?)),
            E::Conditional { condition, yes, no } => E::Conditional {
                condition: Box::new(self.condition(condition)?),
                yes: Box::new(self.expression(yes)?.into_runtime()?),
                no: Box::new(self.expression(no)?.into_runtime()?),
            },
            E::Narrowed(v) => E::Narrowed(Box::new(self.expression(v)?.into_runtime()?)),
            E::NonNull(v) => E::NonNull(Box::new(self.expression(v)?.into_runtime()?)),
            E::Null | E::Number(_) | E::String(_) => {
                return Ok(Rewritten::runtime(expression.clone()));
            }
            E::NewArray { id } => E::NewArray { id: *id },
            E::ArrayLength(array) => {
                E::ArrayLength(Box::new(self.expression(array)?.into_runtime()?))
            }
            E::Local(id) => {
                return Ok(Rewritten {
                    effects: Vec::new(),
                    value: self.binding(*id)?,
                });
            }
            E::NewRecord { site, values } if self.records[*site].scalar_replaced => {
                let mut effects = Vec::new();
                let mut fields = Vec::new();
                for (index, value) in values.iter().enumerate() {
                    let rewritten = self.expression(value)?;
                    effects.extend(rewritten.effects);
                    fields.push(match rewritten.value {
                        Value::Record(fields) => Value::Record(fields),
                        Value::Runtime(value) => {
                            // Save even a local read: a numeric let may change
                            // later, but the original field was a snapshot.
                            let local = self.add_local(Local {
                                name: format!("scalar_{site}_field_{index}"),
                                ty: value.ty.clone(),
                                mutable: false,
                            });
                            let E::Local(id) = local.kind else {
                                unreachable!()
                            };
                            effects.push(S::Bind(id, value));
                            Value::Runtime(local)
                        }
                    });
                }
                return Ok(Rewritten {
                    effects,
                    value: Value::Record(Rc::new(fields)),
                });
            }
            E::Field { object, index } => {
                let receiver = self.expression(object)?;
                if let Value::Record(fields) = receiver.value {
                    return Ok(Rewritten {
                        effects: receiver.effects,
                        value: fields[*index].clone(),
                    });
                }
                E::Field {
                    object: Box::new(receiver.into_runtime()?),
                    index: *index,
                }
            }
            E::Negate(value) => E::Negate(Box::new(self.expression(value)?.into_runtime()?)),
            E::Binary(op, left, right) => E::Binary(
                *op,
                Box::new(self.expression(left)?.into_runtime()?),
                Box::new(self.expression(right)?.into_runtime()?),
            ),
            E::Call {
                function,
                arguments,
            } => E::Call {
                function: *function,
                arguments: arguments
                    .iter()
                    .map(|arg| self.expression(arg)?.into_runtime())
                    .collect::<Result<_>>()?,
            },
            E::NewRecord { site, values } => E::NewRecord {
                site: *site,
                values: values
                    .iter()
                    .map(|value| self.expression(value)?.into_runtime())
                    .collect::<Result<_>>()?,
            },
            E::Sequence { statements, value } => E::Sequence {
                statements: self.statements(statements)?,
                value: Box::new(self.expression(value)?.into_runtime()?),
            },
        };
        Ok(Rewritten::runtime(Expression {
            ty: expression.ty.clone(),
            kind,
        }))
    }
}
