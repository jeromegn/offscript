//! Native code is accepted only from a trusted Offscript publisher. The
//! package contains an exact Wasmtime serialization, the UTF-8 script, a
//! versioned footer with the native byte count and an HMAC over all three.

use anyhow::{Context, Result, ensure};
use hmac::{Hmac, Mac};
use rand::{RngCore, rngs::OsRng};
use sha2::Sha256;
use std::sync::Arc;
use wasmtime::{Engine, Module};

use crate::sandbox::error;

const MAGIC: &[u8; 8] = b"OSAPP\0\0\x01";
const FOOTER: usize = MAGIC.len() + size_of::<u32>();
const TAG: usize = 32;
const MAX_NATIVE_BYTES: usize = 256 << 20;

/// Authority to publish and load native apps. Keep this key in the trusted
/// build and execution services. Give users the package only. A package
/// contains plaintext JavaScript and native code.
///
/// Authentication covers the publisher and contents. Authorize the expected
/// app and revision separately, e.g. by pinning the package digest in trusted
/// deployment metadata. Any package from the same key and build can reload.
#[derive(Clone)]
pub struct PublicationKey(Arc<[u8; 32]>);

impl PublicationKey {
    /// Maximum size of the JavaScript text retained for source inspection.
    pub const MAX_SOURCE_BYTES: usize = 4 << 20;

    /// Bound package reads to this many bytes before passing them to the SDK.
    pub const MAX_ARTIFACT_BYTES: usize = MAX_NATIVE_BYTES + Self::MAX_SOURCE_BYTES + FOOTER + TAG;

    /// Generate a fresh, process-local key. Clone it to share authority
    /// across runtimes. Dropping the last copy ends access to its packages.
    pub fn generate() -> Result<Self> {
        let mut bytes = [0; 32];
        OsRng
            .try_fill_bytes(&mut bytes)
            .context("generating publication key")?;
        Ok(Self(Arc::new(bytes)))
    }

    /// Restore a persistent key shared by the trusted publisher and loader.
    ///
    /// # Safety
    ///
    /// Supply 32 secret, cryptographically random bytes dedicated exclusively
    /// to this API. All copies must have remained, and must remain, under the
    /// control of trusted hosts. Never accept a key from the app author or
    /// package. Anyone with the key can authorize arbitrary native machine
    /// code to run inside the host process. Revoke compromised keys before
    /// loading any further packages.
    pub unsafe fn from_trusted_bytes(bytes: [u8; 32]) -> Self {
        Self(Arc::new(bytes))
    }

    fn mac(&self, engine: &Engine, abi: &[u8; 32], envelope: &[u8]) -> Hmac<Sha256> {
        let mut mac =
            Hmac::<Sha256>::new_from_slice(self.0.as_ref()).expect("HMAC accepts 32-byte keys");
        // Bind locally supplied context as well as the on-wire version.
        // The build ID includes the pinned Wasmtime fork, target and sources.
        // Wasmtime's compatibility hash omits the fork's quick compiler.
        mac.update(b"offscript/published-app/v1\0");
        mac.update(env!("OFFSCRIPT_RUNTIME_BUILD_ID").as_bytes());
        mac.update(abi);
        mac.update(&crate::units::engine_hash(engine).to_le_bytes());
        // The pinned engine version fixes both enums' discriminants.
        let quick = match engine.offscript_quick_compiler_settings() {
            Some((opt, allocator)) => [1, opt as u8, allocator as u8],
            None => [0; 3],
        };
        mac.update(&quick);
        mac.update(envelope);
        mac
    }

    // Never provide a method for signing externally supplied native bytes.
    pub(super) fn seal(&self, module: &Module, abi: &[u8; 32], source: &str) -> Result<Vec<u8>> {
        ensure!(
            source.len() <= Self::MAX_SOURCE_BYTES,
            "published script too large"
        );
        let image = module.image_range();
        ensure!(
            image.end.addr() - image.start.addr() <= MAX_NATIVE_BYTES,
            "native module too large"
        );
        let mut bytes = module.serialize().map_err(error)?;
        let n = bytes.len();
        ensure!(
            (1..=MAX_NATIVE_BYTES).contains(&n),
            "invalid native module size"
        );
        // A footer lets us append to the serializer's allocation without
        // shifting the entire native image to make room for a header.
        bytes.try_reserve_exact(source.len() + FOOTER + TAG)?;
        bytes.extend_from_slice(source.as_bytes());
        bytes.extend_from_slice(MAGIC);
        bytes.extend_from_slice(&(n as u32).to_le_bytes());
        let tag = self
            .mac(module.engine(), abi, &bytes)
            .finalize()
            .into_bytes();
        bytes.extend_from_slice(&tag);
        Ok(bytes)
    }

