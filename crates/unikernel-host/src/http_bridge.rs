//! Multi-turn Ring-0 JS/HTTP request & response bridge (`__es.module_host`).
//!
//! Supports zero-lookup synchronous & async request dispatch and binary/streaming
//! HTTP body framing between the unikernel ingress/egress buffers and the JS runtime.

use alloc::vec::Vec;
use wasmtime::{AnyRef, Instance, Result, Rooted, bail, format_err};

use crate::UnikernelHostState;

/// Cached Wasmtime handle set for zero-lookup multi-turn JS request dispatch
/// through `rt_inst`'s `func/fs_module_host` (`__es.module_host(100, reqStr)`).
pub struct JsRequestBridge {
    runtime: Instance,
    make_string: wasmtime::Func,
    units_pre: wasmtime::ArrayRefPre,
    module_host: wasmtime::TypedFunc<(i32, Option<Rooted<AnyRef>>), Option<Rooted<AnyRef>>>,
    str_len: wasmtime::TypedFunc<Option<Rooted<AnyRef>>, i32>,
    str_code: wasmtime::TypedFunc<(Option<Rooted<AnyRef>>, i32), i32>,
    bulk: Option<BulkStrings>,
}

/// Bulk (one-`memcpy`) string crossings via the runtime's host-crossing
/// helpers (`fs_string_from_ascii_bytes`, `fs_string_flat`, `fs_string_start`),
/// replacing one Wasm call per UTF-16 unit on each request and response.
struct BulkStrings {
    from_ascii: wasmtime::Func,
    bytes_pre: wasmtime::ArrayRefPre,
    flat: wasmtime::Func,
    start: wasmtime::Func,
    string_ty: wasmtime::HeapType,
}

impl BulkStrings {
    fn try_new(store: &mut wasmtime::Store<UnikernelHostState>, runtime: &Instance) -> Option<Self> {
        let from_ascii = runtime.get_func(&mut *store, "func/fs_string_from_ascii_bytes")?;
        let flat = runtime.get_func(&mut *store, "func/fs_string_flat")?;
        let start = runtime.get_func(&mut *store, "func/fs_string_start")?;
        let ty = from_ascii.ty(&*store);
        let bytes_ty = ty.param(0)?.as_ref()?.heap_type().as_concrete_array()?.clone();
        if !bytes_ty.element_type().is_i8() {
            return None;
        }
        let string_ty = ty.result(0)?.as_ref()?.heap_type().clone();
        if !string_ty.is_concrete() {
            return None;
        }
        let bytes_pre = wasmtime::ArrayRefPre::new(&mut *store, bytes_ty);
        Some(Self {
            from_ascii,
            bytes_pre,
            flat,
            start,
            string_ty,
        })
    }

    /// Wrap ASCII `text` as a runtime string with one allocation + `memcpy`.
    fn ascii_string(
        &self,
        store: &mut wasmtime::RootScope<&mut wasmtime::Store<UnikernelHostState>>,
        text: &[u8],
    ) -> Result<Rooted<AnyRef>> {
        let bytes = wasmtime::ArrayRef::new_from_i8_slice(&mut *store, &self.bytes_pre, text)?;
        let mut made = [wasmtime::Val::AnyRef(None)];
        self.from_ascii.call(
            &mut *store,
            &[
                wasmtime::Val::AnyRef(Some(bytes.to_anyref())),
                wasmtime::Val::I32(text.len() as i32),
            ],
            &mut made,
        )?;
        match made[0] {
            wasmtime::Val::AnyRef(Some(s)) => Ok(s),
            _ => bail!("fs_string_from_ascii_bytes returned null"),
        }
    }

