//! Embedding preparation without an owned runtime Wasm image.

use super::*;

/// A compiler-thread runtime handle that does not require an owned Wasm image.
///
/// Create this before calling [`runtime`] to avoid materializing that API's
/// public mutable `Runtime.wasm` Vec. Metadata and compiler lookups use the same
/// bounded per-configuration caches as `runtime`; cloning a handle allocates
/// nothing. The handle stays on its compiler thread, like `Rc<Runtime>`.
#[derive(Clone)]
pub struct RuntimePreparation {
    runtime: std::rc::Rc<Runtime>,
}

/// Prepare runtime metadata for an embedder's compiler thread. Use
/// [`RuntimePreparation::module`] to load native code and the handle's compile
/// methods to prepare scripts. No runtime Wasm Vec is retained on cache hits.
///
/// [`runtime`] continues to provide an independent mutable Wasm Vec when an
/// embedder needs it. If that view already exists on this thread, this handle
/// reuses it rather than duplicating its metadata.
pub fn runtime_preparation(
    variant: Variant,
    options: crate::JavascriptOptions,
) -> Result<RuntimePreparation> {
    Ok(RuntimePreparation {
        runtime: runtime_metadata(variant, options)?,
    })
}

impl RuntimePreparation {
    /// The immutable linkage description shared with other runtime views.
    pub fn manifest(&self) -> &std::sync::Arc<Manifest> {
        &self.runtime.manifest
    }

    /// Load cached native code, compiling the immutable runtime image only on
    /// a native-cache miss. File-backed images are borrowed during compilation;
    /// no additional Wasm buffer or mapping is retained afterward.
    pub fn module(&self, engine: &wasmtime::Engine) -> Result<wasmtime::Module> {
        let runtime = &self.runtime;
        runtime_module_bytes(
            engine,
            runtime.variant,
            runtime.options,
            &runtime.manifest.id,
            || runtime_image(runtime)?.bytes(runtime.manifest.wasm_check),
        )
    }

    /// Prepare the shared tier-0 entry without creating a compiler worker.
    pub fn prepare_tier0_entry(
        &self,
        engine: &wasmtime::Engine,
        full: bool,
    ) -> Result<wasmtime::Module> {
        prepare_tier0_entry(engine, &self.runtime, full)
    }

    /// Compile scripts as one unit, with the same hook as [`Runtime::compile`].
    pub fn compile(
        &self,
        sources: &[&str],
        hook: impl FnMut(&mut WasmTranslator, usize),
    ) -> Result<crate::Artifact> {
        self.runtime.compile(sources, hook)
    }

    /// Compile a program with deferred functions; see [`Runtime::compile_lazy_program`].
    pub fn compile_lazy_program(
        &self,
        sources: &[&str],
        lazy: &crate::lazy::LazyOptions,
    ) -> Result<crate::Artifact> {
        self.runtime.compile_lazy_program(sources, lazy)
    }

    /// Compile document-ordered scripts; see [`Runtime::compile_page_lazy`].
    pub fn compile_page_lazy(
        &self,
        scripts: &[&str],
        lazy: &crate::lazy::LazyOptions,
    ) -> Result<crate::Artifact> {
        self.runtime.compile_page_lazy(scripts, lazy)
    }

    /// Compile document-ordered scripts; see [`Runtime::compile_page`].
    pub fn compile_page(&self, scripts: &[&str]) -> Result<crate::Artifact> {
        self.runtime.compile_page(scripts)
    }

    /// Compile dynamic source against this runtime's link state.
    pub fn compile_dynamic(
        &self,
        request: &DynamicRequest,
    ) -> std::result::Result<DynamicUnit, DynamicError> {
        self.runtime.compile_dynamic(request)
    }

    /// Compile a deferred batch against this runtime's link state.
    pub fn compile_lazy(
        &self,
        request: &crate::lazy::LazyRequest,
    ) -> std::result::Result<DynamicUnit, DynamicError> {
        self.runtime.compile_lazy(request)
    }

    /// Release compiler bodies at the same boundary as the owned runtime API.
    pub fn release_preparation_memory(&self, release: fn() -> bool) {
        self.runtime.release_preparation_memory(release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preparation_handles_preserve_owned_images_and_execute() {
        let mut threads = Vec::new();
        for public_first in [false, true] {
            // Each order gets a fresh compiler-thread view. The process image
            // and native artifact are shared, including concurrent requests.
            threads.push(std::thread::Builder::new().stack_size(16 << 20).spawn(move || {
                crate::target::on_compiler_thread("preparation-handle", |_| -> Result<()> {
                    let options = crate::JavascriptOptions::default();
                    let public = public_first.then(|| runtime(Variant::Script, options)).transpose()?;
                    let handle = runtime_preparation(Variant::Script, options)?;
                    assert_eq!(handle.runtime.wasm.is_empty(), !public_first);
                    let public = match public {
                        Some(public) => public,
                        None => runtime(Variant::Script, options)?,
                    };
                    assert!(!public.wasm.is_empty());
                    assert!(std::sync::Arc::ptr_eq(handle.manifest(), &public.manifest));
                    assert_eq!(handle.manifest().wasm_check, wasm_check(&public.wasm));
                    let cloned = handle.clone();
                    drop(handle);
                    let engine = testing::engine();
                    let base = cloned.module(engine)?;
                    drop(cloned.prepare_tier0_entry(engine, true)?);
                    let source = "let n=40; function answer(){return n+2} print(answer()); print(answer.toString().includes('n+2'));";
                    let lazy = crate::lazy::LazyOptions { tier_threshold: Some(u32::MAX), ..Default::default() };
                    let unit = cloned.compile_lazy_program(&[source, "__fsDrain();"], &lazy)?;
                    assert_eq!(unit.wasm, public.compile_lazy_program(&[source, "__fsDrain();"], &lazy)?.wasm);
                    let module = wasmtime::Module::new(engine, &unit.wasm).map_err(|e| anyhow::anyhow!("{e:#}"))?;
                    let linker = crate::host::linker(engine).map_err(|e| anyhow::anyhow!("{e:#}"))?;
                    let mut store = wasmtime::Store::new(engine, crate::host::Host::default());
                    let (runtime_instance, instance) = instantiate(&mut store, &linker, &base, &module)
                        .map_err(|e| anyhow::anyhow!("{e:#}"))?;
                    crate::dynamic::enable(&mut store, runtime_instance, Variant::Script, options)?;
                    let result = instance.get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run")
                        .and_then(|run| run.call(&mut store, ())).map_err(|e| anyhow::anyhow!("{e:#}"))?;
                    assert_eq!(result, 0);
                    assert_eq!(store.data().stdout, b"42\ntrue\n");
                    Ok(())
                })
            }).unwrap());
        }
        for thread in threads {
            thread.join().unwrap().unwrap();
        }
    }
}
