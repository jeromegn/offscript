//! Source ranges for `Function.prototype.toString`.
//!
//! The output carries no source text. Each source-defined function gets a
//! 16-byte descriptor in the module's data: the start and end of its text, in
//! UTF-16 code units of the script it came from, the distance back to the
//! script's header, which names the script by a 64-bit hash and length, and the
//! function's arity. The closure is created with `fs_function_with_site`, which
//! stores the descriptor's address in `Function.source` (a field that fits in
//! the object's alignment, so a `Function` is no larger) and reads the arity
//! from the descriptor. `Function.prototype.toString` asks the host for the
//! text through the `ferroscript:js` `script_source` import and builds the
//! string then.
//!
//! The descriptors are placed after everything else in the module's data, when
//! its layout is final, and the closure sequences are patched then: names,
//! property keys and string literals are addressed by their data offsets, and
//! their hashing makes a program's speed depend on where each one lands, so a
//! descriptor table in front of them would change the speed of unrelated
//! property lookups (it moved two Zoo workloads by 12% and 17%).

/// One-based line and Unicode scalar column in source text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Position {
    line: std::num::NonZeroU32,
    column: std::num::NonZeroU32,
}
impl Position {
    pub fn new(line: u32, column: u32) -> Self {
        Self { line: std::num::NonZeroU32::new(line).expect("zero source line"),
            column: std::num::NonZeroU32::new(column).expect("zero source column") }
    }
    pub const fn line_number(self) -> u32 { self.line.get() }
    pub const fn column_number(self) -> u32 { self.column.get() }
}

/// Source range used by frontend-independent reflection metadata.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Span { start: Position, end: Position }
impl Span {
    pub fn new(start: Position, end: Position) -> Self {
        assert!(start <= end);
        Self { start, end }
    }
    pub const fn start(self) -> Position { self.start }
    pub const fn end(self) -> Position { self.end }
}

use std::collections::HashMap;
use std::num::NonZeroU32;
use tarnik_ast::{WatInstruction as W, WatModule};

/// Descriptor addresses are `i32` constants; an address above this is not
/// one a module can have.
const ADDRESS_LIMIT: usize = i32::MAX as usize;
const HEADER_BYTES: usize = 16;
const DESCRIPTOR_BYTES: usize = 16;
const SITE_CALL: &str = "$fs_function_with_site";

/// Text to report that differs from the text that was parsed: `inserted` UTF-16
/// units were added at offset `at` of the parsed text. CreateDynamicFunction
/// compiles `(function (a\n) {\n})` but its functions print
/// `function anonymous(a\n) {\n}`; an anonymous function must not bind its
/// own name, so the name is only in the text that is shown.
#[derive(Clone, Copy)]
pub struct ShownSource<'a> {
    pub text: &'a str,
    pub at: u32,
    pub inserted: u32,
}

/// A script's identity for hosts: the FNV-1a hash of its UTF-16 code units and
/// its length in units. Hosts key the text they keep by this pair.
#[must_use]
pub fn script_identity(source: &str) -> (u64, u32) {
    const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    let mut hash = OFFSET;
    // ASCII text is its own UTF-16 units: no decoding.
    if source.is_ascii() {
        for &byte in source.as_bytes() {
            hash = (hash ^ u64::from(byte)).wrapping_mul(PRIME);
        }
        return (hash, source.len() as u32);
    }
    let mut units = 0_u32;
    for unit in source.encode_utf16() {
        hash = (hash ^ u64::from(unit)).wrapping_mul(PRIME);
        units = units.wrapping_add(1);
    }
    (hash, units)
}

struct Site {
    script: usize,
    start: u32,
    end: u32,
    arity: i32,
    /// A lazy closure's shared trampoline reads this extra word after the
    /// ordinary 16-byte reflection descriptor. It is part of the site key:
    /// identical script text loaded twice can have different lazy ids.
    /// Encoded as id + 1 so the option fits existing descriptor padding.
    lazy: Option<NonZeroU32>,
}

