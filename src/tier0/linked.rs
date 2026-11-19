//! Compiler-recorded raw-data addresses. Cached bytes stay immutable; linking
//! patches only the new Store's copy, without decoding the bytecode stream.
use anyhow::{Context, Result, ensure};
use tarnik_ast::WatModule;
use foldhash::HashMap;
pub(crate) const NAMES_SECTION: &str = "ferroscript.tier0.names.v1";
const FIXED_SECTION: &str = "ferroscript.tier0.link.fixed.v4";
const SECTION: &str = "ferroscript.tier0.link.v4";

pub(crate) struct Data {
    pub directory: u32,
    pub count: u32,
    relocations: std::ops::Range<usize>,
    compact: bool,
}

/// The two fixed section names fit a one-byte string length. Stream payloads
/// directly into the unit instead of allocating then copying each section.
fn section_header(wasm: &mut Vec<u8>, name: &str, payload: usize) -> Result<()> {
    use wasm_encoder::Encode;
    assert!(name.len() < 128);
    let length = payload.checked_add(name.len() + 1).context("tier0 section overflow")?;
    wasm.push(0);
    u32::try_from(length)?.encode(wasm);
    name.encode(wasm);
    Ok(())
}

pub(crate) fn append(wasm: &mut Vec<u8>, module: &WatModule, start: u32, names: &[(u32, Vec<u8>)], directory: Option<(usize, usize)>) -> Result<()> {
    let Some((directory, count)) = directory else { return Ok(()) };
    let uses = NameUses::new(names, &module.unit_name_uses);
    if std::env::var_os("PROBE_ALLOCATIONS").is_some() {
        match &uses {
            NameUses::Dense { flags, tail, .. } => eprintln!("allocation-link-names: dense-bytes={}; sparse-tail={}; names={}; uses={}", flags.len(), tail.len(), names.len(), uses.len()),
            NameUses::Sparse(_) => eprintln!("allocation-link-names: sparse; names={}; uses={}", names.len(), uses.len()),
        }
    }
    // Reserve a one-byte-per-record forecast, not the uncompressed upper bound.
    // Unusual large deltas retain Vec's normal growth. The section length uses
    // valid five-byte Wasm LEB padding so emission needs neither a sizing pass
    // nor a move of the encoded payload.
    use wasm_encoder::Encode;
    wasm.reserve(8 + module.unit_data_relocations.len() + uses.len() * 5
        + SECTION.len() + NAMES_SECTION.len() + 18);
    wasm.push(0);
    let length_at = wasm.len();
    wasm.extend_from_slice(&[0; 5]);
    SECTION.encode(wasm);
    wasm.extend(u32::try_from(directory)?.checked_sub(start).context("tier0 directory precedes data")?.to_le_bytes());
    wasm.extend(u32::try_from(count)?.to_le_bytes());
    encode_relocations(module, start, wasm)?;
    let length = u32::try_from(wasm.len() - length_at - 5)?;
    for index in 0..5 {
        wasm[length_at + index] = ((length >> (index * 7)) as u8 & 127)
            | if index < 4 { 128 } else { 0 };
    }
    if !uses.is_empty() {
        section_header(wasm, NAMES_SECTION, uses.len() * 5)?;
        uses.emit(wasm);
    }
    Ok(())
}

/// Canonical names normally occupy a compact aligned prefix. One byte per
/// address word replaces its wanted hash table, output pairs and output sort.
/// Late names outside the prefix keep a small sorted sparse tail.
/// Sparse, unordered or unaligned callers retain the general representation.
/// The scratch buffer dies with append and is bounded by 1 MiB and eight bytes
/// per name, even for large gaps/addresses supplied by native units.
enum NameUses {
    Dense { base: u32, flags: Vec<u8>, tail: Vec<(u32, u8)>, count: usize },
    Sparse(Vec<(u32, u8)>),
}
impl NameUses {
    fn new(names: &[(u32, Vec<u8>)], uses: &[(u32, bool)]) -> Self {
        if names.is_empty() || uses.is_empty() { return Self::Sparse(Vec::new()); }
        if let Some(&(base, _)) = names.first() {
            if names.iter().all(|(at, _)| at % 4 == 0)
                && names.windows(2).all(|pair| pair[0].0 < pair[1].0)
            {
                let budget = (1024 * 1024).min(names.len().saturating_mul(8));
                let prefix = names.partition_point(|(at, _)| ((at - base) / 4) < budget as u32);
                // A few late literals need not force the compact static-name
                // prefix into a hash map. Sparse native layouts still fall back.
                if prefix >= names.len().div_ceil(2) {
                    let slots = ((names[prefix - 1].0 - base) / 4) as usize + 1;
                    let mut flags = vec![0_u8; slots];
                    for &(at, _) in &names[..prefix] { flags[((at - base) / 4) as usize] = 4; }
                    let mut tail: HashMap<u32, u8> = names[prefix..].iter().map(|&(at, _)| (at, 0)).collect();
                    for &(at, value) in uses {
                        if let Some(relative) = at.checked_sub(base).filter(|at| at % 4 == 0) {
                            if let Some(flag) = flags.get_mut((relative / 4) as usize) {
                                if *flag != 0 { *flag |= if value { 1 } else { 2 }; }
                                continue;
                            }
                        }
                        if let Some(flag) = tail.get_mut(&at) { *flag |= if value { 1 } else { 2 }; }
                    }
                    let mut tail: Vec<_> = tail.into_iter().filter(|(_, flag)| *flag != 0).collect();
                    tail.sort_unstable_by_key(|&(at, _)| at);
                    let count = flags.iter().filter(|&&flag| flag & 3 != 0).count() + tail.len();
                    return Self::Dense { base, flags, tail, count };
                }
            }
        }
        let mut flags: HashMap<u32, u8> = names.iter().map(|&(at, _)| (at, 0)).collect();
        for &(at, value) in uses {
            if let Some(flag) = flags.get_mut(&at) { *flag |= if value { 1 } else { 2 }; }
        }
        let mut uses: Vec<_> = flags.into_iter().filter(|(_, flags)| *flags != 0).collect();
        uses.sort_unstable_by_key(|&(at, _)| at);
        Self::Sparse(uses)
    }
    fn len(&self) -> usize {
        match self { Self::Dense { count, .. } => *count, Self::Sparse(uses) => uses.len() }
    }
    fn is_empty(&self) -> bool { self.len() == 0 }
    fn emit(&self, wasm: &mut Vec<u8>) {
        match self {
            Self::Dense { base, flags, tail, .. } => {
                for (slot, &flag) in flags.iter().enumerate() {
                    if flag & 3 == 0 { continue; }
                    wasm.extend((base + slot as u32 * 4).to_le_bytes());
                    wasm.push(u8::from(flag & 3 == 1));
                }
                for &(at, flag) in tail { wasm.extend(at.to_le_bytes()); wasm.push(u8::from(flag == 1)); }
            }
            Self::Sparse(uses) => {
                for &(at, flag) in uses { wasm.extend(at.to_le_bytes()); wasm.push(u8::from(flag == 1)); }
            }
        }
    }
}