    pub(super) fn open(
        &self,
        engine: &Engine,
        abi: &[u8; 32],
        bytes: &[u8],
    ) -> Result<(Module, Arc<str>)> {
        ensure!(
            (FOOTER + TAG..=Self::MAX_ARTIFACT_BYTES).contains(&bytes.len()),
            "invalid published app size"
        );
        let (envelope, tag) = bytes.split_at(bytes.len() - TAG);
        let (payload, footer) = envelope.split_at(envelope.len() - FOOTER);
        ensure!(footer.starts_with(MAGIC), "invalid published app version");
        let n = u32::from_le_bytes(footer[MAGIC.len()..].try_into()?) as usize;
        ensure!(
            (1..=MAX_NATIVE_BYTES).contains(&n)
                && n <= payload.len()
                && payload.len() - n <= Self::MAX_SOURCE_BYTES,
            "invalid published app lengths"
        );
        self.mac(engine, abi, envelope)
            .verify_slice(tag)
            .map_err(|_| anyhow::anyhow!("unauthenticated or incompatible published app"))?;
        let (native, source) = payload.split_at(n);
        let source = std::str::from_utf8(source).context("invalid published script")?;
        // SAFETY: only seal() authenticates bytes, directly from
        // Module::serialize. The caller cannot select or extract key material
        // through safe APIs. The verified slice stays immutable for this call
        // and Wasmtime copies it into its own mapping and checks compatibility.
        let module = unsafe { Module::deserialize(engine, native) }.map_err(error)?;
        Ok((module, Arc::from(source)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wasmtime::{Config, Instance, Store};

    #[test]
    fn package_survives_publisher_and_rejects_wrong_authority_or_build() -> Result<()> {
        let abi = [7; 32];
        let mut secret = [0; 32];
        OsRng.try_fill_bytes(&mut secret)?;
        let package = {
            let engine = Engine::new(&Config::new()).map_err(error)?;
            let module = Module::new(
                &engine,
                r#"(module (func (export "answer") (result i32) i32.const 42))"#,
            )
            .map_err(error)?;
            // SAFETY: only this test's publisher and loader have the secret.
            let key = unsafe { PublicationKey::from_trusted_bytes(secret) };
            key.seal(&module, &abi, "/* π */")?
        };
        // SAFETY: simulate a new worker with the same private key.
        let key = unsafe { PublicationKey::from_trusted_bytes(secret) };
        let engine = Engine::new(&Config::new()).map_err(error)?;
        let (module, source) = key.open(&engine, &abi, &package)?;
        assert_eq!(source.as_ref(), "/* π */");
        let mut store = Store::new(&engine, ());
        let instance = Instance::new(&mut store, &module, &[]).map_err(error)?;
        let answer = instance
            .get_typed_func::<(), i32>(&mut store, "answer")
            .map_err(error)?;
        assert_eq!(answer.call(&mut store, ()).map_err(error)?, 42);
        assert!(
            PublicationKey::generate()?
                .open(&engine, &abi, &package)
                .is_err()
        );
        assert!(key.open(&engine, &[8; 32], &package).is_err());
        let metered = Engine::new(Config::new().consume_fuel(true)).map_err(error)?;
        let quick = Engine::new(Config::new().offscript_quick_compiler(Some((
            wasmtime::OptLevel::None,
            wasmtime::RegallocAlgorithm::Backtracking,
        ))))
        .map_err(error)?;
        for incompatible in [&metered, &quick] {
            let error = key.open(incompatible, &abi, &package).err().unwrap();
            assert_eq!(
                error.to_string(),
                "unauthenticated or incompatible published app"
            );
        }
        Ok(())
    }

    #[test]
    fn rejects_edits_truncation_and_raw_native_code() -> Result<()> {
        let engine = Engine::new(&Config::new()).map_err(error)?;
        let module = Module::new(&engine, "(module)").map_err(error)?;
        let key = PublicationKey::generate()?;
        let abi = [0; 32];
        let mut package = key.seal(&module, &abi, "source")?;
        let invalid = |bytes: &[u8]| key.open(&engine, &abi, bytes).is_err();
        assert!(invalid(&module.serialize().map_err(error)?));
        for n in [0, FOOTER, FOOTER + TAG - 1, FOOTER + TAG, package.len() - 1] {
            assert!(invalid(&package[..n]));
        }
        let footer = package.len() - TAG - FOOTER;
        for pos in [
            0,
            footer - 1,
            footer,
            footer + MAGIC.len(),
            package.len() - 1,
        ] {
            package[pos] ^= 1;
            assert!(invalid(&package));
            package[pos] ^= 1;
        }
        package.push(0);
        assert!(invalid(&package));
        package.pop();
        package[footer + MAGIC.len()..footer + FOOTER].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(invalid(&package));
        Ok(())
    }
}