/// The descriptors a translator has handed out, until the module's data is
/// final and `resolve` places them.
#[derive(Default)]
pub struct SourceTable {
    /// How many functions the module had before any script was translated:
    /// the runtime's own, which hold no closure sequences to patch.
    pub(crate) runtime_functions: usize,
    scripts: Vec<(u64, u32)>,
    sites: Vec<Site>,
    by_site: HashMap<(usize, u32, u32, i32, Option<NonZeroU32>), usize>,
    /// Measurement-only attribution, populated when FERROSCRIPT_TIER_CENSUS is set.
    functions: Vec<(String, usize)>,
    record_origins: bool,
    // Only constructors with class-side initialization need this extension.
    // Compiler-owned metadata dies after placement; guest descriptors retain
    // a direct record address, independent of the currently linked program.
    tier0_initializers: HashMap<u32, u32>,
}

impl SourceTable {
    pub fn record_tier0_initializer(&mut self, lazy_id: u32, record: u32) {
        self.tier0_initializers.insert(lazy_id, record);
    }
    pub fn has_tier0_initializers(&self) -> bool { !self.tier0_initializers.is_empty() }
    pub(crate) fn records_origins(&self) -> bool { self.record_origins }

    pub(crate) fn record_function(&mut self, name: &str, placeholder: i32) {
        if self.record_origins {
            self.functions.push((name.to_owned(), (!placeholder) as usize));
        }
    }

    pub(crate) fn record_derived_function(&mut self, original: &str, derived: &str) {
        if self.record_origins {
            if let Some((_, site)) = self.functions.iter().find(|(name, _)| name == original) {
                self.functions.push((derived.to_owned(), *site));
            }
        }
    }

    /// Wasm names and original script ranges (UTF-16 units), without nesting
    /// expansion. These are diagnostic metadata, never used for execution.
    pub fn function_origins(&self) -> Vec<(String, usize, u32, u32)> {
        self.functions.iter().map(|(name, index)| {
            let site = &self.sites[*index];
            (name.clone(), site.script, site.start, site.end)
        }).collect()
    }
    /// A table for a module that already holds `runtime_functions` functions.
    pub(crate) fn new(runtime_functions: usize) -> Self {
        Self { runtime_functions, record_origins: std::env::var_os("FERROSCRIPT_TIER_CENSUS").is_some(), ..Self::default() }
    }

    /// The scripts whose text a host must supply, in the order they were first
    /// used.
    #[must_use]
    pub fn scripts(&self) -> &[(u64, u32)] {
        &self.scripts
    }

    /// Oxc catalog positions already use UTF-16 offsets in the original script.
    /// Reuse descriptors without a source copy or parser position conversion.
    pub fn oxc_site(&mut self, identity: (u64, u32), start: u32, end: u32, arity: i32) -> i32 {
        let script = self.script(identity);
        self.site(script, start, end, arity, None)
    }

    pub(crate) fn oxc_lazy_site(&mut self, identity: (u64, u32), start: u32, end: u32, arity: i32, id: NonZeroU32) -> i32 {
        let script = self.script(identity);
        self.site(script, start, end, arity, Some(id))
    }

    fn script(&mut self, identity: (u64, u32)) -> usize {
        self.scripts.iter().position(|known| *known == identity).unwrap_or_else(|| {
            self.scripts.push(identity);
            self.scripts.len() - 1
        })
    }

    /// The placeholder operand for a descriptor: the complement of its index,
    /// which no address or arity can be.
    fn site(&mut self, script: usize, start: u32, end: u32, arity: i32, lazy: Option<NonZeroU32>) -> i32 {
        let next = self.sites.len();
        let index = *self.by_site.entry((script, start, end, arity, lazy)).or_insert(next);
        if index == next {
            self.sites.push(Site { script, start, end, arity, lazy });
        }
        !(index as i32)
    }
}

/// The script being translated: its text, positions converted to UTF-16
/// offsets, and its identity once a function in it needs one.
pub(crate) struct FunctionSources {
    source: String,
    shown: Option<(String, u32, u32)>,
    offsets: Option<Offsets>,
    script: Option<usize>,
    /// For a function's text taken out of its script (lazy compilation):
    /// the UTF-16 units of wrapper text before it, where it starts in its
    /// script, and the script's identity.
    fragment: Option<(u32, u32, (u64, u32))>,
}