// Each token carries a signed byte-address delta (zigzag), two kind bits,
// and a run flag. A flagged token is followed by run length minus three.
// Keeping byte deltas preserves unaligned operands and arbitrary record order.
#[inline(always)]
fn varint(mut value: u64, wasm: &mut Vec<u8>) {
    if value < 128 { wasm.push(value as u8); }
    else if value < 16384 {
        wasm.extend_from_slice(&[value as u8 | 128, (value >> 7) as u8]);
    } else {
        // Address tokens need at most 36 bits, run lengths at most 32.
        let mut bytes = [0; 6];
        let mut len = 0;
        while value >= 128 {
            bytes[len] = value as u8 | 128;
            value >>= 7;
            len += 1;
        }
        bytes[len] = value as u8;
        wasm.extend_from_slice(&bytes[..len + 1]);
    }
}

#[inline(always)]
fn emit_run(token: u64, count: u32, wasm: &mut Vec<u8>) {
    varint(token | u64::from(count >= 3), wasm);
    if count >= 3 { varint(u64::from(count - 3), wasm); }
    else if count == 2 { varint(token, wasm); }
}

fn encode_relocations(module: &WatModule, start: u32, wasm: &mut Vec<u8>) -> Result<()> {
    use tarnik_ast::DataRelocations;
    match &module.unit_data_relocations {
        // Preserve the packed kind bits: unpacking to masks only to map back to
        // the same two-bit kind costs work on every ordinary relocation.
        DataRelocations::Compact(words) => encode_records(words.iter().map(|&word|
            Ok((word & 0x3fff_ffff, u64::from(word >> 30)))), start, wasm),
        DataRelocations::Wide(words) => encode_records(words.iter().map(|&(at, mask)| {
            let kind = match mask {
                0 => 0, 0x8000_0000 => 1, 1 => 2, 2 => 3,
                _ => anyhow::bail!("invalid tier0 relocation kind"),
            };
            Ok((u32::try_from(at)?, kind))
        }), start, wasm),
    }
}

#[inline]
fn encode_records(records: impl Iterator<Item = Result<(u32, u64)>>, start: u32, wasm: &mut Vec<u8>) -> Result<()> {
    let mut previous = 0_i64;
    let mut pending = None;
    let mut count = 0_u32;
    for record in records {
        let (at, kind) = record?;
        let at = at.checked_sub(start).context("tier0 relocation precedes data")?;
        let delta = i64::from(at) - previous;
        previous = i64::from(at);
        let token = (((delta << 1) ^ (delta >> 63)) as u64) << 3 | kind << 1;
        if pending == Some(token) && count < u32::MAX { count += 1; }
        else {
            if let Some(token) = pending { emit_run(token, count, wasm); }
            pending = Some(token);
            count = 1;
        }
    }
    if let Some(token) = pending { emit_run(token, count, wasm); }
    Ok(())
}

#[inline(always)]
fn read_varint(bytes: &mut &[u8]) -> Result<u64> {
    let mut value = 0_u64;
    // Tokens need at most 36 bits; run counts at most 32. Six bytes suffice.
    // Keep the input immutable while decoding. Rewriting the fat-pointer
    // cursor at every byte makes the inlined reader spill and reload it.
    let input = *bytes;
    for offset in 0..6 {
        ensure!(offset < input.len(), "truncated tier0 relocation varint");
        let byte = input[offset];
        value |= u64::from(byte & 127) << (offset * 7);
        if byte < 128 {
            *bytes = &input[offset + 1..];
            return Ok(value);
        }
    }
    anyhow::bail!("oversized tier0 relocation varint")
}

