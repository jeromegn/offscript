//! Structural shapes are independent of allocation sites. Provenance nodes are
//! unified only by actual value flow (calls, returns, annotations, collection
//! elements). A group's representation is selected before emitting any code.
use crate::ir::{Record, Type};
use anyhow::{Context, Result, bail, ensure};
use std::collections::{BTreeMap, BTreeSet};
use tsrs_ast::{Kind, Node};
use tsrs_core::P;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Schema {
    Void,
    Null,
    Nullable(Box<Schema>),
    Number,
    String,
    Buffer,
    Record(usize),
    Array(Box<Schema>, bool),
}

#[derive(Clone, Debug)]
pub struct Shape {
    /// Stable layout order; literal evaluation order is tracked separately.
    pub fields: Vec<(String, Schema)>,
    /// Class layouts are nominal and mutable; plain records remain immutable.
    pub class: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Array {
    pub element: Type,
    pub group: usize,
}

#[derive(Clone, Debug)]
pub struct Buffer {
    pub length: Option<u32>,
    pub min_length: Option<u32>,
    pub max_length: Option<u32>,
    pub group: usize,
}

#[derive(Default)]
pub struct Facts {
    pub records: Vec<Record>,
    pub shapes: Vec<Shape>,
    pub arrays: Vec<Array>,
    pub buffers: Vec<Buffer>,
    pub aliases: BTreeMap<String, P<Node>>,
    pub classes: BTreeMap<String, P<Node>>,
    schemas: BTreeMap<String, Schema>,
    resolving: BTreeSet<String>,
    record_edges: BTreeSet<(usize, usize)>,
    array_edges: BTreeSet<(usize, usize)>,
    buffer_edges: BTreeSet<(usize, usize)>,
    pub generic_roots: BTreeSet<usize>,
    material_roots: BTreeSet<usize>,
}

impl Facts {
    pub fn validate_aliases(&mut self) -> Result<()> {
        for name in self.classes.clone().keys() {
            self.named_schema(name)?;
        }
        for (name, node) in self.aliases.clone() {
            self.resolving.insert(name.clone());
            let schema = self.parse_schema(node)?;
            self.resolving.remove(&name);
            self.schemas.insert(name, schema);
        }
        Ok(())
    }
    fn intern(&mut self, fields: Vec<(String, Schema)>) -> usize {
        if let Some(id) = self.shapes.iter().position(|s| {
            s.class.is_none()
                && s.fields.len() == fields.len()
                && fields.iter().all(|f| s.fields.contains(f))
        }) {
            return id;
        }
        let id = self.shapes.len();
        self.shapes.push(Shape {
            fields,
            class: None,
        });
        id
    }

    pub fn schema(&self, ty: &Type) -> Schema {
        match ty {
            Type::Void => Schema::Void,
            Type::Null => Schema::Null,
            Type::Nullable(inner) => Schema::Nullable(Box::new(self.schema(inner))),
            Type::Number => Schema::Number,
            Type::String => Schema::String,
            Type::Buffer(_) => Schema::Buffer,
            Type::Record(id) => Schema::Record(self.records[*id].shape),
            Type::Array { id, readonly } => {
                Schema::Array(Box::new(self.schema(&self.arrays[*id].element)), *readonly)
            }
        }
    }

    pub fn record(
        &mut self,
        source_byte: String,
        fields: Vec<(String, Type)>,
        allocation: bool,
    ) -> Result<usize> {
        ensure!(
            fields
                .iter()
                .all(|(_, ty)| !matches!(ty, Type::Array { .. } | Type::Void)),
            "arrays in record fields unsupported"
        );
        let shape = self.intern(
            fields
                .iter()
                .map(|(name, ty)| (name.clone(), self.schema(ty)))
                .collect(),
        );
        Ok(self.record_with_shape(source_byte, fields, allocation, shape))
    }

    fn record_with_shape(
        &mut self,
        source_byte: String,
        fields: Vec<(String, Type)>,
        allocation: bool,
        shape: usize,
    ) -> usize {
        let id = self.records.len();
        self.records.push(Record {
            source_byte,
            fields,
            shape,
            group: id,
            allocation,
            escapes: false,
            materialized: false,
            scalar_replaced: false,
        });
        id
    }

