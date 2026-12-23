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