struct Records<'a> {
    bytes: &'a [u8],
    compact: bool,
    at: u32,
    delta: i64,
    kind: u32,
    remaining: u32,
}

impl Records<'_> {
    // Validate an entire arithmetic run by its endpoints. In particular,
    // namespace binding need not expand runs of ordinary data addresses.
    #[inline(always)]
    fn next_run(&mut self) -> Result<Option<(u32, i64, u32, u32)>> {
        if self.bytes.is_empty() && self.remaining == 0 { return Ok(None); }
        let (at, kind) = self.read()?;
        if self.remaining == 0 {
            self.at = at;
            return Ok(Some((at, 0, kind, 1)));
        }
        let count = self.remaining + 1;
        let delta = if self.compact { self.delta } else { 0 };
        let end = delta.checked_mul(i64::from(self.remaining))
            .and_then(|distance| i64::from(at).checked_add(distance))
            .context("tier0 relocation address overflow")?;
        self.at = u32::try_from(end).context("tier0 relocation address overflow")?;
        self.remaining = 0;
        Ok(Some((at, delta, kind, count)))
    }

    #[inline(always)]
    fn read(&mut self) -> Result<(u32, u32)> {
        if !self.compact {
            let (record, rest) = self.bytes.split_at(8);
            self.bytes = rest;
            return Ok((u32::from_le_bytes(record[..4].try_into()?), u32::from_le_bytes(record[4..].try_into()?)));
        }
        if self.remaining == 0 {
            let token = read_varint(&mut self.bytes)?;
            let zigzag = token >> 3;
            self.delta = (zigzag >> 1) as i64 ^ -((zigzag & 1) as i64);
            self.kind = [0, 0x8000_0000, 1, 2][((token >> 1) & 3) as usize];
            self.remaining = if token & 1 == 0 { 1 } else {
                u32::try_from(read_varint(&mut self.bytes)?)?.checked_add(3).context("tier0 relocation run overflow")?
            };
        }
        // A delta wider than u32 cannot produce a valid u32 address. Keep
        // its diagnostic on the cold conversion-error path.
        self.at = u32::try_from(i64::from(self.at) + self.delta).with_context(|| {
            if self.delta.unsigned_abs() > u64::from(u32::MAX) { "tier0 relocation delta overflow" }
            else { "tier0 relocation address overflow" }
        })?;
        self.remaining -= 1;
        Ok((self.at, self.kind))
    }
}

impl Iterator for Records<'_> {
    type Item = Result<(u32, u32)>;
    #[inline(always)]
    fn next(&mut self) -> Option<Self::Item> {
        if self.bytes.is_empty() && self.remaining == 0 { return None; }
        let result = self.read();
        if result.is_err() { self.bytes = &[]; self.remaining = 0; }
        Some(result)
    }
}

impl Data {
    pub(crate) fn read(wasm: &[u8]) -> Result<Option<Self>> {
        let mut found = None;
        for payload in wasmparser::Parser::new(0).parse_all(wasm) {
            if let wasmparser::Payload::CustomSection(section) = payload? {
                let compact = match section.name() {
                    SECTION => true,
                    FIXED_SECTION => false,
                    name if name.starts_with("ferroscript.tier0.link.") => {
                        anyhow::bail!("incompatible tier0 bytecode directory {name}");
                    }
                    _ => continue,
                };
                ensure!(found.is_none(), "duplicate tier0 link section");
                let bytes = section.data();
                ensure!(bytes.len() >= 8 && (compact || bytes.len() % 8 == 0), "invalid tier0 link section");
                let word = |at| u32::from_le_bytes(bytes[at..at+4].try_into().unwrap());
                let start = usize::try_from(section.data_offset())?;
                let relocations = start + 8..start + bytes.len();
                found = Some(Self { directory: word(0), count: word(4), relocations, compact });
            }
        }
        Ok(found)
    }