impl FunctionSources {
    pub(crate) fn new(source: &str, shown: Option<ShownSource<'_>>) -> Self {
        Self {
            source: source.to_owned(),
            shown: shown.map(|shown| (shown.text.to_owned(), shown.at, shown.inserted)),
            offsets: None,
            script: None,
            fragment: None,
        }
    }

    /// The text of one function of a script, `prefix_units` UTF-16 units
    /// into `text` (after wrapper text) and `base_unit` units into the
    /// script `identity`: its functions report ranges of that script.
    pub(crate) fn fragment(text: &str, prefix_units: u32, base_unit: u32, identity: (u64, u32)) -> Self {
        Self {
            source: text.to_owned(),
            shown: None,
            offsets: None,
            script: None,
            fragment: Some((prefix_units, base_unit, identity)),
        }
    }

    /// The identity of the text functions of this script report, if any has
    /// been given a descriptor.
    pub(crate) fn identity(&self, table: &SourceTable) -> Option<(u64, u32)> {
        self.script.map(|script| table.scripts[script])
    }

    /// The placeholder operand for the function written at `span`, which takes
    /// `arity` parameters before the first default or rest parameter.
    pub(crate) fn placeholder(&mut self, table: &mut SourceTable, span: impl Into<Span>, arity: i32) -> i32 {
        let span = span.into();
        self.placeholder_kind(table, span, arity, None)
    }

    pub(crate) fn template_offset(&mut self, position: impl Into<Position>) -> u32 {
        let position = position.into();
        let unit = self.offsets.get_or_insert_with(|| Offsets::new(&self.source)).unit(position);
        self.fragment.map_or(unit, |(prefix, base, _)| base + unit.saturating_sub(prefix))
    }

    pub(crate) fn byte_range(&mut self, span: impl Into<Span>) -> (u32, u32) {
        let span = span.into();
        let offsets = self.offsets.get_or_insert_with(|| Offsets::new(&self.source));
        (offsets.byte(&self.source, span.start()), offsets.byte(&self.source, span.end()))
    }

    /// Original syntax for a native island owner. Borrow until its compact
    /// island facts have been collected; never clone the complete script.
    pub(crate) fn function_text(&mut self, span: impl Into<Span>) -> Option<&str> {
        let span = span.into();
        let (start, end) = self.byte_range(span);
        self.source.get(start as usize..end as usize)
    }

    pub(crate) fn lazy_placeholder(&mut self, table: &mut SourceTable, span: impl Into<Span>, arity: i32, id: NonZeroU32) -> i32 {
        let span = span.into();
        self.placeholder_kind(table, span, arity, Some(id))
    }

    fn placeholder_kind(&mut self, table: &mut SourceTable, span: Span, arity: i32, lazy: Option<NonZeroU32>) -> i32 {
        let script = *self.script.get_or_insert_with(|| match self.fragment {
            Some((_, _, identity)) => table.script(identity),
            None => table.script(script_identity(self.shown.as_ref().map_or(&self.source, |shown| &shown.0))),
        });
        let offsets = self.offsets.get_or_insert_with(|| Offsets::new(&self.source));
        if let Some((prefix, base, (_, length))) = self.fragment {
            let at = |position| (base + offsets.unit(position).saturating_sub(prefix)).min(length);
            return table.site(script, at(span.start()), at(span.end()), arity, lazy);
        }
        // Offsets past an insertion move with the text that follows it.
        let shift = |unit: u32| match &self.shown {
            Some((_, at, inserted)) if unit >= *at => unit + inserted,
            _ => unit,
        };
        let length = table.scripts[script].1;
        let start = shift(offsets.unit(span.start())).min(length);
        let end = shift(offsets.unit(span.end())).min(length);
        table.site(script, start, end, arity, lazy)
    }
}

