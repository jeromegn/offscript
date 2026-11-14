//! Optional source-scoped identities supplied by content-addressing embedders.
use crate::runtime_cache::FileStore;
use sha2::{Digest, Sha256};

/// Accepted collision-resistant source digest algorithms. SHA-256 is exactly
/// 32 bytes over the UTF-8 bytes actually passed to compilation, after any
/// rewriting, decoding or prefix insertion. This is not a URL/cache validator.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum SourceDigestAlgorithm { Sha256 }

/// A source digest, never a textual cache key or weak file validator.
///
/// The engine does not blindly execute a record selected by this value. A
/// cached identity hint also contains the complete original source and is
/// byte-compared before its engine-computed executable identity is reused.
/// A mistaken digest can therefore cost reuse, but cannot select other code.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SourceIdentity { algorithm: SourceDigestAlgorithm, digest: [u8; 32] }
impl SourceIdentity {
    pub const fn new(algorithm: SourceDigestAlgorithm, digest: [u8; 32]) -> Self {
        Self { algorithm, digest }
    }
    pub(crate) fn key_parts(self) -> (u8, [u8;32]) { (self.algorithm_tag(), self.digest) }
    fn algorithm_tag(self) -> u8 { match self.algorithm { SourceDigestAlgorithm::Sha256 => 1 } }
}

const MAGIC: &[u8; 8] = b"fsid1\0\0\0";
const HEADER: usize = 8 + 32 + 1 + 32 + 32 + 8;

/// Hints are atomically published, private immutable cache records. The source
/// and its ORIGINAL engine-computed SHA-256/config identity are in one inode,
/// so writers with an accidentally reused digest cannot mix source/code pairs.
/// Actual Wasm/native/body artifacts keep their original strong key family.
pub(crate) fn resolve(
    files: Option<&FileStore>, scope: Option<&str>, source: &str, supplied: Option<SourceIdentity>,
    configuration: [u8; 32], compute: impl FnOnce() -> [u8; 32],
) -> [u8; 32] {
    let Some(supplied) = supplied else { return compute(); };
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ENABLED.get_or_init(|| std::env::var("FERROSCRIPT_SOURCE_IDENTITY").as_deref() != Ok("0")) {
        return compute();
    }
    let (Some(files), Some(scope)) = (files, scope) else { return compute(); };
    if source.len() as u64 > crate::units::LAZY_DESCRIPTOR_LIMIT { return compute(); }
    let mut key = Sha256::new();
    key.update(b"ferroscript source identity hint v1\0"); key.update(configuration);
    key.update([supplied.algorithm_tag()]); key.update(supplied.digest);
    key.update((source.len() as u64).to_le_bytes());
    let name = format!("unit-{scope}-source-id-v1-{:x}.source", key.finalize());
    let expected = (HEADER as u64) + source.len() as u64;
    if let Some(stored) = files.bytes(&name, expected) {
        if let Some(view) = stored.map() {
            if let Some(identity) = validated(view.as_ref(), source, supplied, configuration) { return identity; }
        }
    }
    let identity = compute();
    // Write directly: no second owned representation of the source. Publication
    // is after close/rename, and UNIT_BYTES bounds total retained disk hints.
    let _ = files.write_with(&name, |file| {
        use std::io::Write;
        file.write_all(MAGIC)?; file.write_all(&configuration)?;
        file.write_all(&[supplied.algorithm_tag()])?; file.write_all(&supplied.digest)?;
        file.write_all(&identity)?; file.write_all(&(source.len() as u64).to_le_bytes())?;
        file.write_all(source.as_bytes())?; Ok(())
    });
    identity
}
fn validated(bytes: &[u8], source: &str, supplied: SourceIdentity, configuration: [u8; 32]) -> Option<[u8; 32]> {
    if bytes.len() != HEADER.checked_add(source.len())? || bytes.get(..8)? != MAGIC
        || bytes.get(8..40)? != configuration || *bytes.get(40)? != supplied.algorithm_tag()
        || bytes.get(41..73)? != supplied.digest
        || u64::from_le_bytes(bytes.get(105..113)?.try_into().ok()?) != source.len() as u64
        || bytes.get(HEADER..)? != source.as_bytes() { return None; }
    bytes.get(73..105)?.try_into().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn supplied_digest_is_only_an_index_and_wrong_or_partial_records_miss() {
        let root = std::env::current_dir().unwrap().join("target")
            .join(format!("source-identity-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let files = FileStore::for_test(&root).unwrap();
        let supplied = SourceIdentity::new(SourceDigestAlgorithm::Sha256, [7;32]);
        let configuration = [9;32];
        let first = "console.log('é first');"; let second = "console.log('é other');";
        assert_eq!(first.len(), second.len());
        assert_eq!(resolve(Some(&files), Some("hint-test"), first, Some(supplied), configuration, || [1;32]), [1;32]);
        assert_eq!(resolve(Some(&files), Some("hint-test"), first, Some(supplied), configuration, || panic!("hash repeated")), [1;32]);
        assert_eq!(resolve(Some(&files), Some("hint-test"), second, Some(supplied), configuration, || [2;32]), [2;32]);
        assert_eq!(resolve(Some(&files), Some("hint-test"), first, Some(supplied), configuration, || [1;32]), [1;32]);
        let path = std::fs::read_dir(root.join("runtimes")).unwrap().next().unwrap().unwrap().path();
        let wire = std::fs::read(path).unwrap();
        for end in 0..wire.len() { assert!(validated(&wire[..end], first, supplied, configuration).is_none()); }
        assert!(validated(&wire, second, supplied, configuration).is_none());
        assert!(validated(&wire, first, supplied, [8;32]).is_none());
        assert!(validated(&wire, first, SourceIdentity::new(SourceDigestAlgorithm::Sha256, [8;32]), configuration).is_none());
        std::fs::remove_dir_all(root).unwrap();
    }
}