    fn records<'a>(&self, wasm: &'a [u8]) -> Result<Records<'a>> {
        let bytes = wasm.get(self.relocations.clone()).context("tier0 relocation section missing")?;
        Ok(Records { bytes, compact: self.compact, at: 0, delta: 0, kind: 0, remaining: 0 })
    }

    pub(crate) fn validate(&self, wasm: &[u8], data: &[u8], functions: usize) -> Result<()> {
        self.validate_structure(data.len(), functions)?;
        self.validate_relocations(wasm, data.len())
    }

    /// The checks that cost nothing per relocation: the directory's count
    /// and bounds. A unit restored from its record file checks only these at
    /// restore; its relocation addresses are checked by `plan` at link,
    /// before anything is placed.
    pub(crate) fn validate_structure(&self, data_len: usize, functions: usize) -> Result<()> {
        ensure!(self.count as usize == functions, "tier0 directory/descriptor count mismatch");
        ensure!((self.directory as usize).checked_add(self.count as usize * 4).is_some_and(|end| end <= data_len), "tier0 directory outside data");
        Ok(())
    }

    fn validate_relocations(&self, wasm: &[u8], data_len: usize) -> Result<()> {
        if self.compact {
            return validate_compact(wasm.get(self.relocations.clone()).context("tier0 relocation section missing")?, data_len);
        }
        let mut records = self.records(wasm)?;
        while let Some((at, _, mask, _)) = records.next_run()? {
            ensure!(mask == 0 || mask == 0x8000_0000 || mask == 1 || mask == 2, "invalid tier0 relocation kind");
            let last = at.max(records.at) as usize;
            ensure!(last.checked_add(4).is_some_and(|end| end <= data_len), "tier0 relocation outside data");
        }
        Ok(())
    }

    pub(crate) fn bind_namespace(&self, wasm: &[u8], data: &mut [u8], namespace: u32) -> Result<()> {
        let mut records = self.records(wasm)?;
        while let Some((at, delta, kind, count)) = records.next_run()? {
            if kind == 2 {
                for index in 0..count {
                    let at = (i64::from(at) + delta * i64::from(index)) as usize;
                    data.get_mut(at..at + 4).context("tier0 namespace outside data")?.copy_from_slice(&namespace.to_le_bytes());
                }
            }
        }
        Ok(())
    }

    /// One walk over the relocations, before anything is placed: every run's
    /// kind and addresses are checked against `data_len` (a damaged record
    /// fails here and leaves the store unchanged), and the runs that change
    /// words are returned for `apply`.
    pub(crate) fn plan(&self, wasm: &[u8], data_len: usize, keeps: Keeps) -> Result<Vec<(u32, i64, u32, u32)>> {
        if self.compact {
            return plan_compact(wasm.get(self.relocations.clone()).context("tier0 relocation section missing")?, data_len, keeps);
        }
        let mut runs = Vec::new();
        let mut records = self.records(wasm)?;
        while let Some((at, delta, mask, count)) = records.next_run()? {
            ensure!(mask == 0 || mask == 0x8000_0000 || mask == 1 || mask == 2, "invalid tier0 relocation kind");
            let last = i64::from(at) + delta * i64::from(count.max(1) - 1);
            ensure!(last >= 0 && (at as usize).max(last as usize).checked_add(4).is_some_and(|end| end <= data_len),
                "tier0 relocation outside data");
            if !((mask == 1 && keeps.code) || ((mask == 0 || mask == 0x8000_0000) && keeps.data)) {
                runs.push((at, delta, mask, count));
            }
        }
        Ok(runs)
    }

    /// `plan`'s runs, applied to the placed data.
    pub(crate) fn apply(&self, runs: &[(u32, i64, u32, u32)], data: &mut [u8], start: u32, code_base: u32, physical_code_base: u32, namespace: u32, address: impl Fn(u32) -> Result<u32>) -> Result<()> {
        self.relocate_runs(runs.iter().copied().map(Ok), data, start, code_base, physical_code_base, namespace, Keeps::default(), address)
    }

    pub(crate) fn relocate(&self, wasm: &[u8], data: &mut [u8], start: u32, code_base: u32, physical_code_base: u32, namespace: u32, keeps: Keeps, address: impl Fn(u32) -> Result<u32>) -> Result<()> {
        let mut records = self.records(wasm)?;
        let runs = std::iter::from_fn(move || records.next_run().transpose());
        self.relocate_runs(runs, data, start, code_base, physical_code_base, namespace, keeps, address)
    }

    fn relocate_runs(&self, runs: impl Iterator<Item = Result<(u32, i64, u32, u32)>>, data: &mut [u8], start: u32, code_base: u32, physical_code_base: u32, namespace: u32, keeps: Keeps, address: impl Fn(u32) -> Result<u32>) -> Result<()> {
        for run in runs {
            let (at, delta, mask, count) = run?;
            if !self.compact {
                ensure!(mask == 0 || mask == 0x8000_0000 || mask == 1 || mask == 2, "invalid tier0 relocation tag");
            }
            // A run whose words would all keep their values: nothing to read.
            // Its addresses are still checked, so a damaged record fails as
            // it would have when its words were read.
            if (mask == 1 && keeps.code) || ((mask == 0 || mask == 0x8000_0000) && keeps.data) {
                let last = i64::from(at) + delta * i64::from(count.max(1) - 1);
                ensure!(last >= 0 && i64::from(at) >= 0 && (at as usize).max(last as usize).checked_add(4).is_some_and(|end| end <= data.len()),
                    "tier0 relocation outside data");
                continue;
            }
            // Decode and dispatch once per arithmetic run. Its words still
            // patch in order, including overlapping and repeated addresses.
            let mut at = i64::from(at);
            if mask == 2 {
                for _ in 0..count {
                    let word = data.get_mut(at as usize..at as usize + 4).context("tier0 relocation outside data")?;
                    if *word != namespace.to_le_bytes() { word.copy_from_slice(&namespace.to_le_bytes()); }
                    at += delta;
                }
                continue;
            }
            if mask == 1 {
                for _ in 0..count {
                    let word = data.get_mut(at as usize..at as usize + 4).context("tier0 relocation outside data")?;
                    let value = u32::from_le_bytes((&*word).try_into()?);
                    let index = value.checked_sub(code_base).and_then(|index| physical_code_base.checked_add(index)).context("tier0 code relocation overflow")?;
                    if index != value { word.copy_from_slice(&index.to_le_bytes()); }
                    at += delta;
                }
                continue;
            }
            let tag = if mask == 0x8000_0000 { mask } else { 0 };
            for _ in 0..count {
                let word = data.get_mut(at as usize..at as usize + 4).context("tier0 relocation outside data")?;
                let value = u32::from_le_bytes((&*word).try_into()?);
                let pointer = value & !tag;
                if pointer >= start {
                    let physical = address(pointer)?;
                    ensure!(physical < 0x8000_0000, "tier0 data relocation exceeds address space");
                    let relocated = physical | (value & tag);
                    if relocated != value { word.copy_from_slice(&relocated.to_le_bytes()); }
                }
                at += delta;
            }
        }
        Ok(())
    }
}

