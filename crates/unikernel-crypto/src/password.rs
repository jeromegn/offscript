//! One bounded PBKDF2-HMAC-SHA256 block for native wasm32 applications.

mod sha256;

use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

/// Return 0 for success, 1 for an unknown operation, 2 for invalid memory,
/// 3 for unsupported cost/length and 9 for a password mismatch. Mode 0
/// derives into `key`. Mode 1 compares against it without exposing the result.
/// All addresses are unsigned wasm32 offsets in the calling module.
pub fn pbkdf2_sha256(
    memory: &mut [u8],
    mode: u32,
    password: (u32, u32),
    salt: (u32, u32),
    rounds: u32,
    key: u32,
) -> i32 {
    if mode > 1 {
        return 1;
    }
    // One invocation occupies the vCPU until it returns. Bound both the
    // input and the work. Larger requests can use the Wasm implementation.
    if !(1..=1_000_000).contains(&rounds) || password.1 > 4096 || salt.1 > 4096 {
        return 3;
    }
    let read = |(offset, len): (u32, u32)| memory.get(offset as usize..)?.get(..len as usize);
    let (Some(password), Some(salt), Some(expected)) =
        (read(password), read(salt), read((key, 32)))
    else {
        return 2;
    };
    let mut derived = Zeroizing::new([0u8; 32]);
    pbkdf2::pbkdf2_hmac::<sha256::Sha256>(password, salt, rounds, &mut *derived);
    if mode == 1 {
        return if bool::from(derived[..].ct_eq(expected)) {
            0
        } else {
            9
        };
    }
    // Inputs are no longer borrowed. Overlapping output is valid.
    memory[key as usize..][..32].copy_from_slice(&*derived);
    0
}