/// Maps the parser's line and column positions to UTF-16 offsets. The lexer
/// counts columns in code points and ends a line at `\n`, `\r`, `\r\n`,
/// U+2028 or U+2029.
/// The index of the first `\n` or `\r` in ASCII `bytes`, eight bytes a step.
fn line_end(bytes: &[u8]) -> Option<usize> {
    const ONES: u64 = 0x0101_0101_0101_0101;
    const HIGH: u64 = 0x8080_8080_8080_8080;
    let equal = |word: u64, byte: u8| {
        let zero = word ^ (ONES * u64::from(byte));
        zero.wrapping_sub(ONES) & !zero & HIGH
    };
    let mut at = 0;
    while let Some(chunk) = bytes.get(at..at + 8) {
        let word = u64::from_le_bytes(chunk.try_into().unwrap());
        let found = equal(word, b'\n') | equal(word, b'\r');
        if found != 0 {
            return Some(at + (found.trailing_zeros() / 8) as usize);
        }
        at += 8;
    }
    bytes[at..].iter().position(|&byte| byte == b'\n' || byte == b'\r').map(|found| at + found)
}

struct Offsets {
    /// The code point index at which each line starts.
    line_starts: Vec<u32>,
    /// Code point indices of characters outside the BMP, which take two units.
    astral: Vec<u32>,
    byte_extras: Option<Vec<(u32, u32)>>,
}

impl Offsets {
    fn new(source: &str) -> Self {
        let mut line_starts = vec![0];
        // ASCII text: a code point per byte, and only \n and \r end lines.
        if source.is_ascii() {
            let bytes = source.as_bytes();
            let mut at = 0;
            while let Some(found) = line_end(&bytes[at..]) {
                let end = at + found;
                at = end + if bytes[end] == b'\r' && bytes.get(end + 1) == Some(&b'\n') { 2 } else { 1 };
                line_starts.push(at as u32);
            }
            return Self { line_starts, astral: Vec::new(), byte_extras: None };
        }
        let mut astral = Vec::new();
        let mut chars = source.chars().peekable();
        let mut index = 0_u32;
        while let Some(c) = chars.next() {
            if c.len_utf16() == 2 {
                astral.push(index);
            }
            index += 1;
            match c {
                '\r' => {
                    if chars.next_if_eq(&'\n').is_some() {
                        index += 1;
                    }
                    line_starts.push(index);
                }
                '\n' | '\u{2028}' | '\u{2029}' => line_starts.push(index),
                _ => {}
            }
        }
        Self { line_starts, astral, byte_extras: None }
    }

    fn byte(&mut self, source: &str, position: Position) -> u32 {
        // Most compilations only need UTF-16 reflection offsets. Materialize
        // UTF-8 conversion data only when tier-0 creation islands need it.
        let extras = self.byte_extras.get_or_insert_with(|| {
            if source.is_ascii() { return Vec::new(); }
            let mut extra = 0;
            source.chars().enumerate().filter_map(|(index, c)| {
                if c.len_utf8() == 1 { return None; }
                extra += c.len_utf8() as u32 - 1;
                Some((index as u32, extra))
            }).collect()
        });
        let line = (position.line_number() as usize - 1).min(self.line_starts.len() - 1);
        let point = self.line_starts[line] + position.column_number() - 1;
        let before = extras.partition_point(|&(at, _)| at < point);
        point + before.checked_sub(1).map_or(0, |index| extras[index].1)
    }

    /// The UTF-16 offset of a position.
    fn unit(&self, position: Position) -> u32 {
        let line = (position.line_number() as usize - 1).min(self.line_starts.len() - 1);
        let code_point = self.line_starts[line] + position.column_number() - 1;
        code_point + self.astral.partition_point(|&at| at < code_point) as u32
    }
}

/// Place the descriptors in `module`'s data, which must be final but for
/// metadata that follows it, and give every closure sequence its descriptor's
/// address. Does nothing when no function has a descriptor.
pub fn resolve(module: &mut WatModule, table: &SourceTable) -> Result<(), String> {
    resolve_kind(module, table, false).map(|_| ())
}

/// Include lazy ids when their extended descriptors fit the existing word
/// address range. Otherwise keep the original layout and separate stubs.
/// The boolean tells the caller whether it may share the lazy entry code.
pub fn resolve_lazy(module: &mut WatModule, table: &SourceTable) -> Result<bool, String> {
    resolve_kind(module, table, true)
}

