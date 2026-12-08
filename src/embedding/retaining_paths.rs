//! Read a collector path through the exact shared runtime's Wasm name section.
//! Everything here is built on request and operates on storage, not JS methods.
use super::Host;
use anyhow::{Context, Result, ensure};
use std::collections::HashMap;
use wasmtime::offscript::{PathEdge, PathNode, instance_number};
use wasmtime::{AnyRef, AsContext, Instance, Memory, Module, RootScope, Rooted, Store, Val};

type Value = Rooted<AnyRef>;
const TEXT_LIMIT: usize = 96;

/// Optional labels supplied at capture time. Root labels identify the actual
/// Wasmtime registration, even when several handles refer to one JS object.
#[derive(Default)]
pub struct RetainingPathLabels<'a> {
    /// Borrow the original Rooted or OwnedRooted registration.
    pub roots: &'a [(&'a AnyRef, &'a str)],
    /// URL or loader key for a currently linked instance in this Store.
    pub instances: &'a [(Instance, &'a str)],
    /// Optional compiler names for private globals of independently linked
    /// units, indexed as in Store::gc_retaining_paths. The runtime's own
    /// names come from runtime_wasm.
    pub unit_globals: &'a [(Module, Vec<String>)],
}

// Wasmtime canonicalizes structurally identical declarations. A typed
// incoming field tells us which spelling was intended (Property.value and
// RegexBuilder.data, for example, have the same physical representation).
#[derive(Default)]
struct Declaration {
    name: String,
    fields: HashMap<u32, String>,
    children: Vec<Option<u32>>,
}
struct Names {
    declarations: Vec<Declaration>,
    aliases: HashMap<u32, Vec<u32>>,
    local: HashMap<u32, u32>,
    globals: HashMap<u32, String>,
    global_types: Vec<Option<u32>>,
}
fn ref_index(ty: wasmparser::ValType) -> Option<u32> {
    ty.as_reference_type()?.type_index()?.as_module_index()
}
impl Names {
    fn read(module: &Module, wasm: &[u8]) -> Result<Self> {
        use wasmparser::{
            CompositeInnerType, ExternalKind, KnownCustom, Name, Parser, Payload, TypeRef,
        };
        let local: HashMap<_, _> = wasmtime::offscript::module_type_ids(module).collect();
        let mut declarations = Vec::<Declaration>::new();
        let mut globals = HashMap::new();
        let mut global_types = Vec::new();
        for section in Parser::new(0).parse_all(wasm) {
            match section? {
                Payload::TypeSection(groups) => {
                    for group in groups {
                        for ty in group?.into_types() {
                            let children = match ty.composite_type.inner {
                                CompositeInnerType::Struct(s) => s
                                    .fields
                                    .iter()
                                    .map(|f| ref_index(f.element_type.unpack()))
                                    .collect(),
                                CompositeInnerType::Array(a) => {
                                    vec![ref_index(a.0.element_type.unpack())]
                                }
                                _ => Vec::new(),
                            };
                            declarations.push(Declaration {
                                children,
                                ..Default::default()
                            });
                        }
                    }
                }
                Payload::ImportSection(imports) => {
                    for import in imports.into_imports() {
                        if let TypeRef::Global(g) = import?.ty {
                            global_types.push(ref_index(g.content_type));
                        }
                    }
                }
                Payload::GlobalSection(items) => {
                    for g in items {
                        global_types.push(ref_index(g?.ty.content_type));
                    }
                }
                Payload::ExportSection(exports) => {
                    for export in exports {
                        let e = export?;
                        if e.kind == ExternalKind::Global {
                            globals.insert(
                                e.index,
                                e.name.strip_prefix("global/").unwrap_or(e.name).to_owned(),
                            );
                        }
                    }
                }
                Payload::CustomSection(section) => {
                    if let KnownCustom::Name(section) = section.as_known() {
                        for group in section {
                            match group? {
                                Name::Type(map) => {
                                    for item in map {
                                        let item = item?;
                                        if let Some(ty) = declarations.get_mut(item.index as usize)
                                        {
                                            ty.name = item.name.to_owned();
                                        }
                                    }
                                }
                                Name::Field(map) => {
                                    for item in map {
                                        let item = item?;
                                        if let Some(ty) = declarations.get_mut(item.index as usize)
                                        {
                                            for field in item.names {
                                                let f = field?;
                                                ty.fields.insert(f.index, f.name.to_owned());
                                            }
                                        }
                                    }
                                }
                                Name::Global(map) => {
                                    for item in map {
                                        let item = item?;
                                        globals.insert(item.index, item.name.to_owned());
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        let mut aliases = HashMap::<u32, Vec<u32>>::new();
        for (i, d) in declarations.iter().enumerate() {
            if !d.name.is_empty()
                && let Some(&id) = local.get(&(i as u32))
            {
                aliases.entry(id).or_default().push(i as u32);
            }
        }
        ensure!(
            declarations.len() == local.len(),
            "runtime Wasm type count differs from installed module"
        );
        ensure!(
            declarations.iter().any(|d| d.name == "Realm"),
            "supply the shared runtime Wasm with its compiler name section"
        );
        Ok(Self {
            declarations,
            aliases,
            local,
            globals,
            global_types,
        })
    }
    fn decl(&self, i: u32) -> &Declaration {
        &self.declarations[i as usize]
    }
    fn candidates(&self, id: Option<u32>) -> impl Iterator<Item = u32> + '_ {
        id.and_then(|id| self.aliases.get(&id))
            .into_iter()
            .flatten()
            .copied()
    }
    fn is(&self, id: Option<u32>, name: &str) -> bool {
        self.candidates(id).any(|i| self.decl(i).name == name)
    }
    fn preferred(&self, id: Option<u32>, hint: Option<u32>) -> Option<u32> {
        if let Some(i) = hint.filter(|i| {
            id.is_some()
                && self.local.get(i).copied() == id
                && self
                    .declarations
                    .get(*i as usize)
                    .is_some_and(|d| !d.name.is_empty())
        }) {
            return Some(i);
        }
        let mut candidates = self.candidates(id);
        let first = candidates.next()?;
        if candidates.next().is_none() {
            return Some(first);
        }
        // The object is its own property map. A general anyref array is
        // only more specific when a declaration on the path says so.
        self.candidates(id)
            .find(|i| matches!(self.decl(*i).name.as_str(), "Object" | "AnyrefArray"))
    }
    fn display(&self, id: Option<u32>, which: Option<u32>) -> String {
        if let Some(i) = which {
            return bounded(&self.decl(i).name);
        }
        let names = self
            .candidates(id)
            .map(|i| self.decl(i).name.as_str())
            .collect::<Vec<_>>();
        if !names.is_empty() {
            return bounded(&names.join("/"));
        }
        id.map_or_else(|| "collector object".into(), |id| format!("type {id}"))
    }
    fn field(&self, id: Option<u32>, which: Option<u32>, i: u32) -> String {
        if let Some(f) = which.and_then(|d| self.decl(d).fields.get(&i)) {
            return bounded(f);
        }
        let mut names = self
            .candidates(id)
            .filter_map(|d| self.decl(d).fields.get(&i).map(String::as_str))
            .collect::<Vec<_>>();
        names.sort_unstable();
        names.dedup();
        if names.is_empty() {
            format!("field[{i}]")
        } else {
            bounded(&names.join("/"))
        }
    }
}
// Escape controls, quotes and backslashes; keep truncation at a character boundary.
fn bounded(s: &str) -> String {
    let mut chars = s.chars();
    let mut out: String = chars
        .by_ref()
        .take(TEXT_LIMIT)
        .flat_map(char::escape_debug)
        .collect();
    if chars.next().is_some() {
        out.push('…');
    }
    out
}

struct Reader<'a, 's, T: Host> {
    store: &'a mut RootScope<&'s mut Store<T>>,
    module: Module,
    memory: Memory,
    generations: Option<Value>,
    global_this: Option<Value>,
    current_realm: Option<i32>,
    names: Names,
    offsets: HashMap<i32, usize>,
}
impl<T: Host> Reader<'_, '_, T> {
    fn ty(&self, v: Value) -> Option<u32> {
        let ty = v.ty(&*self.store).ok()?;
        let local = self.module.offscript_reference_index(&ty)?;
        self.names.local.get(&local).copied()
    }
    fn field(&mut self, v: Value, i: u32) -> Option<Val> {
        let s = v.as_struct(&*self.store).ok()??;
        s.ty(&*self.store).ok()?.field(i as usize)?;
        s.field(&mut *self.store, i as usize).ok()
    }
    fn child(&mut self, v: Value, i: u32) -> Option<Value> {
        self.field(v, i)?.anyref()?.copied()
    }
    fn int(&mut self, v: Value, i: u32) -> Option<i32> {
        self.field(v, i)?.i32()
    }
    fn elem(&mut self, v: Value, i: u32) -> Option<Val> {
        let a = v.as_array(&*self.store).ok()??;
        if i >= a.len(&*self.store).ok()? {
            return None;
        }
        a.get(&mut *self.store, i).ok()
    }
    fn index(&mut self, v: Value, i: u32) -> Option<Value> {
        self.elem(v, i)?.anyref()?.copied()
    }

    fn memory_text(&self, at: usize, len: usize) -> Option<String> {
        let data = self.memory.data(&*self.store);
        let bytes = data.get(at..at.checked_add(len.checked_mul(2)?)?)?;
        Some(text_units(
            bytes
                .chunks_exact(2)
                .take(TEXT_LIMIT)
                .map(|v| u16::from_le_bytes([v[0], v[1]])),
            len,
        ))
    }

    fn string(&mut self, v: Value) -> Option<String> {
        let ty = self.ty(v);
        if self.names.is(ty, "StaticString") {
            let offset = self.int(v, 0)? as u32 as usize;
            let len = usize::try_from(self.int(v, 1)?).ok()?;
            return self.memory_text(offset, len);
        }
        if !self.names.is(ty, "String") {
            return None;
        }
        let len = usize::try_from(self.int(v, 2)?).ok()?;
        let mut units = Vec::new();
        // Ropes are read without flattening. Bound work on unusual or damaged
        // trees independently of the printable prefix size.
        let mut todo = vec![v];
        let mut visits = 0;
        while let Some(part) = todo.pop() {
            visits += 1;
            if units.len() >= TEXT_LIMIT || visits > 4 * TEXT_LIMIT {
                break;
            }
            if self.names.is(self.ty(part), "StaticString") {
                let at = self.int(part, 0)? as u32 as usize;
                let count = usize::try_from(self.int(part, 1)?)
                    .ok()?
                    .min(TEXT_LIMIT - units.len());
                for bytes in self
                    .memory
                    .data(&*self.store)
                    .get(at..at.checked_add(count * 2)?)?
                    .chunks_exact(2)
                {
                    units.push(u16::from_le_bytes([bytes[0], bytes[1]]));
                }
                continue;
            }
            if !self.names.is(self.ty(part), "String") {
                return None;
            }
            let data = self.child(part, 0)?;
            if self.names.is(self.ty(data), "StringRope") {
                todo.push(self.child(data, 1)?);
                todo.push(self.child(data, 0)?);
            } else {
                let start = self.int(part, 1)? as u32 & 0x1fff_ffff;
                let n = usize::try_from(self.int(part, 2)?)
                    .ok()?
                    .min(TEXT_LIMIT - units.len());
                for i in 0..n {
                    units.push(self.elem(data, start.checked_add(i as u32)?)?.i32()? as u16);
                }
            }
        }
        Some(text_units(units.into_iter(), len))
    }

    fn key(&mut self, map: Option<Value>, key: i32) -> Option<String> {
        if key >= 0 {
            return self.memory_text(key as usize, *self.offsets.get(&key)?);
        }
        let cold = self.child(map?, 3)?;
        if !self.names.is(self.ty(cold), "Interner") {
            return None;
        }
        let entries = self.child(cold, 0)?;
        let size = u32::try_from(self.int(cold, 1)?).ok()?;
        for i in 0..size {
            let entry = self.index(entries, i)?;
            if self.int(entry, 1) == Some(key) {
                let value = self.child(entry, 0)?;
                return self.string(value);
            }
        }
        None
    }

    fn property(&mut self, map: Value, field: u32, slot: u32) -> Option<String> {
        let size = u32::try_from(self.int(map, 2)?).ok()?;
        if slot >= size {
            return None;
        }
        let key = self.property_key(map, field, slot)?;
        Some(
            self.key(Some(map), key)
                .map(|s| {
                    if s.parse::<u32>()
                        .ok()
                        .is_some_and(|n| n != u32::MAX && n.to_string() == s)
                    {
                        format!("property [{s}]")
                    } else {
                        format!("property [\"{s}\"]")
                    }
                })
                .unwrap_or_else(|| format!("property key {key}")),
        )
    }
    fn property_key(&mut self, map: Value, field: u32, slot: u32) -> Option<i32> {
        match field {
            6 => {
                let shape = self.child(map, 5)?;
                let keys = self.child(shape, 2)?;
                self.elem(keys, slot)?.i32()
            }
            1 => {
                let entries = self.child(map, 1)?;
                let prop = self.index(entries, slot)?;
                self.int(prop, 2)
            }
            _ => None,
        }
    }
    fn function_name(&mut self, properties: Value) -> Option<String> {
        // fs_named_builtin keeps a stable name offset until first reflection.
        // Read the offset without materializing the function's properties.
        if let Some(offset) = properties.as_i31(&*self.store).ok()? {
            return self.key(None, offset.get_u32() as i32);
        }
        if let Some(s) = self.string(properties) {
            return Some(s);
        }
        if !self.names.is(self.ty(properties), "PropertyMap") {
            return None;
        }
        let compact = self.child(properties, 5).is_some();
        let field = if compact { 6 } else { 1 };
        let entries = self.child(properties, field)?;
        let size = u32::try_from(self.int(properties, 2)?).ok()?;
        for i in 0..size {
            let key = self.property_key(properties, field, i)?;
            if self.key(Some(properties), key).as_deref() != Some("name") {
                continue;
            }
            let entry = self.index(entries, i)?;
            let value = if compact {
                entry
            } else {
                self.child(entry, 0)?
            };
            return self.string(value);
        }
        None
    }
    fn symbol(&mut self, entry: Value) -> Option<String> {
        let symbol = self.child(entry, 0)?;
        let id = self.int(symbol, 0)?;
        let description = self.child(symbol, 1).and_then(|s| self.string(s));
        Some(description.map_or_else(
            || format!("Symbol() #{id}"),
            |s| format!("Symbol(\"{s}\") #{id}"),
        ))
    }
    fn scope_realm(&mut self, mut scope: Value) -> Option<i32> {
        // Same sentinel as fs_function_own_realm. A deeply nested chain can
        // omit this annotation without truncating the collector's path.
        for _ in 0..256 {
            if let Some(parent) = self.child(scope, 0) {
                scope = parent;
                continue;
            }
            if self.int(scope, 2)? != 0 {
                return None;
            }
            let entries = self.child(scope, 1)?;
            let array = entries.as_array(&*self.store).ok()??;
            if array.len(&*self.store).ok()? != 1 {
                return None;
            }
            let realm = self.index(entries, 0)?;
            if self.names.is(self.ty(realm), "Realm") {
                return self.int(realm, 0);
            }
            return None;
        }
        None
    }
    fn realm(&mut self, node: &PathNode) -> Option<i32> {
        let v = node.value?;
        if self.names.is(node.ty, "GlobalThis")
            && self
                .global_this
                .is_some_and(|g| Rooted::ref_eq(&*self.store, &v, &g).unwrap_or(false))
        {
            self.current_realm
        } else if self.names.is(node.ty, "Realm") {
            self.int(v, 0)
        } else if self.names.is(node.ty, "Function") {
            self.int(v, 7).map(|n| n & !255)
        } else if self.names.is(node.ty, "Scope") {
            self.scope_realm(v)
        } else {
            None
        }
    }
    fn i31(&mut self, array: Value, index: u32) -> Option<u32> {
        Some(
            self.index(array, index)?
                .as_i31(&*self.store)
                .ok()??
                .get_u32(),
        )
    }
    fn weak_entry(&mut self, array: Value, index: u32) -> Option<String> {
        let packed = self.names.declarations.iter().any(|d| d.name == "WeakTable" && d.children.len() == 3);
        let (slot, generation, role) = if packed {
            let owner = self.index(array, index & !1)?;
            (self.int(owner, 0)? as u32, self.int(owner, 1)? as u32, ["collection","value"][(index % 2) as usize])
        } else {
            let base = index / 3 * 3;
            (self.i31(array, base)?, self.i31(array, base+1)?, ["slot","generation","value"][(index % 3) as usize])
        };
        let current = self.generations.and_then(|g| self.elem(g, slot)?.i32());
        let pending = self
            .store
            .as_context()
            .data()
            .offscript()
            .weak
            .get()
            .is_some_and(|w| w.diagnostic_dead_slot(slot));
        let state = match current {
            Some(n) if n as u32 != generation => format!("stale, current generation {n}"),
            _ if pending => "collection death queued".into(),
            Some(_) => "current generation".into(),
            None => "generation unavailable".into(),
        };
        Some(format!(
            "weak collection slot {slot}, generation {generation}, {state}, {}",
            role
        ))
    }
    fn function(&mut self, f: Value) -> String {
        let strict = self.int(f, 7).unwrap_or(0);
        let mut details = format!("realm {}", strict & !255);
        let mut name = self.child(f, 4).and_then(|v| self.function_name(v));
        if strict & 16 != 0 {
            if let Some((identity, start)) = self.int(f, 8).and_then(|p| {
                crate::stack_traces::read_descriptor(self.memory.data(&*self.store), p as u32)
            }) {
                let location = crate::script_sources::locate(identity, start);
                if name.is_none() {
                    name = location.function.map(|s| bounded(&s));
                }
                let source = crate::script_sources::registered_name(identity)
                    .map(|s| bounded(&s))
                    .unwrap_or_else(|| format!("source {:016x}/{}", identity.0, identity.1));
                details.push_str(&format!(", {source}"));
                if let Some((line, column)) = location.position {
                    details.push_str(&format!(":{line}:{column}"));
                } else {
                    details.push_str(&format!(" UTF-16 offset {start}"));
                }
            }
        }
        format!(
            "Function {} ({details})",
            name.unwrap_or_else(|| "<unnamed>".into())
        )
    }
    fn node(&mut self, node: &PathNode, which: Option<u32>, realm: Option<i32>) -> String {
        if let Some(v) = node.value {
            if self.names.is(node.ty, "Function") {
                return self.function(v);
            }
            if self.names.is(node.ty, "GlobalThis")
                && let Some(tag) = realm
            {
                return format!("globalThis (realm {tag})");
            }
            if self.names.is(node.ty, "Scope")
                && let Some(tag) = realm
            {
                return format!("Scope (realm {tag})");
            }
            if self.names.is(node.ty, "WeakCollection") {
                if let (Some(slot), Some(generation), Some(kind)) =
                    (self.int(v, 0), self.int(v, 1), self.int(v, 2))
                {
                    let kind = match kind {
                        0 => "engine weak table".to_owned(),
                        3 => "WeakMap".to_owned(),
                        4 => "WeakSet".to_owned(),
                        other => format!("kind {other}"),
                    };
                    return format!("WeakCollection ({kind} slot {slot}, generation {generation})");
                }
            }
            if self.names.is(node.ty, "Realm") {
                let tag = self.int(v, 0).unwrap_or_default();
                let key = self.field(v, 2).and_then(|v| v.i64()).unwrap_or_default() as u64;
                return format!("Realm (realm {tag}, host ID {key})");
            }
        }
        self.names.display(node.ty, which)
    }
    fn element(&mut self, path: &[PathNode], i: usize, slot: u32) -> String {
        let fallback = format!("[{slot}]");
        let Some(array) = i.checked_sub(1).and_then(|i| path.get(i)) else {
            return fallback;
        };
        if let PathEdge::Root(label, ..) = &array.edge
            && label.contains(".global/fs_jobs[")
        {
            return format!(
                "{fallback} (job ring entry {}, {})",
                slot / 5,
                ["tag", "argument A", "argument B", "argument C", "owner"][(slot % 5) as usize]
            );
        }
        let Some(owner) = i.checked_sub(2).and_then(|i| path.get(i)) else {
            return fallback;
        };
        let Some(value) = owner.value else {
            return fallback;
        };
        let PathEdge::Field(field) = array.edge else {
            return fallback;
        };
        let extra = if self.names.is(owner.ty, "PropertyMap") || self.names.is(owner.ty, "Object") {
            self.property(value, field, slot)
        } else if self.names.is(owner.ty, "Scope") && field == 1 {
            // Only the first size pairs use binding metadata. Other scopes
            // (including the realm sentinel and builtin captures) use raw slots.
            let size = self.int(value, 2).unwrap_or(0);
            let name = (slot % 2 == 1 && i64::from(slot / 2) < i64::from(size))
                .then(|| {
                    let meta = self.index(array.value?, slot - 1)?;
                    let key = if let Some(v) = meta.as_i31(&*self.store).ok()? {
                        (v.get_u32() >> 5) as i32
                    } else if self.names.is(self.ty(meta), "BindingMetadata") {
                        self.int(meta, 1)?
                    } else {
                        return None;
                    };
                    self.key(None, key)
                })
                .flatten();
            Some(
                name.map(|s| format!("binding \"{s}\""))
                    .unwrap_or_else(|| format!("scope slot {slot}")),
            )
        } else if self.names.is(owner.ty, "Array") && field == 0 {
            Some(format!("array index {slot}"))
        } else if self.names.is(owner.ty, "WeakTable") && field == 0 {
            array.value.and_then(|v| self.weak_entry(v, slot))
        } else if self.names.is(owner.ty, "CollectionTable") && field == 0 {
            let set = self.int(value, 4).unwrap_or(0) & 1 != 0;
            Some(if set {
                format!("Set entry {slot}")
            } else {
                let role = if slot % 2 == 0 { "key" } else { "value" };
                let key = array
                    .value
                    .and_then(|a| self.index(a, slot & !1))
                    .and_then(|v| self.string(v))
                    .map(|text| format!(" (key \"{text}\")"))
                    .unwrap_or_default();
                format!("Map entry {} {role}{key}", slot / 2)
            })
        } else {
            None
        };
        extra
            .map(|e| format!("{fallback} ({e})"))
            .unwrap_or(fallback)
    }
}
fn text_units(units: impl Iterator<Item = u16>, total: usize) -> String {
    use std::fmt::Write;
    let units: Vec<_> = units.take(TEXT_LIMIT).collect();
    let mut s = String::new();
    for ch in char::decode_utf16(units.iter().copied()) {
        match ch {
            Ok(ch) => s.extend(ch.escape_debug()),
            Err(unpaired) => {
                let _ = write!(s, "\\u{:04x}", unpaired.unpaired_surrogate());
            }
        }
    }
    if units.len() < total {
        s.push('…');
    }
    s
}

/// Shortest collector paths to each object of an engine-local type. Supply
/// the original Wasm of this runtime, including its compiler name section.
/// No guest code, accessors or collection run. The snapshot is synchronous.
pub fn named_retaining_paths<T: Host>(
    store: &mut Store<T>,
    runtime: Instance,
    runtime_wasm: &[u8],
    type_name: &str,
    labels: &RetainingPathLabels<'_>,
) -> Result<Vec<String>> {
    let module = runtime.module(&*store).clone();
    let names = Names::read(&module, runtime_wasm)?;
    let target = names
        .declarations
        .iter()
        .position(|d| d.name == type_name)
        .and_then(|i| names.local.get(&(i as u32)).copied())
        .with_context(|| format!("unknown shared runtime type {}", bounded(type_name)))?;
    let state = store.data().offscript();
    if let Some(linker) = &state.dynamic {
        ensure!(
            linker.runtime() == runtime,
            "runtime does not match installed linker"
        );
    }
    let mut hosts = HashMap::new();
    let mut engine_root = |v: &AnyRef, name: String| {
        hosts.insert(v.offscript_root_id(), name);
    };
    if let Some(fetch) = state.native.as_ref().and_then(|n| n.fetch.as_ref()) {
        fetch.diagnostic_roots(&mut engine_root);
    }
    if let Some(wasm) = state.web_assembly() {
        wasm.diagnostic_roots(&mut engine_root);
    }
    if let Some(node) = state.node_state() {
        node.io.diagnostic_roots(&mut engine_root);
    }
    for (v, name) in labels.roots {
        hosts
            .entry(v.offscript_root_id())
            .or_insert_with(|| format!("embedder \"{}\"", bounded(name)));
    }
    let memory = runtime
        .get_memory(&mut *store, "memory")
        .context("missing runtime memory")?;
    let mut scope = RootScope::new(store);
    let paths = wasmtime::offscript::gc_path_nodes(&mut scope, target, labels.unit_globals)
        .map_err(|e| anyhow::anyhow!("{e:#}"))?;
    let mut offsets = HashMap::new();
    for global in ["global/data_offsets_offset", "global/fs_unit_names"] {
        let Some(table) = runtime
            .get_global(&mut scope, global)
            .and_then(|g| g.get(&mut scope).i32())
            .filter(|n| *n > 0)
        else {
            continue;
        };
        let data = memory.data(&scope);
        let Some(data) = data.get(table as u32 as usize..) else {
            continue;
        };
        if let Some((word, tail)) = data.split_first_chunk::<4>() {
            for row in tail
                .chunks_exact(8)
                .take(u32::from_le_bytes(*word) as usize)
            {
                offsets.insert(
                    i32::from_le_bytes(row[..4].try_into()?),
                    u32::from_le_bytes(row[4..].try_into()?) as usize,
                );
            }
        }
    }
    // Fetch GC reference globals only AFTER the root snapshot; reading one
    // introduces a diagnostic host root in this temporary scope.
    let generations = runtime
        .get_global(&mut scope, "global/fs_weak_generations")
        .and_then(|g| g.get(&mut scope).anyref()?.copied());
    let current_realm = runtime
        .get_global(&mut scope, "global/fs_realm_tag")
        .and_then(|g| g.get(&mut scope).i32());
    let global_this = runtime
        .get_global(&mut scope, "global/global_this")
        .and_then(|g| g.get(&mut scope).anyref()?.copied());
    let mut r = Reader {
        store: &mut scope,
        module,
        memory,
        names,
        offsets,
        generations,
        global_this,
        current_realm,
    };
    let mut reports = Vec::new();
    let mut instance_names = HashMap::new();
    for path in paths {
        let mut parts = Vec::new();
        let mut previous = None::<u32>;
        let mut last_realm = None;
        for (i, node) in path.iter().enumerate() {
            let hint = match node.edge {
                PathEdge::Root(_, Some((id, g)), _) if id == instance_number(runtime) => {
                    r.names.global_types.get(g as usize).copied().flatten()
                }
                PathEdge::Field(f) => previous
                    .and_then(|p| r.names.decl(p).children.get(f as usize).copied().flatten()),
                PathEdge::Element(_) => {
                    previous.and_then(|p| r.names.decl(p).children.first().copied().flatten())
                }
                _ => None,
            };
            let which = r.names.preferred(node.ty, hint);
            let edge = match &node.edge {
                PathEdge::Root(label, Some((instance, global)), _) => {
                    let owner = instance_names.entry(*instance).or_insert_with(|| {
                        if *instance == instance_number(runtime) {
                            return "shared runtime".into();
                        }
                        crate::dynamic::diagnostic_instance(
                            r.store.as_context(),
                            *instance,
                            |identity| {
                                crate::script_sources::registered_name(identity)
                                    .map(|s| bounded(&s))
                                    .unwrap_or_else(|| {
                                        format!("source {:016x}/{}", identity.0, identity.1)
                                    })
                            },
                        )
                        .unwrap_or_else(|| "native instance".into())
                    });
                    let supplied = labels
                        .instances
                        .iter()
                        .find(|(i, _)| instance_number(*i) == *instance)
                        .map(|(_, s)| format!(" \"{}\"", bounded(s)))
                        .unwrap_or_default();
                    let name = (*instance == instance_number(runtime))
                        .then(|| r.names.globals.get(global))
                        .flatten();
                    let name = name.map(|s| bounded(s)).unwrap_or_else(|| {
                        label
                            .split_once(").")
                            .map(|(_, s)| {
                                bounded(
                                    s.strip_suffix("[0]")
                                        .unwrap_or(s)
                                        .trim_start_matches("global/"),
                                )
                            })
                            .unwrap_or_else(|| format!("global[{global}]"))
                    });
                    let source_realm = if name == "fs_global_property_map"
                        && *instance == instance_number(runtime)
                    {
                        last_realm = current_realm;
                        current_realm
                            .map(|tag| format!(", realm {tag}"))
                            .unwrap_or_default()
                    } else {
                        String::new()
                    };
                    let semantic = match name.as_str() {
                        "fs_global_property_map" => " (globalThis own properties)",
                        "fs_jobs" => " (engine job queue)",
                        "fs_realm" => " (current realm)",
                        "fs_web_timer_registry" => " (engine timer registry)",
                        "fs_module_environment" => " (module environment)",
                        _ => "",
                    };
                    format!("{owner}{supplied} #{instance} {name}{semantic}{source_realm}")
                }
                PathEdge::Root(label, _, Some(id)) => format!(
                    "{} ({})",
                    bounded(label),
                    hosts
                        .get(id)
                        .map(String::as_str)
                        .unwrap_or("embedder or unlabelled host scope")
                ),
                PathEdge::Root(label, ..) => bounded(label),
                PathEdge::Field(f) => {
                    let owner = &path[i - 1];
                    let label = r.names.field(owner.ty, previous, *f);
                    if *f == 1
                        && r.names.is(owner.ty, "SymPropertyMapEntry")
                        && let Some(key) = owner.value.and_then(|v| r.symbol(v))
                    {
                        format!("{label} (property [{key}])")
                    } else {
                        label
                    }
                }
                PathEdge::Element(slot) => r.element(&path, i, *slot),
                PathEdge::Private(label) => label.to_string(),
            };
            let realm = r.realm(node);
            let change = match (last_realm, realm) {
                (Some(from), Some(to)) if from != to => format!(" [realm {from} → {to}]"),
                _ => String::new(),
            };
            if realm.is_some() {
                last_realm = realm;
            }
            parts.push(format!("{edge} → {}{change}", r.node(node, which, realm)));
            previous = which;
        }
        reports.push(parts.join(" / "));
    }
    Ok(reports)
}