/// Which relocations keep their words where a unit is linked: its data
/// pointers (placed at the address it was compiled for, no aliased name) and
/// its code indices (code table at the base it was compiled for).
#[derive(Clone, Copy, Default)]
pub(crate) struct Keeps {
    pub data: bool,
    pub code: bool,
}

// Link planning consumes complete compact runs. Decode their endpoints here,
// as validation does, rather than materializing the per-word iterator's state
// and nested Result/Option values for every token. This also keeps its hot
// loop independent of the generic iterator's LLVM inlining decisions.
fn plan_compact(mut bytes: &[u8], data_len: usize, keeps: Keeps) -> Result<Vec<(u32, i64, u32, u32)>> {
    let mut runs = Vec::new();
    if bytes.is_empty() { return Ok(runs); }
    let limit = data_len.checked_sub(4).context("tier0 relocation outside data")?
        .min(u32::MAX as usize) as i64;
    let mut at = 0_i64;
    while !bytes.is_empty() {
        let token = read_varint(&mut bytes)?;
        let zigzag = token >> 3;
        let delta = (zigzag >> 1) as i64 ^ -((zigzag & 1) as i64);
        // A six-byte varint's delta plus a checked u32 address fits i64.
        at += delta;
        ensure!(at >= 0 && at <= limit, "tier0 relocation outside data");
        let first = at as u32;
        let count = if token & 1 == 0 { 1 } else {
            u32::try_from(read_varint(&mut bytes)?)?.checked_add(3)
                .context("tier0 relocation run overflow")?
        };
        if count != 1 {
            at = delta.checked_mul(i64::from(count - 1)).and_then(|distance| at.checked_add(distance))
                .context("tier0 relocation address overflow")?;
            ensure!(at >= 0 && at <= limit, "tier0 relocation outside data");
        }
        let mask = [0, 0x8000_0000, 1, 2][((token >> 1) & 3) as usize];
        if !((mask == 1 && keeps.code) || ((mask == 0 || mask == 0x8000_0000) && keeps.data)) {
            runs.push((first, if count == 1 { 0 } else { delta }, mask, count));
        }
    }
    Ok(runs)
}