fn resolve_kind(module: &mut WatModule, table: &SourceTable, shared: bool) -> Result<bool, String> {
    if table.sites.is_empty() {
        return Ok(shared);
    }
    // One header per script, then the descriptors of its sites.
    let mut blob = Vec::new();
    let mut initializer_relocations = Vec::new();
    let mut offsets = vec![0_usize; table.sites.len()];
    // Ordinary sites are already deduplicated. Only fallback lazy sites
    // need their old identity restored, ignoring the extra lazy id.
    let mut legacy = (!shared && table.sites.iter().any(|site| site.lazy.is_some())).then(HashMap::new);
    for (script, &(hash, length)) in table.scripts.iter().enumerate() {
        let header = blob.len();
        blob.extend_from_slice(&(hash as u32).to_le_bytes());
        blob.extend_from_slice(&((hash >> 32) as u32).to_le_bytes());
        blob.extend_from_slice(&length.to_le_bytes());
        blob.extend_from_slice(&0_u32.to_le_bytes());
        debug_assert_eq!(blob.len() - header, HEADER_BYTES);
        if let Some(legacy) = &mut legacy { legacy.clear(); }
        for (index, site) in table.sites.iter().enumerate().filter(|(_, site)| site.script == script) {
            if let Some(legacy) = &mut legacy {
                let key = (site.start, site.end, site.arity);
                if let Some(offset) = legacy.get(&key) {
                    offsets[index] = *offset;
                    continue;
                }
                legacy.insert(key, blob.len());
            }
            offsets[index] = blob.len();
            blob.extend_from_slice(&site.start.to_le_bytes());
            blob.extend_from_slice(&site.end.to_le_bytes());
            blob.extend_from_slice(&((blob.len() - header) as u32 - 8).to_le_bytes());
            blob.extend_from_slice(&site.arity.to_le_bytes());
            if let Some(id) = site.lazy.filter(|_| shared) {
                blob.extend_from_slice(&(id.get() - 1).to_le_bytes());
                if let Some(record) = table.tier0_initializers.get(&(id.get() - 1)) {
                    initializer_relocations.push(blob.len());
                    blob.extend_from_slice(&record.to_le_bytes());
                }
            }
        }
    }
    debug_assert!(blob.len() >= HEADER_BYTES + DESCRIPTOR_BYTES);
    drop(legacy);
    // Match add_data's actual placement, including an existing equal blob.
    // Reuse that lookup when publishing instead of hashing the blob twice.
    let existing = module.data_offset_of(&blob);
    let base = existing.unwrap_or(module.data_offset);
    let mut addresses = Vec::with_capacity(offsets.len());
    let fits = offsets.iter().all(|offset| {
        let Some(address) = base.checked_add(*offset) else { return false; };
        if address > ADDRESS_LIMIT { return false; }
        addresses.push(address as i32);
        true
    });
    if !fits {
        if !shared { return Err("function source descriptors lie beyond the addressable data".into()); }
        drop(blob);
        drop(offsets);
        drop(addresses);
        return resolve_kind(module, table, false);
    }
    if shared {
        if let Some(sites) = &mut module.unit_lazy_sites {
            sites.extend(table.sites.iter().zip(&addresses).filter_map(|(site, &address)| site.lazy.map(|_| address as usize + 16)));
        }
    }
    drop(offsets);
    if existing.is_none() { module._add_data_raw(base, blob); } else { drop(blob); }
    let keys = module.function_keys();
    if module.unit_data_base.is_some() {
        module.unit_data_relocations.extend(initializer_relocations.into_iter().map(|at| (base + at, 0)));
    }
    let relocation_base=module.unit_data_base;
    let relocatable=relocation_base.is_some();
    if relocatable {for address in &addresses {let _=module.source_address(*address);}}
    for key in keys.into_iter().skip(table.runtime_functions) {
        patch(&mut module.get_function_by_key_unchecked(key).body.borrow_mut(), &addresses, relocation_base)?;
    }
    Ok(shared)
}

