//! Only a trusted Offscript publisher can authorize native code. App packages
//! and shared runtime images use distinct MAC domains. Both authenticate the
//! exact Wasmtime serializations and their boundaries before deserialization.

use anyhow::{Context, Result, ensure};
use hmac::{Hmac, Mac};
use rand::{RngCore, rngs::OsRng};
use sha2::{Digest, Sha256};
use std::sync::Arc;
use wasmtime::{Engine, Module};

use crate::{sandbox::error, units::published::Published};

const APP_DOMAIN: &[u8] = b"offscript/published-app/v1\0";
const MAGIC: &[u8; 8] = b"OSAPP\0\0\x01";
const FOOTER: usize = MAGIC.len() + size_of::<u32>();
const TAG: usize = 32;
const MAX_NATIVE_BYTES: usize = 256 << 20;

const RUNTIME_DOMAIN: &[u8] = b"offscript/published-runtime/v2\0";
const RUNTIME_MAGIC: &[u8; 8] = b"OSRUN\0\0\x02";
// The runtime, zstd compiler and names are followed by the magic, runtime
// length, compressed and original compiler lengths, and original code digest.
const RUNTIME_FOOTER: usize = RUNTIME_MAGIC.len() + 3 * size_of::<u32>() + 32;
const RUNTIME_OVERHEAD: usize = RUNTIME_FOOTER + 32 /* ABI */ + TAG;
const MAX_FIXED_MODULE_BYTES: usize = 64 << 20;
const MAX_NAMES_BYTES: usize = 4 << 20;

/// The server owns only the authenticated, compressed compiler section until
/// the first compile. No copy of the enclosing image or key is needed.
pub(super) struct DeferredEval {
    engine: Engine,
    compressed: Box<[u8]>,
    len: usize,
    digest: [u8; 32],
}

impl DeferredEval {
    pub(super) fn load(self) -> Result<Module> {
        with_scratch(self.len, |native| self.unpack(native))
    }

    fn unpack(self, native: &mut [u8]) -> Result<Module> {
        let written = zstd::bulk::Decompressor::new()?
            .decompress_to_buffer(&self.compressed, native)
            .context("decompressing eval compiler")?;
        drop(self.compressed);
        ensure!(written == self.len, "invalid eval compiler size");
        ensure!(
            <[u8; 32]>::from(Sha256::digest(&*native)) == self.digest,
            "invalid eval compiler digest"
        );
        // SAFETY: open_runtime authenticated this digest, length and engine
        // before retaining the compressed section. Only seal_runtime creates
        // them, directly from Module::serialize. The checked buffer is owned
        // here and Wasmtime copies it before it is dropped.
        unsafe { Module::deserialize(&self.engine, native) }.map_err(error)
    }
}

// Wasmtime copies the unpacked code into its own executable mapping. Avoid
// retaining another ~11 MiB in a host allocator arena after that one copy.
fn with_scratch<T>(len: usize, use_bytes: impl FnOnce(&mut [u8]) -> Result<T>) -> Result<T> {
    use rustix::mm::{MapFlags, ProtFlags, mmap_anonymous, munmap};
    struct Scratch(*mut std::ffi::c_void, usize);
    impl Drop for Scratch {
        fn drop(&mut self) {
            // SAFETY: this guard uniquely owns the entire mapping.
            let _ = unsafe { munmap(self.0, self.1) };
        }
    }
    ensure!(
        (1..=MAX_FIXED_MODULE_BYTES).contains(&len),
        "invalid scratch size"
    );
    // SAFETY: the OS chooses a fresh, private, zero-filled mapping.
    let ptr = unsafe {
        mmap_anonymous(
            std::ptr::null_mut(),
            len,
            ProtFlags::READ | ProtFlags::WRITE,
            MapFlags::PRIVATE,
        )?
    };
    let _guard = Scratch(ptr, len);
    ensure!(!ptr.is_null(), "null scratch mapping");
    // SAFETY: len is bounded, the mapping is writable, and the borrow
    // cannot escape the callback or outlive the guard.
    use_bytes(unsafe { std::slice::from_raw_parts_mut(ptr.cast(), len) })
}

