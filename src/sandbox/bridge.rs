use super::{Host, error};
use crate::{embedding, units};
use anyhow::{Context, Result, ensure};
use wasmtime::{AsContextMut, Func, Instance, Memory, RootScope, Store, StoreContextMut, Val};

pub(super) const MAX_UNITS: usize = 16 * 1024;
const _: () = assert!(MAX_UNITS * 2 <= units::SCRATCH_BYTES);

// No host data is interpolated into source. A successful JSON document can
// never start with '!'. Do not expose Wasmtime references to the caller.
pub(super) const BRIDGE: &str = r#"
globalThis.__offscriptInvoke = function(name, text) {
    try {
        const fn = globalThis[name];
        if (typeof fn !== "function" || !Object.hasOwn(globalThis, name))
            return "!missing function " + name;
        const result = fn(JSON.parse(text));
        if (result != null && typeof result.then === "function")
            return "!expected a synchronous result";
        const json = JSON.stringify(result);
        return json === undefined ? "!expected a JSON result" : json;
    } catch (error) {
        return "!" + String(error);
    }
};
__fsDrain();
"#;

// Cache handles once per store. Use the runtime's reserved UTF-16 scratch
// space between guest calls, with no per-character Wasm crossings.
pub(super) struct Bridge {
    strings: Strings,
    invoke: Val,
    string: Func,
    args: Func,
    call: Func,

    drain: Func,
}
fn one(ctx: &mut StoreContextMut<'_, Host>, func: Func, args: &[Val]) -> Result<Val> {
    let mut result = [Val::null_any_ref()];
    func.call(&mut *ctx, args, &mut result)
        .map_err(|cause| ctx.data().guest_error(cause))?;
    Ok(result[0])
}
impl Bridge {
    pub(super) fn new(store: &mut Store<Host>, runtime: Instance) -> Result<Self> {
        let mut ctx = store.as_context_mut();
        macro_rules! func {
            ($key:literal) => {
                runtime
                    .get_cached_func(&mut ctx, export_key!(concat!("func/", $key)))
                    .context($key)?
            };
        }
        let strings = Strings::new(&mut ctx, runtime)?;
        let this = runtime
            .get_cached_global(&mut ctx, export_key!("global/global_this"))
            .context("global_this")?
            .get(&mut ctx);
        let name = embedding::guest_string(&mut ctx, runtime, "__offscriptInvoke")?;
        let get = func!("get_property_value_str");
        let invoke = one(&mut ctx, get, &[this, Val::AnyRef(Some(name))])?;
        Ok(Self {
            strings,
            invoke,
            string: func!("fs_memory_utf16_string"),
            args: func!("create_arguments_2"),
            call: func!("call_function"),
            drain: func!("fs_promise_drain"),
        })
    }

    fn put(&self, ctx: &mut StoreContextMut<'_, Host>, s: &str) -> Result<Val> {
        let dest = &mut self.strings.memory.data_mut(&mut *ctx)
            [self.strings.offset..self.strings.offset + MAX_UNITS * 2];
        let mut n = 0;
        for (unit, bytes) in s.encode_utf16().zip(dest.chunks_exact_mut(2)) {
            bytes.copy_from_slice(&unit.to_le_bytes());
            n += 1;
        }
        one(
            ctx,
            self.string,
            &[Val::I32(self.strings.offset as i32), Val::I32(n)],
        )
    }

    pub(super) fn call(&self, store: &mut Store<Host>, name: &str, text: &str) -> Result<String> {
        let mut scope = RootScope::new(store);
        let mut ctx = scope.as_context_mut();
        let name = self.put(&mut ctx, name)?;
        let text = self.put(&mut ctx, text)?;
        let args = one(&mut ctx, self.args, &[name, text])?;
        let null = Val::null_any_ref();
        let result = one(&mut ctx, self.call, &[self.invoke, null, args, null])?;
        self.drain
            .call(&mut ctx, &[], &mut [])
            .map_err(|cause| ctx.data().guest_error(cause))?;
        embedding::clear_kept_objects(&mut ctx).map_err(error)?;
        self.strings.read(&mut ctx, result)
    }
}

// A thrown JS exception during initialization has no dispatcher yet. Preserve
// the Wasm error if even reading the exception fails. Formatting stays under
// the original execution deadline and the same output budget as a call.
pub(super) fn initialization_error(
    store: &mut Store<Host>,
    runtime: Instance,
    cause: wasmtime::Error,
) -> anyhow::Error {
    let mut ctx = store.as_context_mut();
    let message = (|| {
        let exception = ctx.take_pending_exception()?;
        let value = exception.field(&mut ctx, 0).ok()?;
        let display = runtime.get_cached_func(&mut ctx, export_key!("func/ToString"))?;
        let text = one(&mut ctx, display, &[value]).ok()?;
        Strings::new(&mut ctx, runtime)
            .ok()?
            .read(&mut ctx, text)
            .ok()
    })();
    match message {
        Some(message) => anyhow::anyhow!("plugin initialization failed: {message}"),
        None => ctx.data().guest_error(cause),
    }
}

struct Strings {
    memory: Memory,
    offset: usize,
    length: Func,
    write: Func,
}
impl Strings {
    fn new(ctx: &mut StoreContextMut<'_, Host>, runtime: Instance) -> Result<Self> {
        let memory = runtime
            .get_cached_memory(&mut *ctx, export_key!("memory"))
            .context("missing memory")?;
        let offset = runtime
            .get_cached_global(&mut *ctx, export_key!("global/free_memory_offset"))
            .context("missing scratch offset")?
            .get(&mut *ctx)
            .unwrap_i32() as usize;
        let end = runtime
            .get_cached_global(&mut *ctx, export_key!("global/fs_scratch_end"))
            .context("missing scratch end")?
            .get(&mut *ctx)
            .unwrap_i32() as usize;
        ensure!(
            offset + MAX_UNITS * 2 <= end && end <= memory.data_size(&*ctx),
            "invalid runtime scratch space"
        );
        Ok(Self {
            memory,
            offset,
            length: runtime
                .get_cached_func(&mut *ctx, export_key!("func/fs_dynamic_length"))
                .context("missing string length")?,
            write: runtime
                .get_cached_func(&mut *ctx, export_key!("func/fs_dynamic_store"))
                .context("missing string writer")?,
        })
    }
    fn read(&self, ctx: &mut StoreContextMut<'_, Host>, result: Val) -> Result<String> {
        let n = one(ctx, self.length, &[result])?.unwrap_i32() as usize;
        ensure!(n <= MAX_UNITS, "sandbox output too long");
        self.write
            .call(&mut *ctx, &[result, Val::I32(self.offset as i32)], &mut [])
            .map_err(|cause| ctx.data().guest_error(cause))?;
        let bytes = &self.memory.data(&*ctx)[self.offset..self.offset + n * 2];
        Ok(char::decode_utf16(
            bytes
                .chunks_exact(2)
                .map(|b| u16::from_le_bytes([b[0], b[1]])),
        )
        .collect::<Result<String, _>>()?)
    }
}
