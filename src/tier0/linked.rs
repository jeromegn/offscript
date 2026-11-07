//! Compiler-recorded raw-data addresses. Cached bytes stay immutable; linking
//! patches only the new Store's copy, without decoding the bytecode stream.
use anyhow::{Context, Result, ensure};
use tarnik_ast::WatModule;
use foldhash::HashMap;
pub(crate) const NAMES_SECTION: &str = "ferroscript.tier0.names.v1";
const SECTION: &str = "ferroscript.tier0.link.v1";

pub(crate) struct Data {
    pub directory: u32,
    pub count: u32,
    relocations: std::ops::Range<usize>,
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
    // One table replaces the wanted set and the separately growing use map.
    // 0 = unused, 1 = value only, 2/3 = at least one property/binding key use.
    let mut flags: HashMap<u32, u8> = names.iter().map(|&(at, _)| (at, 0)).collect();
    for &(at, value) in &module.unit_name_uses {
        if let Some(flags) = flags.get_mut(&at) { *flags |= if value { 1 } else { 2 }; }
    }
    let mut uses: Vec<_> = flags.into_iter().filter(|(_, flags)| *flags != 0).collect();
    uses.sort_unstable_by_key(|&(at, _)| at);
    let payload = 8 + module.unit_data_relocations.len() * 8;
    wasm.reserve(payload + uses.len() * 5 + SECTION.len() + NAMES_SECTION.len() + 14);
    section_header(wasm, SECTION, payload)?;
    wasm.extend(u32::try_from(directory)?.checked_sub(start).context("tier0 directory precedes data")?.to_le_bytes());
    wasm.extend(u32::try_from(count)?.to_le_bytes());
    for (at, mask) in module.unit_data_relocations.iter() {
        wasm.extend(u32::try_from(at)?.checked_sub(start).context("tier0 relocation precedes data")?.to_le_bytes());
        wasm.extend(mask.to_le_bytes());
    }
    if !uses.is_empty() {
        section_header(wasm, NAMES_SECTION, uses.len() * 5)?;
        for (at, flags) in uses { wasm.extend(at.to_le_bytes()); wasm.push(u8::from(flags == 1)); }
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

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn streamed_sections_match_legacy_bytes() {
        let names = vec![(140, vec![1, 0]), (100, vec![]), (180, vec![2, 0]), (120, vec![3, 0])];
        for uses in [vec![], vec![(140, true)], vec![(140, true), (100, false), (140, false), (120, true), (999, false)]] {
            let mut module = WatModule::new();
            module.unit_name_uses = uses;
            module.unit_data_relocations = vec![(100, 0), (132, 0x8000_0000), (148, 1), (164, 2)].into();
            let mut actual = b"\0asm\x01\0\0\0".to_vec();
            let mut expected = actual.clone();
            append(&mut actual, &module, 100, &names, Some((200, 9))).unwrap();
            legacy_append(&mut expected, &module, 100, &names, Some((200, 9))).unwrap();
            assert_eq!(actual, expected);
            let parsed = Data::read(&actual).unwrap().unwrap();
            assert_eq!((parsed.directory, parsed.count), (100, 9));
        }
    }
}