    pub fn annotation(&mut self, node: P<Node>) -> Result<Type> {
        let schema = self.parse_schema(node)?;
        self.instantiate(&schema, &node.pos().to_string(), &mut BTreeMap::new())
    }

    pub fn class_type(&mut self, name: &str) -> Result<Type> {
        let schema = self.named_schema(name)?;
        self.instantiate(&schema, name, &mut BTreeMap::new())
    }

    fn named_schema(&mut self, name: &str) -> Result<Schema> {
        if let Some(schema) = self.schemas.get(name) {
            return Ok(schema.clone());
        }
        ensure!(
            self.resolving.insert(name.into()),
            "recursive record types unsupported"
        );
        let schema = if let Some(&node) = self.classes.get(name) {
            let mut fields = Vec::new();
            for &member in node.as_class_declaration().members().get().nodes() {
                if member.kind() != Kind::PropertyDeclaration {
                    continue;
                }
                let field = member.as_property_declaration();
                let ty = self.parse_schema(
                    field
                        .type_()
                        .context("class field requires an explicit type")?,
                )?;
                ensure!(
                    !matches!(ty, Schema::Array(..) | Schema::Void),
                    "arrays in class fields unsupported"
                );
                fields.push((field.name().text().into(), ty));
            }
            let id = self.shapes.len();
            self.shapes.push(Shape {
                fields,
                class: Some(name.into()),
            });
            Schema::Record(id)
        } else {
            let body = *self
                .aliases
                .get(name)
                .context("unknown type alias or class")?;
            self.parse_schema(body)?
        };
        self.resolving.remove(name);
        self.schemas.insert(name.into(), schema.clone());
        Ok(schema)
    }

    pub fn buffer(&mut self, length: Option<u32>) -> usize {
        let id = self.buffers.len();
        self.buffers.push(Buffer {
            length,
            min_length: length,
            max_length: length,
            group: id,
        });
        id
    }

    fn parse_schema(&mut self, node: P<Node>) -> Result<Schema> {
        Ok(match node.kind() {
            Kind::VoidKeyword => Schema::Void,
            Kind::LiteralType => {
                ensure!(
                    node.as_literal_type_node().literal().kind() == Kind::NullKeyword,
                    "only null literal types supported"
                );
                Schema::Null
            }
            Kind::ParenthesizedType => {
                self.parse_schema(node.as_parenthesized_type_node().type_())?
            }
            Kind::UnionType => {
                let mut value = None;
                let mut null = false;
                for &member in node.as_union_type_node().types().get().nodes() {
                    match self.parse_schema(member)? {
                        Schema::Null => null = true,
                        schema => {
                            ensure!(
                                value.is_none(),
                                "only T | null unions supported; undefined unions unsupported"
                            );
                            value = Some(schema);
                        }
                    }
                }
                let value = value.context("nullable union requires a value type")?;
                ensure!(
                    null && !matches!(
                        value,
                        Schema::Void | Schema::Array(..) | Schema::Nullable(_)
                    ),
                    "only nullable scalar/reference values supported"
                );
                Schema::Nullable(Box::new(value))
            }
            Kind::NumberKeyword => Schema::Number,
            Kind::StringKeyword => Schema::String,
            Kind::TypeReference => {
                let reference = node.as_type_reference_node();
                ensure!(
                    reference.type_arguments().is_none()
                        && reference.type_name().kind() == Kind::Identifier,
                    "only nongeneric local type aliases supported"
                );
                let name = reference.type_name().text();
                if name == "Float64Array" {
                    return Ok(Schema::Buffer);
                }
                self.named_schema(name)?
            }
            Kind::TypeLiteral => {
                let mut fields = Vec::new();
                let mut names = BTreeSet::new();
                for &member in node.as_type_literal_node().members().get().nodes() {
                    ensure!(
                        member.kind() == Kind::PropertySignature,
                        "record types require plain fields"
                    );
                    let field = member.as_property_signature_declaration();
                    ensure!(
                        field.name().kind() == Kind::Identifier
                            && field.postfix_token().is_none()
                            && field.initializer().is_none(),
                        "optional/computed record fields unsupported"
                    );
                    ensure!(
                        field.modifiers().is_none_or(|m| m
                            .get()
                            .nodes()
                            .iter()
                            .all(|m| m.kind() == Kind::ReadonlyKeyword)),
                        "only readonly field modifiers supported"
                    );
                    let name = field.name().text();
                    ensure!(
                        name != "__proto__" && names.insert(name),
                        "duplicate/prototype fields unsupported"
                    );
                    let ty =
                        self.parse_schema(field.type_().context("record field requires a type")?)?;
                    ensure!(
                        !matches!(ty, Schema::Array(..) | Schema::Void),
                        "arrays in record fields unsupported"
                    );
                    fields.push((name.into(), ty));
                }
                Schema::Record(self.intern(fields))
            }
            Kind::ArrayType => {
                let element = self.parse_schema(node.as_array_type_node().element_type())?;
                ensure!(
                    !matches!(element, Schema::Array(..) | Schema::Buffer | Schema::Void),
                    "nested collections unsupported"
                );
                Schema::Array(Box::new(element), false)
            }
            Kind::TypeOperator => {
                let op = node.as_type_operator_node();
                ensure!(
                    op.operator() == Kind::ReadonlyKeyword,
                    "only readonly array type operators supported"
                );
                let Schema::Array(element, _) = self.parse_schema(op.type_())? else {
                    bail!("readonly requires an array");
                };
                Schema::Array(element, true)
            }
            _ => bail!(
                "unsupported type annotation {:?}; assertions and any are not escape hatches",
                node.kind()
            ),
        })
    }

