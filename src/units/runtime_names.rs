//! A source-free, compact index over the manifest's existing hex name bytes.
//! Direct bytecode preparation does not need a decoded Vec/HashMap entry for
//! every runtime string. Native lowering retains its ordinary owned-map path.
use super::*;

#[derive(Debug)]
struct Entry {
    hash: u64,
    at: u32,
    index: u32,
}
#[derive(Debug)]
struct Index(Vec<Entry>);
fn hash(content: &[u8]) -> u64 {
    use std::hash::BuildHasher;
    foldhash::fast::FixedState::with_seed(0x6e61_6d65_696e_6465).hash_one(content)
}
fn digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}
impl Index {
    fn new(names: &[(u32, u32)], text: &str) -> Result<Self> {
        let text = text.as_bytes();
        let mut at = 0usize;
        let mut entries = Vec::with_capacity(names.len());
        let mut small = [0u8; 256];
        let mut large = Vec::new();
        for (index, &(_, length)) in names.iter().enumerate() {
            let encoded = (length as usize).checked_mul(2).context("runtime name table overflow")?;
            let end = at.checked_add(encoded).context("runtime name table overflow")?;
            let bytes = text.get(at..end).context("runtime name table")?;
            let decoded = if length as usize <= small.len() { &mut small[..length as usize] }
                else { large.resize(length as usize, 0); &mut large[..] };
            for (pair, byte) in bytes.chunks_exact(2).zip(decoded.iter_mut()) {
                let high = digit(pair[0]).context("invalid hex")?;
                let low = digit(pair[1]).context("invalid hex")?;
                *byte = high << 4 | low;
            }
            let hash = hash(decoded);
            entries.push(Entry { hash, at: u32::try_from(at)?, index: u32::try_from(index)? });
            at = end;
        }
        ensure!(at == text.len(), "runtime name table");
        // DataOffsets::insert retains the last offset of duplicate content.
        entries.sort_unstable_by_key(|entry| (entry.hash, std::cmp::Reverse(entry.index)));
        Ok(Self(entries))
    }
    fn get(&self, names: &[(u32, u32)], text: &str, content: &[u8]) -> Option<usize> {
        let hash = hash(content);
        let start = self.0.partition_point(|entry| entry.hash < hash);
        for entry in self.0[start..].iter().take_while(|entry| entry.hash == hash) {
            let (offset, length) = names[entry.index as usize];
            if length as usize != content.len() { continue; }
            let hex = &text.as_bytes()[entry.at as usize..entry.at as usize + content.len() * 2];
            if hex.chunks_exact(2).zip(content).all(|(pair, byte)| {
                (digit(pair[0]).unwrap() << 4 | digit(pair[1]).unwrap()) == *byte
            }) { return Some(offset as usize); }
        }
        None
    }
}

#[derive(Debug)]
pub(super) struct Names {
    manifest: std::sync::Arc<Manifest>,
    index: Index,
}
impl Names {
    pub(super) fn new(manifest: std::sync::Arc<Manifest>) -> Result<Self> {
        let index = Index::new(&manifest.names, &manifest.name_bytes)?;
        Ok(Self { manifest, index })
    }
}
impl tarnik_ast::SharedDataLookup for Names {
    fn offset(&self, content: &[u8]) -> Option<usize> {
        self.index.get(&self.manifest.names, &self.manifest.name_bytes, content)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compact_runtime_names_match_the_owned_native_view() {
        crate::units::on_compiler_thread(|| -> Result<()> {
            let runtime = crate::units::runtime_metadata(Variant::Script, Default::default())?;
            let compact = Names::new(runtime.manifest.clone())?;
            let owned = runtime.names()?;
            for (bytes, offset) in owned.iter() {
                assert_eq!(tarnik_ast::SharedDataLookup::offset(&compact, bytes), Some(*offset));
            }
            eprintln!("runtime names: {} entries, {} owned key bytes, {} owned map capacity; compact {} bytes ({} bytes/entry)",
                owned.len(), owned.keys().map(Vec::capacity).sum::<usize>(), owned.capacity(),
                compact.index.0.capacity() * std::mem::size_of::<Entry>(), std::mem::size_of::<Entry>());
            Ok(())
        }).unwrap();
    }
    #[test]
    fn compact_names_preserve_duplicates_collisions_and_exact_bytes() {
        let names = [(10, 0), (20, 2), (30, 2), (40, 2), (50, 0)];
        let text = "610062006100";
        let mut index = Index::new(&names, text).unwrap();
        assert_eq!(index.get(&names, text, b""), Some(50));
        assert_eq!(index.get(&names, text, b"a\0"), Some(40));
        assert_eq!(index.get(&names, text, b"b\0"), Some(30));
        assert_eq!(index.get(&names, text, b"a"), None);
        assert_eq!(index.get(&names, text, b"c\0"), None);
        // Force a collision so that full byte comparison is exercised.
        let wrong = index.0.iter_mut().find(|entry| entry.index == 2).unwrap();
        wrong.hash = hash(b"c\0");
        index.0.sort_unstable_by_key(|entry| (entry.hash, std::cmp::Reverse(entry.index)));
        assert_eq!(index.get(&names, text, b"a\0"), Some(40));
        assert_eq!(index.get(&names, text, b"c\0"), None);
    }
    #[test]
    fn compact_names_keep_overlay_precedence_and_clone_independence() {
        #[derive(Debug)]
        struct Source;
        impl tarnik_ast::SharedDataLookup for Source {
            fn offset(&self, content: &[u8]) -> Option<usize> { (content == b"name").then_some(30) }
        }
        let mut module = WatModule::new();
        module.shared_data_lookups.push(std::sync::Arc::new(Source));
        assert_eq!(module.data_offset_of(b"name"), Some(30));
        module.shared_data_offsets.push(std::sync::Arc::new([(b"name".to_vec(), 20)].into_iter().collect()));
        assert_eq!(module.data_offset_of(b"name"), Some(20));
        module.data_offsets.insert(b"name".to_vec(), 10);
        assert_eq!(module.data_offset_of(b"name"), Some(10));
        let mut fork = module.clone();
        fork.data_offsets.remove(b"name".as_slice());
        fork.shared_data_offsets.clear();
        assert_eq!(fork.data_offset_of(b"name"), Some(30));
        assert_eq!(module.data_offset_of(b"name"), Some(10));
        assert_eq!(fork.data_offset_of(b"missing"), None);
    }
    #[test]
    fn compact_names_reject_malformed_tables() {
        assert!(Index::new(&[(0, 1)], "a").is_err());
        assert!(Index::new(&[(0, 1)], "gg").is_err());
        assert!(Index::new(&[], "00").is_err());
        assert_eq!(Index::new(&[(7, 1)], "aF").unwrap().get(&[(7, 1)], "aF", &[0xaf]), Some(7));
    }
}