/// Where an earlier version of a unit placed its function source headers
/// and descriptors (ferroscript's layout records): a header by its script's
/// index, a descriptor by the function whose code creates the closure and
/// how many creations precede it in that function.
pub trait Placement {
    fn header(&self, script: usize) -> Option<usize>;
    fn descriptor(&self, function: &str, ordinal: u32) -> Option<usize>;
}

/// Where `resolve_placed` put the headers (by script) and the descriptors.
#[derive(Default)]
pub struct Placed {
    pub headers: Vec<usize>,
    pub descriptors: Vec<(String, u32, usize)>,
}

/// `resolve` for an ordinary unit, keeping the addresses `placement` gives
/// where they are free: a descriptor stays where its creation was, holding
/// its new text range and its distance from the header of its script. The
/// rest go in a block after the module's data, as `resolve` places them.
/// The caller keeps the earlier version's addresses clear of other data.
pub fn resolve_placed(module: &mut WatModule, table: &SourceTable, placement: &dyn Placement) -> Result<Placed, String> {
    let mut placed = Placed::default();
    if table.sites.is_empty() {
        return Ok(placed);
    }
    // The first creation of each descriptor, in function order.
    let mut keys: Vec<Option<(String, u32)>> = vec![None; table.sites.len()];
    for key in module.function_keys().into_iter().skip(table.runtime_functions) {
        let function = module.get_function_by_key_unchecked(key);
        let name = function.name.clone();
        let mut ordinal = 0;
        creations(&function.body.borrow(), &mut |placeholder| {
            if let Some(slot) = keys.get_mut(!placeholder as usize) {
                if slot.is_none() {
                    *slot = Some((name.to_string(), ordinal));
                }
            }
            ordinal += 1;
        });
    }
    let mut used = std::collections::HashSet::new();
    let headers: Vec<Option<usize>> = (0..table.scripts.len()).map(|script| placement.header(script).filter(|address| used.insert(*address))).collect();
    let mut addresses: Vec<Option<usize>> = vec![None; table.sites.len()];
    for (index, site) in table.sites.iter().enumerate() {
        let (Some((function, ordinal)), Some(header)) = (&keys[index], headers[site.script]) else { continue };
        if site.lazy.is_some() {
            continue;
        }
        if let Some(address) = placement.descriptor(function, *ordinal).filter(|address| *address > header && *address <= ADDRESS_LIMIT && used.insert(*address)) {
            addresses[index] = Some(address);
        }
    }
    // The rest, with the headers of scripts that had none, in one block.
    let mut blob = Vec::new();
    let base = module.data_offset;
    let mut header_addresses = vec![0usize; table.scripts.len()];
    for (script, &(hash, length)) in table.scripts.iter().enumerate() {
        let header = match headers[script] {
            Some(address) => address,
            None => {
                let at = base + blob.len();
                blob.extend_from_slice(&header_bytes(hash, length));
                at
            }
        };
        header_addresses[script] = header;
        for (index, site) in table.sites.iter().enumerate().filter(|(_, site)| site.script == script) {
            if addresses[index].is_none() {
                addresses[index] = Some(base + blob.len());
                blob.extend_from_slice(&[0; DESCRIPTOR_BYTES]);
            }
            let address = addresses[index].unwrap();
            if address > ADDRESS_LIMIT || address < header {
                return Err("function source descriptors lie beyond the addressable data".into());
            }
            let _ = site;
        }
    }
    // Fill in the descriptors and place what kept an earlier address.
    for (script, &(hash, length)) in table.scripts.iter().enumerate() {
        if headers[script].is_some() {
            let address = header_addresses[script];
            module.raw_data.insert(address);
            module.data.push((address, header_bytes(hash, length).to_vec()));
        }
    }
    for (index, site) in table.sites.iter().enumerate() {
        let address = addresses[index].unwrap();
        let header = header_addresses[site.script];
        let mut bytes = Vec::with_capacity(DESCRIPTOR_BYTES);
        bytes.extend_from_slice(&site.start.to_le_bytes());
        bytes.extend_from_slice(&site.end.to_le_bytes());
        bytes.extend_from_slice(&((address - header) as u32).to_le_bytes());
        bytes.extend_from_slice(&site.arity.to_le_bytes());
        if address >= base && address < base + blob.len() {
            blob[address - base..address - base + DESCRIPTOR_BYTES].copy_from_slice(&bytes);
        } else {
            module.raw_data.insert(address);
            module.data.push((address, bytes));
        }
    }
    if !blob.is_empty() {
        module.add_raw_data(blob);
    }
    let addresses: Vec<i32> = addresses.iter().map(|address| address.unwrap() as i32).collect();
    let keys_list = module.function_keys();
    for key in keys_list.into_iter().skip(table.runtime_functions) {
        patch(&mut module.get_function_by_key_unchecked(key).body.borrow_mut(), &addresses, None)?;
    }
    placed.headers = header_addresses;
    placed.descriptors = keys
        .into_iter()
        .zip(&addresses)
        .filter_map(|(key, address)| key.map(|(function, ordinal)| (function, ordinal, *address as usize)))
        .collect();
    Ok(placed)
}

