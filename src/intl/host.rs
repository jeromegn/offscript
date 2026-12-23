//! Shared ICU payload and locale services for precompiled Wasm.
use std::borrow::Cow;
use wasmtime::{Caller, Memory};

/// The host import module.
pub(crate) const HOST_MODULE: &str = "offscript:intl";
/// The export through which the host reads and writes the engine's memory.
pub(crate) const MEMORY_EXPORT: &str = "offscript.intl.memory";

/// Register the `offscript:intl` imports. Every host that runs compiled
/// programs links them; a program without Intl imports none of them.
pub(crate) fn link_host<T: crate::embedding::Host>(linker: &mut wasmtime::Linker<T>) -> wasmtime::Result<()> {
    fn memory<T: crate::embedding::Host>(caller: &mut Caller<'_, T>) -> wasmtime::Result<Memory> {
        caller
            .get_cached_export(export_key!(MEMORY_EXPORT))
            .and_then(|export| export.into_memory())
            .ok_or_else(|| wasmtime::format_err!("missing Intl engine memory"))
    }
    fn read_string<'a, T: crate::embedding::Host>(
        caller: &'a mut Caller<'_, T>, memory: Memory, pointer: i32, length: i32,
    ) -> wasmtime::Result<Cow<'a, str>> {
        let length = usize::try_from(length).map_err(wasmtime::Error::msg)?;
        let start = pointer as u32 as usize;
        let end = start.checked_add(length)
            .filter(|&end| length <= 65536 && end <= memory.data_size(&*caller))
            .ok_or_else(|| wasmtime::format_err!("Intl input exceeds bounds"))?;
        caller.data_mut().runtime_charge(length)?;
        Ok(String::from_utf8_lossy(&memory.data(&*caller)[start..end]))
    }
    linker.func_wrap(
        HOST_MODULE,
        "data_len",
        |mut caller: Caller<'_, T>, marker: i32, id: i32, length: i32, flags: i32| -> wasmtime::Result<i32> {
            let memory = memory(&mut caller)?;
            let id = read_string(&mut caller, memory, id, length)?;
            Ok(match offscript_intl_host::serve(marker as u32, &id, flags & 1 != 0) {
                Ok(payload) => {
                    let length = payload.bytes.len() as i32;
                    caller.data_mut().offscript_mut().intl_payload = Some(payload);
                    length
                }
                Err(code) => {
                    caller.data_mut().offscript_mut().intl_payload = None;
                    code
                }
            })
        },
    )?;
    linker.func_wrap(HOST_MODULE, "data_read", |mut caller: Caller<'_, T>, out: i32| -> wasmtime::Result<()> {
        let memory = memory(&mut caller)?;
        if let Some(payload) = caller.data().offscript().intl_payload.clone() {
            memory.write(&mut caller, out as u32 as usize, &payload.bytes)?;
        }
        Ok(())
    })?;
    linker.func_wrap(HOST_MODULE, "data_checksum", |mut caller: Caller<'_, T>, out: i32| -> wasmtime::Result<i32> {
        let memory = memory(&mut caller)?;
        let Some(checksum) = caller.data_mut().offscript_mut().intl_payload.take().and_then(|payload| payload.checksum) else {
            return Ok(0);
        };
        memory.write(&mut caller, out as u32 as usize, &checksum.to_le_bytes())?;
        Ok(1)
    })?;
    linker.func_wrap(
        HOST_MODULE,
        "locale_op",
        |mut caller: Caller<'_, T>, op: i32, input: i32, length: i32, out: i32, capacity: i32| -> wasmtime::Result<i32> {
            let memory = memory(&mut caller)?;
            let input = read_string(&mut caller, memory, input, length)?;
            // Op 12 once returned a lazy constructor's source to the guest.
            // The host now compiles that source itself (PART_KIND), so no
            // guest call can read it.
            let result = {
                let result = match op {
                    0 => offscript_intl_host::canonicalize(&input),
                    1 => Some(offscript_intl_host::default_locale().to_string()),
                    2 => offscript_intl_host::best_available(&input),
                    3 => offscript_intl_host::maximize(&input),
                    4 => offscript_intl_host::minimize(&input),
                    5 => offscript_intl_host::time_zone(&input),
                    6 => input.split_once('\x1e').and_then(|(name, epoch)| {
                        let offset = offscript_intl_host::time_zone_offset(name, epoch.parse().ok()?)?;
                        Some(offset.to_string())
                    }),
                    7 => offscript_intl_host::collations(&input),
                    8 => offscript_intl_host::region_time_zones(&input),
                    9 => offscript_intl_host::text_direction(&input),
                    10 => offscript_intl_host::supported_values(&input),
                    11 => Some(offscript_intl_host::segmenter_dictionaries().to_string()),
                    _ => None,
                };
                result
            };
            let Some(result) = result else { return Ok(-1) };
            if result.len() <= capacity.max(0) as usize {
                memory.write(&mut caller, out as u32 as usize, result.as_bytes())?;
            }
            Ok(result.len() as i32)
        },
    )?;
    Ok(())
}
