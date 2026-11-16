//! Bounded lowering of the withdrawn try/catch/rethrow encoding to try_table.
//!
//! Original validation precedes this pass. All labels are remapped from the
//! original control stack; no byte-pattern substitution or host catch frame is
//! involved. A caught exnref is saved in a private local, preserving identity.
use super::{MAX_MODULE_BYTES, Result, api};
use std::borrow::Cow;
use wasm_encoder::{
    BlockType as B, Catch, CodeSection, Function, Instruction as I, Module, TypeSection,
    ValType as V,
    reencode::{Reencode, RoundtripReencoder},
};
use wasmparser::{BlockType, FuncType, Operator, OperatorsReader, Parser, Payload, TypeRef};

struct Handler<'a> {
    tag: Option<u32>,
    body: Vec<Node<'a>>,
}
enum Node<'a> {
    Op(Operator<'a>),
    Try {
        ty: BlockType,
        body: Vec<Node<'a>>,
        handlers: Vec<Handler<'a>>,
    },
}
fn read_try<'a>(reader: &mut OperatorsReader<'a>, ty: BlockType, depth: usize) -> Result<Node<'a>> {
    if depth >= 64 {
        return Err(api(0, "Legacy exception nesting limit exceeded"));
    }
    let mut body = Vec::new();
    let mut handlers: Vec<Handler<'a>> = Vec::new();
    let mut blocks = 0;
    loop {
        let op = reader.read().map_err(|e| api(0, e.to_string()))?;
        let node = match op {
            Operator::Try { blockty } => read_try(reader, blockty, depth + 1)?,
            Operator::Catch { tag_index } if blocks == 0 => {
                if handlers.len() >= 256 {
                    return Err(api(0, "Legacy catch limit exceeded"));
                }
                handlers.push(Handler {
                    tag: Some(tag_index),
                    body: Vec::new(),
                });
                continue;
            }
            Operator::CatchAll if blocks == 0 => {
                handlers.push(Handler {
                    tag: None,
                    body: Vec::new(),
                });
                continue;
            }
            Operator::End if blocks == 0 => break,
            Operator::Delegate { .. } => {
                return Err(api(0, "Legacy delegate encoding is not supported"));
            }
            Operator::TryTable { .. } => {
                return Err(api(
                    0,
                    "Mixed legacy and try_table encoding is not supported",
                ));
            }
            Operator::Block { .. } | Operator::Loop { .. } | Operator::If { .. } => {
                blocks += 1;
                Node::Op(op)
            }
            Operator::End => {
                blocks -= 1;
                Node::Op(op)
            }
            _ => Node::Op(op),
        };
        if let Some(handler) = handlers.last_mut() {
            handler.body.push(node);
        } else {
            body.push(node);
        }
    }
    Ok(Node::Try { ty, body, handlers })
}
fn read_body<'a>(mut reader: OperatorsReader<'a>) -> Result<Vec<Node<'a>>> {
    let mut nodes = Vec::new();
    while !reader.eof() {
        let op = reader.read().map_err(|e| api(0, e.to_string()))?;
        nodes.push(match op {
            Operator::Try { blockty } => read_try(&mut reader, blockty, 0)?,
            other => Node::Op(other),
        });
    }
    Ok(nodes)
}
fn try_count(nodes: &[Node<'_>]) -> u32 {
    nodes
        .iter()
        .map(|n| match n {
            Node::Op(_) => 0,
            Node::Try { body, handlers, .. } => {
                1 + try_count(body) + handlers.iter().map(|h| try_count(&h.body)).sum::<u32>()
            }
        })
        .sum()
}
#[derive(Clone, Copy)]
struct Label {
    depth: u32,
    exception: Option<u32>,
}
struct Emitter<'a> {
    original_types: &'a [FuncType],
    tags: &'a [u32],
    extra: &'a mut Vec<(Vec<V>, Vec<V>)>,
    extra_units: &'a mut usize,
    function: Function,
    labels: Vec<Label>,
    depth: u32,
    next_exception: u32,
}
impl Emitter<'_> {
    fn emit(&mut self, instruction: I<'_>) {
        self.function.instruction(&instruction);
    }
    fn label(&self, old: u32) -> Result<u32> {
        let index = self
            .labels
            .len()
            .checked_sub(old as usize + 1)
            .ok_or_else(|| api(0, "Invalid legacy branch label"))?;
        Ok(self.depth - self.labels[index].depth)
    }
    fn block_type(&self, ty: BlockType) -> Result<B> {
        RoundtripReencoder
            .block_type(ty)
            .map_err(|e| api(0, e.to_string()))
    }
    fn parameters(&self, ty: BlockType) -> Result<Vec<V>> {
        match ty {
            BlockType::FuncType(i) => self.original_types[i as usize]
                .params()
                .iter()
                .map(|t| {
                    RoundtripReencoder
                        .val_type(*t)
                        .map_err(|e| api(0, e.to_string()))
                })
                .collect(),
            _ => Ok(Vec::new()),
        }
    }
    fn nodes(&mut self, nodes: Vec<Node<'_>>) -> Result<()> {
        for node in nodes {
            match node {
                Node::Try { ty, body, handlers } => self.legacy_try(ty, body, handlers)?,
                Node::Op(op) => match op {
                    Operator::Block { .. } | Operator::Loop { .. } | Operator::If { .. } => {
                        let instruction = RoundtripReencoder
                            .instruction(op)
                            .map_err(|e| api(0, e.to_string()))?;
                        self.emit(instruction);
                        self.depth += 1;
                        self.labels.push(Label {
                            depth: self.depth,
                            exception: None,
                        });
                    }
                    Operator::End => {
                        self.emit(I::End);
                        self.labels.pop();
                        self.depth = self.depth.saturating_sub(1);
                    }
                    Operator::Br { relative_depth } => {
                        self.emit(I::Br(self.label(relative_depth)?))
                    }
                    Operator::BrIf { relative_depth } => {
                        self.emit(I::BrIf(self.label(relative_depth)?))
                    }
                    Operator::BrOnNull { relative_depth } => {
                        self.emit(I::BrOnNull(self.label(relative_depth)?))
                    }
                    Operator::BrOnNonNull { relative_depth } => {
                        self.emit(I::BrOnNonNull(self.label(relative_depth)?))
                    }
                    Operator::BrTable { targets } => {
                        let labels = targets
                            .targets()
                            .map(|t| self.label(t.map_err(|e| api(0, e.to_string()))?))
                            .collect::<Result<Vec<_>>>()?;
                        self.emit(I::BrTable(
                            Cow::Owned(labels),
                            self.label(targets.default())?,
                        ));
                    }
                    Operator::Rethrow { relative_depth } => {
                        let index = self
                            .labels
                            .len()
                            .checked_sub(relative_depth as usize + 1)
                            .ok_or_else(|| api(0, "Invalid legacy rethrow"))?;
                        let local = self.labels[index]
                            .exception
                            .ok_or_else(|| api(0, "Legacy rethrow outside catch"))?;
                        self.emit(I::LocalGet(local));
                        self.emit(I::RefAsNonNull);
                        self.emit(I::ThrowRef);
                    }
                    Operator::TryTable { .. }
                    | Operator::Delegate { .. }
                    | Operator::Catch { .. }
                    | Operator::CatchAll => {
                        return Err(api(0, "Unsupported mixed legacy exception control"));
                    }
                    other => self.emit(
                        RoundtripReencoder
                            .instruction(other)
                            .map_err(|e| api(0, e.to_string()))?,
                    ),
                },
            }
        }
        Ok(())
    }
    fn legacy_try(
        &mut self,
        ty: BlockType,
        body: Vec<Node<'_>>,
        handlers: Vec<Handler<'_>>,
    ) -> Result<()> {
        let params = self.parameters(ty)?;
        let block = self.block_type(ty)?;
        let exception = self.next_exception;
        self.next_exception += 1;
        self.emit(I::Block(block));
        self.depth += 1;
        let end = self.depth;
        self.labels.push(Label {
            depth: end,
            exception: None,
        });
        // Innermost block is handler zero; normal completion branches over all
        // handlers. Catch targets are outside try_table, as its encoding requires.
        for handler in handlers.iter().rev() {
            let mut results = if let Some(tag) = handler.tag {
                self.original_types[self.tags[tag as usize] as usize]
                    .params()
                    .iter()
                    .map(|t| {
                        RoundtripReencoder
                            .val_type(*t)
                            .map_err(|e| api(0, e.to_string()))
                    })
                    .collect::<Result<Vec<_>>>()?
            } else {
                Vec::new()
            };
            results.push(V::Ref(wasm_encoder::RefType {
                nullable: false,
                heap_type: wasm_encoder::HeapType::Abstract {
                    shared: false,
                    ty: wasm_encoder::AbstractHeapType::Exn,
                },
            }));
            if self.extra.len() + self.original_types.len() >= 10000 {
                return Err(api(0, "Legacy generated type limit exceeded"));
            }
            let units = params.len() + results.len() + 1;
            *self.extra_units = self.extra_units.saturating_add(units);
            if *self.extra_units > MAX_MODULE_BYTES / std::mem::size_of::<V>() {
                return Err(api(0, "Legacy generated metadata limit exceeded"));
            }
            let index = (self.original_types.len() + self.extra.len()) as u32;
            self.extra.push((params.clone(), results));
            self.emit(I::Block(B::FunctionType(index)));
            self.depth += 1;
        }
        let catches = handlers
            .iter()
            .enumerate()
            .map(|(i, h)| match h.tag {
                Some(tag) => Catch::OneRef {
                    tag,
                    label: i as u32,
                },
                None => Catch::AllRef { label: i as u32 },
            })
            .collect::<Vec<_>>();
        self.emit(I::TryTable(block, Cow::Owned(catches)));
        self.depth += 1;
        self.nodes(body)?;
        self.emit(I::End);
        self.depth -= 1;
        self.emit(I::Br(self.depth - end));
        for handler in handlers {
            self.emit(I::End);
            self.depth -= 1;
            self.emit(I::LocalSet(exception));
            self.labels.last_mut().unwrap().exception = Some(exception);
            self.nodes(handler.body)?;
            self.emit(I::Br(self.depth - end));
        }
        self.labels.pop();
        self.emit(I::End);
        self.depth -= 1;
        Ok(())
    }
}
struct Rebuild {
    extra: Vec<(Vec<V>, Vec<V>)>,
    functions: Vec<Function>,
}
impl Reencode for Rebuild {
    type Error = std::convert::Infallible;
    fn parse_type_section(
        &mut self,
        section: &mut TypeSection,
        reader: wasmparser::TypeSectionReader<'_>,
    ) -> std::result::Result<(), wasm_encoder::reencode::Error<Self::Error>> {
        wasm_encoder::reencode::utils::parse_type_section(self, section, reader)?;
        for (params, results) in &self.extra {
            section
                .ty()
                .function(params.iter().copied(), results.iter().copied());
        }
        Ok(())
    }
    fn parse_code_section(
        &mut self,
        section: &mut CodeSection,
        _reader: wasmparser::CodeSectionReader<'_>,
    ) -> std::result::Result<(), wasm_encoder::reencode::Error<Self::Error>> {
        for function in &self.functions {
            section.function(function);
        }
        Ok(())
    }
}
pub(super) fn lower(bytes: &[u8]) -> Result<Vec<u8>> {
    let mut types = Vec::new();
    let mut tags = Vec::new();
    let mut function_types = Vec::new();
    let mut extra = Vec::new();
    let mut functions = Vec::new();
    let mut extra_units = 0;
    let mut code_bytes = 0;
    for payload in Parser::new(0).parse_all(bytes) {
        match payload.map_err(|e| api(0, e.to_string()))? {
            Payload::TypeSection(section) => {
                for ty in section.into_iter_err_on_gc_types() {
                    types.push(ty.map_err(|e| api(0, e.to_string()))?);
                }
            }
            Payload::ImportSection(section) => {
                for import in section.into_imports() {
                    if let TypeRef::Tag(tag) = import.map_err(|e| api(0, e.to_string()))?.ty {
                        tags.push(tag.func_type_idx);
                    }
                }
            }
            Payload::TagSection(section) => {
                for tag in section {
                    tags.push(tag.map_err(|e| api(0, e.to_string()))?.func_type_idx);
                }
            }
            Payload::FunctionSection(section) => {
                for ty in section {
                    function_types.push(ty.map_err(|e| api(0, e.to_string()))?);
                }
            }
            Payload::CodeSectionEntry(body) => {
                let original_ops = body
                    .get_operators_reader()
                    .map_err(|e| api(0, e.to_string()))?;
                let original_code =
                    &bytes[original_ops.original_position() as usize..body.range().end as usize];
                let nodes = read_body(original_ops)?;
                let tries = try_count(&nodes);
                let mut locals = body
                    .get_locals_reader()
                    .map_err(|e| api(0, e.to_string()))?
                    .into_iter()
                    .map(|v| {
                        let (n, t) = v.map_err(|e| api(0, e.to_string()))?;
                        Ok((
                            n,
                            RoundtripReencoder
                                .val_type(t)
                                .map_err(|e| api(0, e.to_string()))?,
                        ))
                    })
                    .collect::<Result<Vec<_>>>()?;
                let parameters = types[function_types[functions.len()] as usize]
                    .params()
                    .len() as u32;
                let first = parameters + locals.iter().map(|(n, _)| *n).sum::<u32>();
                if first.saturating_add(tries) > 50000 {
                    return Err(api(0, "Legacy local limit exceeded"));
                }
                if tries > 0 {
                    locals.push((tries, V::EXNREF));
                }
                let mut emitter = Emitter {
                    original_types: &types,
                    tags: &tags,
                    extra: &mut extra,
                    extra_units: &mut extra_units,
                    function: Function::new(locals),
                    labels: vec![Label {
                        depth: 0,
                        exception: None,
                    }],
                    depth: 0,
                    next_exception: first,
                };
                if tries == 0 {
                    emitter.function.raw(original_code.iter().copied());
                } else {
                    emitter.nodes(nodes)?;
                }
                code_bytes += emitter.function.byte_len();
                if code_bytes > MAX_MODULE_BYTES {
                    return Err(api(0, "Legacy generated code limit exceeded"));
                }
                functions.push(emitter.function);
            }
            _ => {}
        }
    }
    let mut module = Module::new();
    Rebuild { extra, functions }
        .parse_core_module(&mut module, Parser::new(0), bytes)
        .map_err(|e| api(0, e.to_string()))?;
    let bytes = module.finish();
    if bytes.len() > MAX_MODULE_BYTES {
        return Err(api(0, "Lowered legacy module size limit exceeded"));
    }
    Ok(bytes)
}
