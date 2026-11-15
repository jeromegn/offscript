use std::{env, path::PathBuf};
fn main() { generate_crypto_nonce_dispatch(); }
// Original dispatch generation: only library calls, no cryptographic operation.
fn generate_crypto_nonce_dispatch() {
    const MAX_IV_BYTES: usize = 32;
    std::fs::write(
        PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("web_crypto_gcm_limit.rs"),
        format!("pub(super) const MAX_IV_BYTES: usize = {MAX_IV_BYTES};\n"),
    )
    .unwrap();
    let mut source = String::from("match (key.len(), iv.len(), tag_bits) {\n");
    for (bytes, cipher) in [(16, "Aes128"), (24, "Aes192"), (32, "Aes256")] {
        for nonce in 1..=MAX_IV_BYTES {
            for tag in [4, 8, 12, 13, 14, 15, 16] {
                source.push_str(&format!("({bytes},{nonce},{}) => crypt_typed::<aes::{cipher},aes::cipher::consts::U{nonce},aes::cipher::consts::U{tag}>(key,decrypt,data,iv,aad,out,length,result_len),\n",tag*8));
            }
        }
    }
    source.push_str("_ => Err(30),\n}\n");
    std::fs::write(
        PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("web_crypto_gcm_dispatch.rs"),
        source,
    )
    .unwrap();
}