fn serialize(module: &Module, limit: usize) -> Result<Vec<u8>> {
    let image = module.image_range();
    ensure!(
        image.end.addr() - image.start.addr() <= limit,
        "native module too large"
    );
    let bytes = module.serialize().map_err(error)?;
    ensure!(
        (1..=limit).contains(&bytes.len()),
        "invalid native module size"
    );
    Ok(bytes)
}

/// Authority to publish and load native apps and runtime images. Keep this
/// key in the trusted build and execution services. Give users the package
/// only. An app package contains plaintext JavaScript and native code.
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

    /// Bound precompiled runtime reads to this many bytes, including eval.
    pub const MAX_RUNTIME_BYTES: usize =
        2 * MAX_FIXED_MODULE_BYTES + MAX_NAMES_BYTES + RUNTIME_OVERHEAD;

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

    fn mac(&self, domain: &[u8], engine: &Engine, abi: &[u8; 32], envelope: &[u8]) -> Hmac<Sha256> {
        let mut mac =
            Hmac::<Sha256>::new_from_slice(self.0.as_ref()).expect("HMAC accepts 32-byte keys");
        // Bind locally supplied context as well as the on-wire version.
        // The build ID includes the pinned Wasmtime fork, target and sources.
        // Wasmtime's compatibility hash omits the fork's quick compiler.
        mac.update(domain);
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
        let mut bytes = serialize(module, MAX_NATIVE_BYTES)?;
        let n = bytes.len();
        // A footer lets us append to the serializer's allocation without
        // shifting the entire native image to make room for a header.
        bytes.try_reserve_exact(source.len() + FOOTER + TAG)?;
        bytes.extend_from_slice(source.as_bytes());
        bytes.extend_from_slice(MAGIC);
        bytes.extend_from_slice(&(n as u32).to_le_bytes());
        let tag = self
            .mac(APP_DOMAIN, module.engine(), abi, &bytes)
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
        self.mac(APP_DOMAIN, engine, abi, envelope)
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

    pub(super) fn seal_runtime(&self, runtime: &Published, eval: &Module) -> Result<Vec<u8>> {
        let engine = runtime.module.engine();
        ensure!(Engine::same(engine, eval.engine()), "foreign eval compiler");
        let names = runtime.names.as_ref();
        ensure!(
            (1..=MAX_NAMES_BYTES).contains(&names.len()),
            "invalid runtime name table size"
        );
        let native = serialize(eval, MAX_FIXED_MODULE_BYTES)?;
        let eval_len = native.len() as u32;
        let digest = Sha256::digest(&native);
        let compiler = zstd::bulk::compress(&native, 3)?;
        drop(native);
        ensure!(
            compiler.len() <= MAX_FIXED_MODULE_BYTES,
            "compressed compiler too large"
        );
        let packed_len = compiler.len() as u32;
        let mut bytes = serialize(&runtime.module, MAX_FIXED_MODULE_BYTES)?;
        let runtime_len = bytes.len() as u32;
        bytes.try_reserve_exact(compiler.len() + names.len() + RUNTIME_OVERHEAD)?;
        bytes.extend_from_slice(&compiler);
        drop(compiler);
        bytes.extend_from_slice(names);
        bytes.extend_from_slice(RUNTIME_MAGIC);
        bytes.extend_from_slice(&runtime_len.to_le_bytes());
        bytes.extend_from_slice(&packed_len.to_le_bytes());
        bytes.extend_from_slice(&eval_len.to_le_bytes());
        bytes.extend_from_slice(&digest);
        let tag = self
            .mac(RUNTIME_DOMAIN, engine, &runtime.abi, &bytes)
            .finalize()
            .into_bytes();
        bytes.extend_from_slice(&runtime.abi);
        bytes.extend_from_slice(&tag);
        Ok(bytes)
    }

    pub(super) fn open_runtime(
        &self,
        engine: &Engine,
        bytes: &[u8],
    ) -> Result<(Published, DeferredEval)> {
        ensure!(
            (RUNTIME_OVERHEAD..=Self::MAX_RUNTIME_BYTES).contains(&bytes.len()),
            "invalid runtime image size"
        );
        let (signed, tag) = bytes.split_at(bytes.len() - TAG);
        let (envelope, abi) = signed
            .split_last_chunk::<32>()
            .context("missing runtime ABI")?;
        let (payload, footer) = envelope.split_at(envelope.len() - RUNTIME_FOOTER);
        ensure!(footer.starts_with(RUNTIME_MAGIC), "invalid runtime version");
        let (lengths, digest) = footer[RUNTIME_MAGIC.len()..]
            .split_last_chunk::<32>()
            .context("missing eval digest")?;
        let runtime_len = u32::from_le_bytes(lengths[..4].try_into()?) as usize;
        let packed_len = u32::from_le_bytes(lengths[4..8].try_into()?) as usize;
        let eval_len = u32::from_le_bytes(lengths[8..].try_into()?) as usize;
        let (native, rest) = payload
            .split_at_checked(runtime_len)
            .context("truncated runtime")?;
        let (compiler, names) = rest
            .split_at_checked(packed_len)
            .context("truncated eval compiler")?;
        ensure!(
            (1..=MAX_FIXED_MODULE_BYTES).contains(&runtime_len)
                && (1..=MAX_FIXED_MODULE_BYTES).contains(&packed_len)
                && (1..=MAX_FIXED_MODULE_BYTES).contains(&eval_len)
                && (1..=MAX_NAMES_BYTES).contains(&names.len()),
            "invalid runtime image lengths"
        );
        self.mac(RUNTIME_DOMAIN, engine, abi, envelope)
            .verify_slice(tag)
            .map_err(|_| anyhow::anyhow!("unauthenticated or incompatible runtime image"))?;
        // SAFETY: seal_runtime authenticates the exact Module::serialize
        // output and its boundaries. Wasmtime copies the immutable slice
        // into its own mapping and checks compatibility with this engine.
        let module = unsafe { Module::deserialize(engine, native) }.map_err(error)?;
        let runtime = Published {
            module,
            names: Arc::from(names),
            abi: *abi,
        };
        let eval = DeferredEval {
            engine: engine.clone(),
            compressed: Box::from(compiler),
            len: eval_len,
            digest: *digest,
        };
        Ok((runtime, eval))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wasmtime::{Config, Instance, Store};

    fn fixed_modules(engine: &Engine) -> Result<(Published, Module)> {
        let runtime = Published {
            module: Module::new(engine, r#"(module (func (export "runtime")))"#).map_err(error)?,
            names: Arc::from([1, 2, 3]),
            abi: [7; 32],
        };
        let eval = Module::new(engine, r#"(module (func (export "eval")))"#).map_err(error)?;
        Ok((runtime, eval))
    }

    #[test]
    fn deferred_eval_outlives_the_image_and_key_in_a_fresh_engine() -> Result<()> {
        let key = PublicationKey::generate()?;
        let image = {
            let engine = Engine::new(&Config::new()).map_err(error)?;
            let (runtime, eval) = fixed_modules(&engine)?;
            key.seal_runtime(&runtime, &eval)?
        };
        let engine = Engine::new(&Config::new()).map_err(error)?;
        let (loaded, compiler) = key.open_runtime(&engine, &image)?;
        drop((image, key));
        assert_eq!(loaded.abi, [7; 32]);
        assert_eq!(&*loaded.names, &[1, 2, 3]);
        assert!(loaded.module.get_export("runtime").is_some());
        assert!(compiler.load()?.get_export("eval").is_some());
        Ok(())
    }

    #[test]
    fn deferred_eval_checks_size_and_digest_before_deserialization() -> Result<()> {
        let engine = Engine::new(&Config::new()).map_err(error)?;
        let (runtime, eval) = fixed_modules(&engine)?;
        let key = PublicationKey::generate()?;
        let image = key.seal_runtime(&runtime, &eval)?;
        let deferred = || key.open_runtime(&engine, &image).map(|(_, eval)| eval);
        let mut too_small = deferred()?;
        too_small.len -= 1;
        assert!(too_small.load().is_err());
        let mut too_large = deferred()?;
        too_large.len += 1;
        assert!(too_large.load().is_err());
        let mut changed = deferred()?;
        changed.digest[0] ^= 1;
        assert!(changed.load().is_err());
        Ok(())
    }

    #[test]
    fn runtime_rejects_a_different_key_engine_or_package_domain() -> Result<()> {
        let engine = Engine::new(&Config::new()).map_err(error)?;
        let metered = Engine::new(Config::new().consume_fuel(true)).map_err(error)?;
        let (runtime, eval) = fixed_modules(&engine)?;
        let key = PublicationKey::generate()?;
        let mut image = key.seal_runtime(&runtime, &eval)?;
        let rejected = |key: &PublicationKey, engine: &Engine, image: &[u8]| {
            let cause = key.open_runtime(engine, image).err().unwrap();
            assert_eq!(
                cause.to_string(),
                "unauthenticated or incompatible runtime image"
            );
        };
        rejected(&PublicationKey::generate()?, &engine, &image);
        rejected(&key, &metered, &image);
        let foreign = Module::new(&metered, "(module)").map_err(error)?;
        assert!(key.seal_runtime(&runtime, &foreign).is_err());
        assert!(key.open(&engine, &runtime.abi, &image).is_err());
        let app = key.seal(&runtime.module, &runtime.abi, "")?;
        assert!(key.open_runtime(&engine, &app).is_err());
        // Even with a well-formed runtime footer the app domain cannot
        // authorize a runtime image.
        let (signed, tag) = image.split_last_chunk_mut::<TAG>().unwrap();
        let (envelope, abi) = signed.split_last_chunk::<32>().unwrap();
        let wrong = key
            .mac(APP_DOMAIN, &engine, abi, envelope)
            .finalize()
            .into_bytes();
        tag.copy_from_slice(&wrong);
        rejected(&key, &engine, &image);
        Ok(())
    }

    #[test]
    fn runtime_rejects_edits_to_both_modules_names_abi_and_lengths() -> Result<()> {
        let engine = Engine::new(&Config::new()).map_err(error)?;
        let (runtime, eval) = fixed_modules(&engine)?;
        let key = PublicationKey::generate()?;
        let mut image = key.seal_runtime(&runtime, &eval)?;
        let invalid = |bytes: &[u8]| key.open_runtime(&engine, bytes).is_err();
        let compiler = runtime.module.serialize().map_err(error)?.len();
        let footer = image.len() - RUNTIME_OVERHEAD;
        let lengths = footer + RUNTIME_MAGIC.len();
        let abi = footer + RUNTIME_FOOTER;
        let names = footer - runtime.names.len();
        for omitted in [compiler..names, names..footer] {
            let mut missing = image.clone();
            missing.drain(omitted);
            assert!(invalid(&missing));
        }
        for n in [
            0,
            RUNTIME_OVERHEAD - 1,
            RUNTIME_OVERHEAD,
            compiler,
            image.len() - 1,
        ] {
            assert!(invalid(&image[..n]));
        }
        for pos in [
            0,
            compiler,
            footer - 1,
            footer,
            lengths,
            lengths + 4,
            lengths + 8,
            lengths + 12,
            abi,
            image.len() - 1,
        ] {
            image[pos] ^= 1;
            assert!(invalid(&image), "accepted edit at {pos}");
            image[pos] ^= 1;
        }
        for pos in [lengths, lengths + 4, lengths + 8] {
            let old: [u8; 4] = image[pos..pos + 4].try_into()?;
            for n in [0, u32::MAX] {
                image[pos..pos + 4].copy_from_slice(&n.to_le_bytes());
                assert!(invalid(&image));
            }
            image[pos..pos + 4].copy_from_slice(&old);
        }
        Ok(())
    }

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