fn header_bytes(hash: u64, length: u32) -> [u8; HEADER_BYTES] {
    let mut bytes = [0; HEADER_BYTES];
    bytes[0..4].copy_from_slice(&(hash as u32).to_le_bytes());
    bytes[4..8].copy_from_slice(&((hash >> 32) as u32).to_le_bytes());
    bytes[8..12].copy_from_slice(&length.to_le_bytes());
    bytes
}

/// Calls `found` with the placeholder of each closure creation in `list`, in order.
fn creations(list: &[W], found: &mut impl FnMut(i32)) {
    for (at, instruction) in list.iter().enumerate() {
        match instruction {
            W::Call(name) if name == SITE_CALL => {
                if let Some(W::I32Const(placeholder)) = at.checked_sub(1).map(|at| &list[at]) {
                    if *placeholder < 0 {
                        found(*placeholder);
                    }
                }
            }
            W::Block { instructions, .. } | W::Loop { instructions, .. } => creations(&instructions.borrow(), found),
            W::If { then, r#else } => {
                creations(&then.borrow(), found);
                if let Some(other) = r#else {
                    creations(&other.borrow(), found);
                }
            }
            W::Try { try_block, catches, catch_all } => {
                creations(&try_block.borrow(), found);
                for (_, arm) in catches {
                    creations(&arm.borrow(), found);
                }
                if let Some(arm) = catch_all {
                    creations(&arm.borrow(), found);
                }
            }
            _ => {}
        }
    }
}

// These are one-for-one operand edits. Borrow each list once, without cursor
// frames, child-list vectors or cloned Rc handles for every nested block.
fn patch(list: &mut [W], addresses: &[i32], relocation_base: Option<usize>) -> Result<(), String> {
    for position in 0..list.len() {
        if matches!(&list[position], W::Call(name) if name == SITE_CALL) {
            let placeholder = match position.checked_sub(1).map(|at| &list[at]) {
                Some(W::I32Const(placeholder)) if *placeholder < 0 => *placeholder,
                _ => return Err("a function source site lost its placeholder".into()),
            };
            let address = *addresses.get(!placeholder as usize)
                .ok_or("function source placeholder outside the table")?;
            list[position - 1] = if relocation_base.is_some_and(|base| address as usize >= base) {
                W::global_get(format!("$fs_unit_source_{address}"))
            } else { W::I32Const(address) };
        }
        match &list[position] {
            W::Block { instructions, .. } | W::Loop { instructions, .. } => patch(&mut instructions.borrow_mut(), addresses, relocation_base)?,
            W::If { then, r#else } => {
                patch(&mut then.borrow_mut(), addresses, relocation_base)?;
                if let Some(other) = r#else { patch(&mut other.borrow_mut(), addresses, relocation_base)?; }
            }
            W::Try { try_block, catches, catch_all } => {
                patch(&mut try_block.borrow_mut(), addresses, relocation_base)?;
                for (_, arm) in catches { patch(&mut arm.borrow_mut(), addresses, relocation_base)?; }
                if let Some(arm) = catch_all { patch(&mut arm.borrow_mut(), addresses, relocation_base)?; }
            }
            _ => {}
        }
    }
    Ok(())
}
