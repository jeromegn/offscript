//! Compiler-recorded raw-data addresses. Cached bytes stay immutable; linking
//! patches only the new Store's copy, without decoding the bytecode stream.
use anyhow::{Context, Result, ensure};
use tarnik_ast::WatModule;
use foldhash::{HashMap, HashMapExt, HashSet};
pub(crate) const NAMES_SECTION: &str = "ferroscript.tier0.names.v1";
const SECTION: &str = "ferroscript.tier0.link.v1";

pub(crate) struct Data {
    pub directory: u32,
    pub count: u32,
    relocations: std::ops::Range<usize>,
}

pub(crate) fn append(wasm: &mut Vec<u8>, module: &WatModule, start: u32, names: &[(u32, Vec<u8>)], directory: Option<(usize, usize)>) -> Result<()> {
    let Some((directory, count)) = directory else { return Ok(()) };
    use wasm_encoder::Encode;
    let mut bytes = Vec::with_capacity(8 + module.unit_data_relocations.len() * 8);
    bytes.extend(u32::try_from(directory)?.checked_sub(start).context("tier0 directory precedes data")?.to_le_bytes());
    bytes.extend(u32::try_from(count)?.to_le_bytes());
    for &(at, mask) in &module.unit_data_relocations {
        bytes.extend(u32::try_from(at)?.checked_sub(start).context("tier0 relocation precedes data")?.to_le_bytes());
        bytes.extend(mask.to_le_bytes());
    }
    let wanted: HashSet<_> = names.iter().map(|&(at, _)| at).collect();
    let mut uses = HashMap::<u32, bool>::new();
    for &(at, value) in &module.unit_name_uses {
        if wanted.contains(&at) { uses.entry(at).and_modify(|only_value| *only_value &= value).or_insert(value); }
    }
    wasm.push(0);
    wasm_encoder::CustomSection { name: SECTION.into(), data: bytes.into() }.encode(wasm);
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

impl Data {
    pub(crate) fn read(wasm: &[u8]) -> Result<Option<Self>> {
        let mut found = None;
        for payload in wasmparser::Parser::new(0).parse_all(wasm) {
            if let wasmparser::Payload::CustomSection(section) = payload? {
                if section.name() != SECTION { continue; }
                ensure!(found.is_none(), "duplicate tier0 link section");
                let bytes = section.data();
                ensure!(bytes.len() >= 8 && bytes.len() % 8 == 0, "invalid tier0 link section");
                let word = |at| u32::from_le_bytes(bytes[at..at+4].try_into().unwrap());
                let start = usize::try_from(section.data_offset())?;
                let relocations = start + 8..start + bytes.len();
                found = Some(Self { directory: word(0), count: word(4), relocations });
            }
        }
        Ok(found)
    }

    fn records<'a>(&self, wasm: &'a [u8]) -> Result<impl Iterator<Item = (u32, u32)> + 'a> {
        let bytes = wasm.get(self.relocations.clone()).context("tier0 relocation section missing")?;
        Ok(bytes.chunks_exact(8).map(|record| (
            u32::from_le_bytes(record[..4].try_into().unwrap()),
            u32::from_le_bytes(record[4..].try_into().unwrap()),
        )))
    }

    pub(crate) fn validate(&self, wasm: &[u8], data: &[u8], functions: usize) -> Result<()> {
        ensure!(self.count as usize == functions, "tier0 directory/descriptor count mismatch");
        ensure!((self.directory as usize).checked_add(self.count as usize * 4).is_some_and(|end| end <= data.len()), "tier0 directory outside data");
        for (at, mask) in self.records(wasm)? {
            ensure!(mask == 0 || mask == 0x8000_0000 || mask == 1 || mask == 2, "invalid tier0 relocation kind");
            ensure!((at as usize).checked_add(4).is_some_and(|end| end <= data.len()), "tier0 relocation outside data");
        }
        Ok(())
    }

    pub(crate) fn bind_namespace(&self, wasm: &[u8], data: &mut [u8], namespace: u32) -> Result<()> {
        for (at, kind) in self.records(wasm)? {
            if kind == 2 {
                data.get_mut(at as usize..at as usize + 4).context("tier0 namespace outside data")?.copy_from_slice(&namespace.to_le_bytes());
            }
        }
        Ok(())
    }

    pub(crate) fn relocate(&self, wasm: &[u8], data: &mut [u8], start: u32, code_base: u32, physical_code_base: u32, namespace: u32, address: impl Fn(u32) -> Result<u32>) -> Result<()> {
        for (at, mask) in self.records(wasm)? {
            ensure!(mask == 0 || mask == 0x8000_0000 || mask == 1 || mask == 2, "invalid tier0 relocation tag");
            let word = data.get_mut(at as usize..at as usize + 4).context("tier0 relocation outside data")?;
            let value = u32::from_le_bytes((&*word).try_into()?);
            if mask == 2 {
                word.copy_from_slice(&namespace.to_le_bytes());
                continue;
            }
            if mask == 1 {
                let index = value.checked_sub(code_base).and_then(|index| physical_code_base.checked_add(index)).context("tier0 code relocation overflow")?;
                word.copy_from_slice(&index.to_le_bytes());
                continue;
            }
            let tag = if mask == 0x8000_0000 { mask } else { 0 };
            let pointer = value & !tag;
            if pointer >= start {
                let physical = address(pointer)?;
                ensure!(physical < 0x8000_0000, "tier0 data relocation exceeds address space");
                word.copy_from_slice(&(physical | (value & tag)).to_le_bytes());
            }
        }
        Ok(())
    }
}