    fn instantiate(
        &mut self,
        schema: &Schema,
        location: &str,
        memo: &mut BTreeMap<usize, usize>,
    ) -> Result<Type> {
        Ok(match schema {
            Schema::Void => Type::Void,
            Schema::Null => Type::Null,
            Schema::Nullable(inner) => {
                let ty = self.instantiate(inner, location, memo)?;
                self.connect(&ty, &ty, true)?;
                Type::Nullable(Box::new(ty))
            }
            Schema::Number => Type::Number,
            Schema::String => Type::String,
            Schema::Buffer => Type::Buffer(self.buffer(None)),
            Schema::Record(shape) => {
                if let Some(id) = memo.get(shape) {
                    return Ok(Type::Record(*id));
                }
                let mut fields = Vec::new();
                for (name, field) in self.shapes[*shape].fields.clone() {
                    fields.push((name, self.instantiate(&field, location, memo)?));
                }
                let id = self.record_with_shape(location.into(), fields, false, *shape);
                memo.insert(*shape, id);
                Type::Record(id)
            }
            Schema::Array(element, readonly) => {
                let element = self.instantiate(element, location, memo)?;
                self.connect(&element, &element, true)?;
                let id = self.arrays.len();
                self.arrays.push(Array { element, group: id });
                Type::Array {
                    id,
                    readonly: *readonly,
                }
            }
        })
    }

    pub fn connect(&mut self, expected: &Type, actual: &Type, materialize: bool) -> Result<()> {
        self.connect_inner(expected, actual, materialize, &mut BTreeSet::new())
    }