    /// Append a flat/rope `$String` as UTF-8 with one bulk range borrow.
    /// Returns `false` (nothing written) for other values (e.g. static literals).
    fn append_utf8(
        &self,
        store: &mut wasmtime::RootScope<&mut wasmtime::Store<UnikernelHostState>>,
        val: Rooted<AnyRef>,
        len: usize,
        out: &mut Vec<u8>,
    ) -> Result<bool> {
        if !val.matches_ty(&*store, &self.string_ty)? {
            return Ok(false);
        }
        let arg = [wasmtime::Val::AnyRef(Some(val))];
        let mut res = [wasmtime::Val::I32(0)];
        self.start.call(&mut *store, &arg, &mut res)?;
        let start = res[0].unwrap_i32().max(0) as u32;
        let mut data = [wasmtime::Val::AnyRef(None)];
        self.flat.call(&mut *store, &arg, &mut data)?;
        let Some(arr) = data[0].unwrap_anyref().and_then(|a| a.as_array(&*store).ok().flatten()) else {
            return Ok(false);
        };
        let end = start
            .checked_add(len as u32)
            .ok_or_else(|| format_err!("string range overflow"))?;
        if arr.ty(&*store)?.element_type().is_i8() {
            arr.with_i8_range(&mut *store, start..end, |b| {
                if b.is_ascii() {
                    out.extend_from_slice(b);
                } else {
                    // One-byte (Latin-1) units: widen to UTF-8.
                    out.reserve(b.len() + b.len() / 2);
                    for &c in b {
                        let mut buf = [0u8; 4];
                        out.extend_from_slice(char::from(c).encode_utf8(&mut buf).as_bytes());
                    }
                }
            })?;
        } else {
            arr.with_i16_le_range(&mut *store, start..end, |b| {
                out.reserve(b.len());
                let units = b.chunks_exact(2).map(|p| u16::from_le_bytes([p[0], p[1]]));
                for ch in core::char::decode_utf16(units) {
                    let c = ch.unwrap_or(core::char::REPLACEMENT_CHARACTER);
                    let mut buf = [0u8; 4];
                    out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
                }
            })?;
        }
        Ok(true)
    }
}

impl JsRequestBridge {
    pub fn try_new(
        store: &mut wasmtime::Store<UnikernelHostState>,
        runtime: &Instance,
    ) -> Result<Option<Self>> {
        let Some(make_string) = runtime.get_func(&mut *store, "func/fs_string_from_units") else {
            return Ok(None);
        };
        let Some(units_type) = make_string
            .ty(&*store)
            .param(0)
            .and_then(|ty| ty.as_ref()?.heap_type().as_concrete_array().cloned())
        else {
            return Ok(None);
        };
        let Some(mh_func) = runtime.get_func(&mut *store, "func/fs_module_host") else {
            return Ok(None);
        };
        let Some(len_func) = runtime.get_func(&mut *store, "func/fs_regex_string_length") else {
            return Ok(None);
        };
        let Some(code_func) = runtime.get_func(&mut *store, "func/fs_regex_string_code") else {
            return Ok(None);
        };
        let units_pre = wasmtime::ArrayRefPre::new(&mut *store, units_type);
        let module_host = mh_func.typed(&*store)?;
        let str_len = len_func.typed(&*store)?;
        let str_code = code_func.typed(&*store)?;
        let bulk = BulkStrings::try_new(&mut *store, runtime);
        Ok(Some(Self {
            runtime: *runtime,
            make_string,
            units_pre,
            module_host,
            str_len,
            str_code,
            bulk,
        }))
    }

    #[inline]
    pub fn runtime_instance(&self) -> &Instance {
        &self.runtime
    }

    /// Invoke `__es.module_host(100, req_utf8)` inside a bounded `RootScope` and
    /// write the UTF-8 response bytes into `out`.
    pub fn dispatch(
        &self,
        store: &mut wasmtime::Store<UnikernelHostState>,
        req_utf8: &str,
        out: &mut Vec<u8>,
    ) -> Result<()> {
        out.clear();
        let mut scope = wasmtime::RootScope::new(store);
        let req_str = match &self.bulk {
            Some(bulk) if req_utf8.is_ascii() => bulk.ascii_string(&mut scope, req_utf8.as_bytes())?,
            _ => {
                let units_vals: Vec<wasmtime::Val> = req_utf8
                    .encode_utf16()
                    .map(|u| wasmtime::Val::I32(u as i32))
                    .collect();
                let arr = wasmtime::ArrayRef::new_fixed(&mut scope, &self.units_pre, &units_vals)?;
                let mut made = [wasmtime::Val::AnyRef(None)];
                self.make_string.call(
                    &mut scope,
                    &[wasmtime::Val::AnyRef(Some(arr.to_anyref()))],
                    &mut made,
                )?;
                match made[0] {
                    wasmtime::Val::AnyRef(Some(s)) => s,
                    _ => bail!("fs_string_from_units returned null"),
                }
            }
        };
        let resp = self.module_host.call(&mut scope, (100, Some(req_str)))?;
        if let Some(val) = resp {
            let len = self.str_len.call(&mut scope, Some(val))?.max(0) as usize;
            if let Some(bulk) = &self.bulk
                && bulk.append_utf8(&mut scope, val, len, out)?
            {
                return Ok(());
            }
            let mut utf16 = Vec::with_capacity(len);
            for i in 0..len {
                utf16.push(self.str_code.call(&mut scope, (Some(val), i as i32))? as u16);
            }
            for ch in core::char::decode_utf16(utf16) {
                let c = ch.unwrap_or(core::char::REPLACEMENT_CHARACTER);
                let mut buf = [0u8; 4];
                out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
            }
        }
        Ok(())
    }
}