// Validation consumes only addresses: do not expand kinds, iterator results,
// or individual elements of a run just to check the immutable section.
fn validate_compact(mut bytes: &[u8], data_len: usize) -> Result<()> {
    if bytes.is_empty() { return Ok(()); }
    let limit = data_len.checked_sub(4).context("tier0 relocation outside data")?
        .min(u32::MAX as usize) as i64;
    let mut at = 0_i64;
    while !bytes.is_empty() {
        let token = read_varint(&mut bytes)?;
        let zigzag = token >> 3;
        let delta = (zigzag >> 1) as i64 ^ -((zigzag & 1) as i64);
        // Varints are at most 42 bits, so adding a delta to a previously
        // checked u32 address cannot overflow i64.
        at += delta;
        ensure!(at >= 0 && at <= limit, "tier0 relocation outside data");
        if token & 1 != 0 {
            let count = u32::try_from(read_varint(&mut bytes)?)?.checked_add(3)
                .context("tier0 relocation run overflow")?;
            at = delta.checked_mul(i64::from(count - 1)).and_then(|distance| at.checked_add(distance))
                .context("tier0 relocation address overflow")?;
            ensure!(at >= 0 && at <= limit, "tier0 relocation outside data");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wire(records: &[(usize, u32)]) -> Vec<u8> {
        let mut module = WatModule::new();
        module.unit_data_relocations = records.to_vec().into();
        let mut wasm = b"\0asm\x01\0\0\0".to_vec();
        append(&mut wasm, &module, 0, &[], Some((0, 0))).unwrap();
        wasm
    }

    #[test]
    fn old_opcode_directory_is_rejected_before_placement() {
        let mut wasm = wire(&[]);
        let at = wasm.windows(SECTION.len()).position(|name| name == SECTION.as_bytes()).unwrap();
        for old in [b'1', b'2', b'3'] {
            wasm[at + SECTION.len() - 1] = old;
            assert!(Data::read(&wasm).err().unwrap().to_string().contains("incompatible tier0 bytecode"));
        }
    }

    #[test]
    fn relocation_varints_match_wasm_encoder_at_boundaries() {
        use wasm_encoder::Encode;
        for shift in [0, 7, 14, 21, 28, 35] {
            for value in [(1_u64 << shift) - 1, 1_u64 << shift, (1_u64 << shift) + 1] {
                let mut expected = Vec::new();
                value.encode(&mut expected);
                let mut actual = Vec::new();
                varint(value, &mut actual);
                assert_eq!(actual, expected, "{value}");
                assert_eq!(read_varint(&mut actual.as_slice()).unwrap(), value);
            }
        }
        // Wasm permits padded section lengths, including empty relocation sets.
        for records in [vec![], vec![(0, 0)], (0..10000).map(|i| (i * 4, 0)).collect()] {
            for payload in wasmparser::Parser::new(0).parse_all(&wire(&records)) { payload.unwrap(); }
        }
    }

    #[test]
    fn compact_wire_runs_full_width_and_unordered_addresses() {
        let mut records = vec![(u32::MAX as usize, 0), (0, 2), (3, 1), (3, 0x8000_0000)];
        records.extend((1..10001).map(|i| (3 + i * 4, 0)));
        records.extend([(7, 2), (7, 2), (7, 2), (7, 2), (2, 1), (1, 1)]);
        let wasm = wire(&records);
        assert!(wasm.len() < 100, "regular strides should encode as runs");
        let parsed = Data::read(&wasm).unwrap().unwrap();
        let decoded = parsed.records(&wasm).unwrap().collect::<Result<Vec<_>>>().unwrap();
        assert_eq!(decoded, records.iter().map(|&(at, kind)| (at as u32, kind)).collect::<Vec<_>>());
        assert!(parsed.validate(&wasm, &[0; 16], 0).is_err());
    }

    #[test]
    fn compact_validation_checks_stride_endpoints() {
        for addresses in [vec![0, 4, 8, 12], vec![12, 8, 4, 0], vec![3; 100]] {
            let records: Vec<_> = addresses.into_iter().map(|at| (at, 0)).collect();
            let wasm = wire(&records);
            let parsed = Data::read(&wasm).unwrap().unwrap();
            parsed.validate(&wasm, &[0; 16], 0).unwrap();
            assert!(parsed.validate(&wasm, &[0; 6], 0).is_err());
        }
        // Positive/negative endpoint overflow, including a product beyond i64.
        for (delta, count) in [(4_i64, u32::MAX), (-4, 3), (i64::from(u32::MAX), u32::MAX)] {
            let mut wasm = wire(&[]);
            let mut encoded = Vec::new();
            let token = (((delta << 1) ^ (delta >> 63)) as u64) << 3;
            emit_run(token, count, &mut encoded);
            let start = wasm.len();
            wasm.extend_from_slice(&encoded);
            let parsed = Data { directory: 0, count: 0, relocations: start..wasm.len(), compact: true };
            assert!(parsed.validate(&wasm, &[0; 16], 0).is_err());
            assert!(parsed.plan(&wasm, 16, Keeps { data: true, code: true }).is_err());
        }
        // Descending compact records still reject an address before data_start.
        let mut module = WatModule::new();
        module.unit_data_relocations = vec![(112, 0), (108, 0), (104, 0), (100, 0), (96, 0)].into();
        assert!(append(&mut Vec::new(), &module, 100, &[], Some((100, 0))).is_err());
    }

    #[test]
    fn compact_wire_linking_matches_legacy() {
        for records in [vec![(1, 2); 4], vec![(1, 2), (5, 2), (9, 2), (13, 2)],
            vec![(13, 2), (9, 2), (5, 2), (1, 2)]] {
            let wasm = wire(&records);
            let parsed = Data::read(&wasm).unwrap().unwrap();
            let mut data = [0; 17];
            parsed.validate(&wasm, &data, 0).unwrap();
            parsed.bind_namespace(&wasm, &mut data, 42).unwrap();
            for (at, _) in records { assert_eq!(&data[at..at + 4], &42_u32.to_le_bytes()); }
            assert!(parsed.validate(&wasm, &[0; 4], 0).is_err());
        }
        // Run dispatch must preserve per-word order: repeated and overlapping
        // words observe earlier writes, and descending runs retain their order.
        for kind in [0, 0x8000_0000, 1, 2] {
            for offsets in [[1, 1, 1, 1], [1, 2, 3, 4], [13, 9, 5, 1]] {
                let mut module = WatModule::new();
                module.unit_data_relocations = offsets.map(|at| (at, kind)).to_vec().into();
                let mut compact = b"\0asm\x01\0\0\0".to_vec();
                let mut legacy = compact.clone();
                append(&mut compact, &module, 0, &[], Some((0, 0))).unwrap();
                legacy_append(&mut legacy, &module, 0, &[], Some((0, 0))).unwrap();
                let mut results = Vec::new();
                for wasm in [compact, legacy] {
                    let parsed = Data::read(&wasm).unwrap().unwrap();
                    let mut data = [0; 17];
                    let calls = std::cell::RefCell::new(Vec::new());
                    parsed.validate(&wasm, &data, 0).unwrap();
                    parsed.relocate(&wasm, &mut data, 0, 0, 1, 42, Keeps::default(), |value| {
                        calls.borrow_mut().push(value);
                        Ok(value + 1)
                    }).unwrap();
                    let mut planned = [0; 17];
                    let planned_calls = std::cell::RefCell::new(Vec::new());
                    let runs = parsed.plan(&wasm, planned.len(), Keeps::default()).unwrap();
                    parsed.apply(&runs, &mut planned, 0, 0, 1, 42, |value| {
                        planned_calls.borrow_mut().push(value);
                        Ok(value + 1)
                    }).unwrap();
                    assert_eq!(planned, data);
                    assert_eq!(*planned_calls.borrow(), *calls.borrow());
                    results.push((data, calls.into_inner()));
                }
                assert_eq!(results[0], results[1], "kind={kind}, offsets={offsets:?}");
                if kind == 0 || kind == 0x8000_0000 {
                    assert_eq!(results[0].1.len(), offsets.len());
                }
            }
        }
        let mut module = WatModule::new();
        module.unit_data_relocations = vec![(1, 0), (5, 0x8000_0000), (9, 1), (13, 2), (17, 0)].into();
        let mut data = vec![0; 24];
        for (at, value) in [(1, 104_u32), (5, 0x8000_0068), (9, 22), (13, 0), (17, 4)] {
            data[at..at+4].copy_from_slice(&value.to_le_bytes());
        }
        let mut compact = b"\0asm\x01\0\0\0".to_vec();
        let mut legacy = compact.clone();
        append(&mut compact, &module, 0, &[], Some((0, 0))).unwrap();
        legacy_append(&mut legacy, &module, 0, &[], Some((0, 0))).unwrap();
        let mut results = Vec::new();
        for wasm in [compact, legacy] {
            let parsed = Data::read(&wasm).unwrap().unwrap();
            parsed.validate(&wasm, &data, 0).unwrap();
            let mut bound = data.clone();
            parsed.bind_namespace(&wasm, &mut bound, 42).unwrap();
            assert_eq!(u32::from_le_bytes(bound[13..17].try_into().unwrap()), 42);
            // The link planner uses a separate compact decoder. Its output
            // must apply exactly like the legacy/per-word relocation oracle.
            let mut planned = bound.clone();
            let runs = parsed.plan(&wasm, planned.len(), Keeps::default()).unwrap();
            parsed.apply(&runs, &mut planned, 100, 20, 50, 42, |value| Ok(value + 1000)).unwrap();
            parsed.relocate(&wasm, &mut bound, 100, 20, 50, 42, Keeps::default(), |value| Ok(value + 1000)).unwrap();
            assert_eq!(planned, bound);
            // Where nothing moves, skipping the kept runs gives the walk's
            // result; a kept run outside the data still fails.
            let (mut walked, mut kept) = (data.clone(), data.clone());
            parsed.relocate(&wasm, &mut walked, 100, 20, 20, 42, Keeps::default(), Ok).unwrap();
            parsed.relocate(&wasm, &mut kept, 100, 20, 20, 42, Keeps { data: true, code: true }, |_| panic!("kept data is not relocated")).unwrap();
            assert_eq!(walked, kept);
            assert!(parsed.plan(&wasm, data.len(), Keeps { data: true, code: true }).unwrap()
                .iter().all(|(_, _, mask, _)| *mask == 2));
            assert!(parsed.plan(&wasm, 12, Keeps { data: true, code: true }).is_err());
            assert!(parsed.relocate(&wasm, &mut kept[..12].to_vec(), 100, 20, 20, 42, Keeps { data: true, code: true }, Ok).is_err());
            results.push(bound);
        }
        assert_eq!(results[0], results[1]);
        for (at, expected) in [(1, 1104_u32), (5, 0x8000_0450), (9, 52), (13, 42), (17, 4)] {
            assert_eq!(u32::from_le_bytes(results[0][at..at+4].try_into().unwrap()), expected);
        }
    }

    #[test]
    fn compact_wire_rejects_malformed_records() {
        for bytes in [vec![128], vec![255; 6], vec![1], vec![1, 255, 255, 255, 255, 31], vec![8]] {
            let mut records = Records { bytes: &bytes, compact: true, at: 0, delta: 0, kind: 0, remaining: 0 };
            assert!(records.next().unwrap().is_err(), "{bytes:?}");
            assert!(records.next().is_none());
            assert!(validate_compact(&bytes, 64).is_err());
            assert!(plan_compact(&bytes, 64, Keeps::default()).is_err());
        }
        // Valid first operands cannot hide a later run address overflow.
        for (token, count) in [(32, u32::MAX), (24, 3)] {
            let mut bytes = Vec::new();
            emit_run(token, count, &mut bytes);
            let mut records = Records { bytes: &bytes, compact: true, at: 0, delta: 0, kind: 0, remaining: 0 };
            assert!(records.next_run().is_err());
            assert!(validate_compact(&bytes, 64).is_err());
            assert!(plan_compact(&bytes, 64, Keeps::default()).is_err());
        }
        let mut bytes = vec![64]; // first address 4
        emit_run(8, 6, &mut bytes); // descending through zero
        let mut records = Records { bytes: &bytes, compact: true, at: 0, delta: 0, kind: 0, remaining: 0 };
        assert!(records.next_run().unwrap().is_some());
        assert!(records.next_run().is_err());
        assert!(validate_compact(&bytes, 64).is_err());
        assert!(plan_compact(&bytes, 64, Keeps::default()).is_err());
        let mut wasm = wire(&[]);
        let duplicate = wire(&[]);
        wasm.extend_from_slice(&duplicate[8..]);
        assert!(Data::read(&wasm).is_err());
    }

    #[test]
    fn compact_relocations_preserve_addresses_kinds_and_encoding() {
        use tarnik_ast::DataRelocations;
        let masks = [0, 0x8000_0000, 1, 2];
        let records: Vec<_> = (0..4097).map(|i| (100 + i * 7, masks[i % 4])).collect();
        let mut compact = DataRelocations::default();
        compact.reserve_exact(records.len() + 2);
        compact.extend(records.iter().copied());
        compact.push(((1 << 30) - 1, 2));
        let mut expected = records;
        expected.push(((1 << 30) - 1, 2));
        assert!(matches!(compact, DataRelocations::Compact(_)));
        assert_eq!(compact.iter().len(), expected.len());
        assert_eq!(compact.iter().collect::<Vec<_>>(), expected);
        assert_eq!(compact, DataRelocations::Wide(expected.clone()));
        let mut module = WatModule::new();
        module.unit_data_relocations = compact.clone();
        let mut actual = Vec::new();
        append(&mut actual, &module, 100, &[], Some((200, 0))).unwrap();
        module.unit_data_relocations = DataRelocations::Wide(expected.clone());
        let mut wide_bytes = Vec::new();
        append(&mut wide_bytes, &module, 100, &[], Some((200, 0))).unwrap();
        assert_eq!(actual, wide_bytes);
        // Promotion preserves preceding compact words and never truncates a
        // large address or a mask the encoder still needs to reject.
        for record in [(1 << 30, 0), (100, 3), (usize::MAX, 1)] {
            let mut promoted = compact.clone();
            promoted.push(record);
            assert!(matches!(promoted, DataRelocations::Wide(_)));
            let mut expected = expected.clone();
            expected.push(record);
            assert_eq!(promoted.iter().collect::<Vec<_>>(), expected);
        }
        if usize::BITS > 32 {
            module.unit_data_relocations.push((usize::MAX, 0));
            assert!(append(&mut Vec::new(), &module, 100, &[], Some((200, 0))).is_err());
        }
    }

fn legacy_append(wasm: &mut Vec<u8>, module: &WatModule, start: u32, names: &[(u32, Vec<u8>)], directory: Option<(usize, usize)>) -> Result<()> {
    let Some((directory, count)) = directory else { return Ok(()) };
    use wasm_encoder::Encode;
    use foldhash::{HashSet, HashMap, HashMapExt};
    let mut bytes = Vec::with_capacity(8 + module.unit_data_relocations.len() * 8);
    bytes.extend(u32::try_from(directory)?.checked_sub(start).context("tier0 directory precedes data")?.to_le_bytes());
    bytes.extend(u32::try_from(count)?.to_le_bytes());
    for (at, mask) in module.unit_data_relocations.iter() {
        bytes.extend(u32::try_from(at)?.checked_sub(start).context("tier0 relocation precedes data")?.to_le_bytes());
        bytes.extend(mask.to_le_bytes());
    }
    let wanted: HashSet<_> = names.iter().map(|&(at, _)| at).collect();
    let mut uses = HashMap::<u32, bool>::new();
    for &(at, value) in &module.unit_name_uses {
        if wanted.contains(&at) { uses.entry(at).and_modify(|only_value| *only_value &= value).or_insert(value); }
    }
    wasm.push(0);
    wasm_encoder::CustomSection { name: FIXED_SECTION.into(), data: bytes.into() }.encode(wasm);
    if !uses.is_empty() {
        let mut uses: Vec<_> = uses.into_iter().collect();
        uses.sort_unstable_by_key(|&(at, _)| at);
        let mut bytes = Vec::with_capacity(uses.len() * 5);
        for (at, value) in uses { bytes.extend(at.to_le_bytes()); bytes.push(u8::from(value)); }
        wasm.push(0);
        wasm_encoder::CustomSection { name: NAMES_SECTION.into(), data: bytes.into() }.encode(wasm);
    }
    Ok(())
}

    #[test]
    fn compact_sections_match_legacy_records() {
        for names in [
            vec![(100, vec![]), (104, vec![1, 0]), (112, vec![2, 0]), (120, vec![3, 0])],
            vec![(140, vec![1, 0]), (100, vec![]), (180, vec![2, 0]), (120, vec![3, 0])],
            vec![(100, vec![]), (101, vec![1, 0]), (1000000, vec![2, 0])],
            vec![(100, vec![]), (100, vec![1, 0])],
            vec![(100, vec![]), (104, vec![]), (120, vec![]), (1000000, vec![])],
            vec![(u32::MAX - 7, vec![]), (u32::MAX - 3, vec![])],
        ] {
            for uses in [vec![], vec![(104, true)], vec![(104, true), (100, false), (104, false), (120, true), (101, false), (108, true), (1000000, true), (u32::MAX - 3, false), (999, false)]] {
                let mut module = WatModule::new();
                module.unit_name_uses.extend(uses);
                module.unit_data_relocations = vec![(100, 0), (132, 0x8000_0000), (148, 1), (164, 2)].into();
                let mut actual = b"\0asm\x01\0\0\0".to_vec();
                let mut expected = actual.clone();
                append(&mut actual, &module, 100, &names, Some((200, 9))).unwrap();
                legacy_append(&mut expected, &module, 100, &names, Some((200, 9))).unwrap();
                let name_section = |wasm: &[u8]| {
                    wasmparser::Parser::new(0).parse_all(wasm).find_map(|payload| {
                        if let wasmparser::Payload::CustomSection(section) = payload.unwrap() {
                            if section.name() == NAMES_SECTION { return Some(section.data().to_vec()); }
                        }
                        None
                    })
                };
                assert_eq!(name_section(&actual), name_section(&expected));
                let legacy = Data::read(&expected).unwrap().unwrap();
                let compact = Data::read(&actual).unwrap().unwrap();
                assert_eq!(compact.records(&actual).unwrap().collect::<Result<Vec<_>>>().unwrap(),
                    legacy.records(&expected).unwrap().collect::<Result<Vec<_>>>().unwrap());
                let parsed = Data::read(&actual).unwrap().unwrap();
                assert_eq!((parsed.directory, parsed.count), (100, 9));
            }
        }
    }
}