    fn connect_inner(
        &mut self,
        expected: &Type,
        actual: &Type,
        materialize: bool,
        seen: &mut BTreeSet<(usize, usize)>,
    ) -> Result<()> {
        match (expected, actual) {
            (Type::Null, Type::Null) => {}
            (Type::Nullable(inner), Type::Null) => self.connect_inner(inner, inner, true, seen)?,
            (Type::Nullable(expected), Type::Nullable(actual)) => {
                self.connect_inner(expected, actual, materialize, seen)?
            }
            (Type::Nullable(inner), actual) => {
                self.connect_inner(inner, actual, materialize, seen)?
            }
            (Type::Void, Type::Void)
            | (Type::Number, Type::Number)
            | (Type::String, Type::String) => {}
            (Type::Buffer(a), Type::Buffer(b)) => {
                self.buffer_edges.insert((*a, *b));
            }
            (Type::Record(a), Type::Record(b)) => {
                ensure!(
                    self.records[*a].shape == self.records[*b].shape,
                    "record shapes must match exactly; structural width subtyping unsupported"
                );
                if materialize {
                    self.material_roots.extend([*a, *b]);
                }
                if !seen.insert((*a, *b)) {
                    return Ok(());
                }
                self.record_edges.insert((*a, *b));
                for (name, ty) in self.records[*a].fields.clone() {
                    let other = self.records[*b]
                        .fields
                        .iter()
                        .find(|(n, _)| n == &name)
                        .unwrap()
                        .1
                        .clone();
                    self.connect_inner(&ty, &other, materialize, seen)?;
                }
            }
            (
                Type::Array {
                    id: a,
                    readonly: ro_a,
                },
                Type::Array {
                    id: b,
                    readonly: ro_b,
                },
            ) => {
                ensure!(
                    *ro_a || !*ro_b,
                    "readonly collection cannot become writable"
                );
                self.array_edges.insert((*a, *b));
                self.connect_inner(
                    &self.arrays[*a].element.clone(),
                    &self.arrays[*b].element.clone(),
                    true,
                    seen,
                )?;
            }
            _ => bail!("type/provenance mismatch: expected {expected:?}, got {actual:?}"),
        }
        Ok(())
    }

    pub fn finish(&mut self) {
        let groups = groups_fn(self.records.len(), &self.record_edges);
        for (id, record) in self.records.iter_mut().enumerate() {
            record.group = groups[id];
        }
        let array_groups = groups_fn(self.arrays.len(), &self.array_edges);
        for (id, array) in self.arrays.iter_mut().enumerate() {
            array.group = array_groups[id];
        }
        let buffer_groups = groups_fn(self.buffers.len(), &self.buffer_edges);
        let mut lengths = vec![(None::<u32>, None::<u32>); self.buffers.len()];
        for (id, buffer) in self.buffers.iter().enumerate() {
            if let Some(n) = buffer.length {
                let (min, max) = &mut lengths[buffer_groups[id]];
                *min = Some(min.map_or(n, |old| old.min(n)));
                *max = Some(max.map_or(n, |old| old.max(n)));
            }
        }
        for (id, buffer) in self.buffers.iter_mut().enumerate() {
            buffer.group = buffer_groups[id];
            (buffer.min_length, buffer.max_length) = lengths[buffer.group];
        }
        let mut members = vec![Vec::new(); self.records.len()];
        for (id, &group) in groups.iter().enumerate() {
            members[group].push(id);
        }
        let propagate = |roots: &BTreeSet<usize>| {
            let mut marked = vec![false; self.records.len()];
            let mut pending: Vec<_> = roots.iter().map(|id| groups[*id]).collect();
            while let Some(group) = pending.pop() {
                if marked[group] {
                    continue;
                }
                marked[group] = true;
                for &id in &members[group] {
                    for (_, ty) in &self.records[id].fields {
                        if let Some(child) = ty.record_id() {
                            pending.push(groups[child]);
                        }
                    }
                }
            }
            marked
        };
        let generic = propagate(&self.generic_roots);
        let material = propagate(&self.material_roots);
        for record in &mut self.records {
            record.escapes = generic[record.group];
            record.materialized = material[record.group] || record.escapes;
        }
    }
}

fn groups_fn(count: usize, edges: &BTreeSet<(usize, usize)>) -> Vec<usize> {
    let mut parents: Vec<_> = (0..count).collect();
    fn root(parents: &[usize], mut id: usize) -> usize {
        while parents[id] != id {
            id = parents[id];
        }
        id
    }
    for &(a, b) in edges {
        let a = root(&parents, a);
        let b = root(&parents, b);
        parents[a.max(b)] = a.min(b);
    }
    (0..count).map(|id| root(&parents, id)).collect()
}
