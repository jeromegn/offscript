//! Data-only dynamic units for a published app. The only compiler this
//! callback can invoke is the metered guest frontend. In particular, even
//! literals, syntax checks and unsupported constructs go through that guest.

use super::*;
use crate::sandbox::restricted::LimitError;
use wasmtime::{Caller, Func, Instance, Memory, Store, Val};

/// The execution host owns the compiler permit, per-turn charges, lifetime
/// compilation/bytecode budgets and private copies of reflected sources.
pub(crate) trait Host: crate::embedding::Host {
    fn dynamic_source_limit(&self) -> usize;
    fn dynamic_compile(&mut self, input: Vec<u8>) -> wasmtime::Result<Vec<u8>>;
    fn dynamic_keep_source(&mut self, identity: (u64, u32), text: &str) -> wasmtime::Result<()>;
    fn dynamic_work(&mut self, bytes: usize) -> wasmtime::Result<()>;
}

pub(crate) fn enable<T: Host>(store: &mut Store<T>, runtime: Instance) -> Result<()> {
    // Keep dynamic units interpreted. Set this once without allocating the
    // per-store dynamic state and global cache on the ordinary execution path.
    runtime
        .get_cached_global(&mut *store, RuntimeGlobal::Tier0PolicyThreshold.export())
        .context("missing tier policy threshold")?
        .set(&mut *store, Val::I32(u32::MAX as i32))
        .map_err(|error| anyhow::anyhow!("{error:#}"))?;
    let compiler = Func::wrap(
        &mut *store,
        move |caller: Caller<'_, T>, flags: i32, at: i32, parameters: i32, body: i32| {
            compile_data(caller, runtime, flags, at, parameters, body)
        },
    );
    runtime
        .get_cached_global(&mut *store, export_key!("global/fs_dynamic_compiler"))
        .context("missing dynamic compiler hook")?
        .set(store, Val::FuncRef(Some(compiler)))
        .map_err(|error| anyhow::anyhow!("{error:#}"))
}

fn trap(error: anyhow::Error) -> wasmtime::Error {
    wasmtime::format_err!("dynamic bytecode: {error:#}")
}

fn link_error(error: Failure) -> wasmtime::Error {
    match error {
        Failure::Trap(error) => trap(error),
        Failure::Report(code) => wasmtime::format_err!("dynamic bytecode link error {code}"),
    }
}

fn report<T: Host>(
    caller: &mut Caller<'_, T>,
    runtime: Instance,
    code: i32,
) -> wasmtime::Result<Option<Func>> {
    runtime
        .get_cached_global(&mut *caller, export_key!("global/fs_dynamic_error"))
        .ok_or_else(|| wasmtime::format_err!("missing dynamic error hook"))?
        .set(caller, Val::I32(code))?;
    Ok(None)
}

fn compile_data<T: Host>(
    mut caller: Caller<'_, T>,
    runtime: Instance,
    kind_and_flags: i32,
    at: i32,
    parameters: i32,
    body: i32,
) -> wasmtime::Result<Option<Func>> {
    let flags = kind_and_flags >> 8;
    let Some(
        kind @ (DynamicKind::Eval
        | DynamicKind::DirectEval
        | DynamicKind::Function
        | DynamicKind::AsyncFunction
        | DynamicKind::Generator
        | DynamicKind::AsyncGenerator),
    ) = DynamicKind::from_i32(kind_and_flags & 255)
    else {
        return report(&mut caller, runtime, UNSUPPORTED);
    };
    let realm = crate::embedding::current_realm_id(&mut caller, runtime).map_err(trap)?;
    if !(0..=1023).contains(&flags) || !caller.data().allow_dynamic(realm, kind) {
        return report(&mut caller, runtime, UNSUPPORTED);
    }

    // One UTF-16 unit needs at least one UTF-8 byte. Reject an oversized
    // request before hashing or allocating, then check its exact UTF-8 size.
    let limit = caller.data().dynamic_source_limit();
    let units = (parameters as u32 as usize)
        .checked_add(body as u32 as usize)
        .filter(|&n| n <= limit)
        .ok_or(LimitError::Source)?;
    let bytes = units.checked_mul(2).ok_or(LimitError::Source)?;
    caller.data_mut().dynamic_work(bytes)?;
    let memory = runtime
        .get_cached_memory(&mut caller, export_key!("memory"))
        .ok_or_else(|| wasmtime::format_err!("missing runtime memory"))?;
    let source = memory
        .data(&caller)
        .get(at as u32 as usize..)
        .and_then(|tail| tail.get(..bytes))
        .ok_or_else(|| wasmtime::format_err!("dynamic source out of bounds"))?;
    let (parameters, body) = source.split_at(parameters as u32 as usize * 2);
    let key = source_digest(kind_and_flags, parameters, body);
    // No scope is cached. The interpreter takes fresh caller bindings each
    // time, even when the same source recurs during a nested evaluation.
    if let Some(linked) = caller
        .data()
        .offscript()
        .dynamic
        .as_ref()
        .and_then(|state| state.linked.get(&key))
        .copied()
    {
        return root_entry(&mut caller, linked.root)
            .map(Some)
            .map_err(link_error);
    }
    let (Some(parameters), Some(body)) = (utf16_string(parameters), utf16_string(body)) else {
        return report(&mut caller, runtime, UNSUPPORTED);
    };
    if parameters.len().saturating_add(body.len()) > limit {
        return Err(LimitError::Source.into());
    }

    caller
        .data_mut()
        .offscript_mut()
        .dynamic
        .get_or_insert_with(|| {
            Box::new(State::new(
                runtime,
                Variant::Script,
                crate::units::published::options(),
            ))
        });
    let name_bytes = charge_names(&mut caller, runtime, memory)?;
    let names = link_names(&mut caller, runtime, memory).map_err(trap)?;
    let table_length = runtime
        .get_cached_table(&mut caller, export_key!("table/fs_js_code_table"))
        .map_or(0, |table| table.size(&caller) as usize);
    // Every miss has a fresh compiler store, so it needs no generation key.
    let mut request = dynamic_request(kind, flags, parameters, body, names, (0, 0), table_length);
    let base = global_i32(&mut caller, runtime, RuntimeGlobal::Tier0Count).map_err(trap)? as u32;
    let mut start = unit_arena(&mut caller, memory, 4).map_err(|_| LimitError::Memory)?;
    let mut moved = false;
    loop {
        request.data_start = start;
        // Two u32 varints per canonical name and a fixed upper bound
        // for the scalar fields. Avoid reallocating the entire request.
        let mut input = Vec::new();
        input
            .try_reserve_exact(
                64usize
                    .saturating_add(request.parameters.len())
                    .saturating_add(request.body.len())
                    .saturating_add(request.names.len().saturating_mul(10))
                    .saturating_add(name_bytes),
            )
            .map_err(|_| LimitError::HostWork)?;
        input.push(2); // DynamicRequest, following the compiler's Names prefix.
        let input = postcard::to_extend(&(&request, base), input)
            .map_err(|error| wasmtime::format_err!("encoding dynamic request: {error}"))?;
        let output = caller.data_mut().dynamic_compile(input)?;
        caller.data_mut().dynamic_work(output.len())?;
        let status = read_u32(&output, 0).map_err(trap)? as i32;
        match status {
            SYNTAX_ERROR | UNSUPPORTED if output.len() == 4 => {
                return report(&mut caller, runtime, status);
            }
            0 => {}
            _ => return Err(wasmtime::format_err!("invalid dynamic compiler status")),
        }
        let unit = Unit::read(&output, start).map_err(trap)?;
        let next = unit_arena(&mut caller, memory, unit.data.len().next_multiple_of(4))
            .map_err(|_| LimitError::Memory)?;
        if next != start {
            // The runtime grew memory above our arena. The guest must bind
            // its absolute offsets again at the new location. Charge both
            // compilations and never retry an unsupported result.
            if moved {
                return Err(wasmtime::format_err!("unstable bytecode placement"));
            }
            moved = true;
            start = next;
            continue;
        }
        // A new evaluation of a tagged template makes a new template object.
        let tagged = crate::syntax_support::may_tag_templates(&request.body) || request.parameters.contains('`');
        drop(request); // register_hashed_names can extend the only Arc in place.
        // Expression-only evals have no function which can request source
        // text later. Keep reflection data only for units with descriptors.
        if unit.count != 0 {
            caller
                .data_mut()
                .dynamic_keep_source(jawsm::script_identity(unit.text), unit.text)?;
        }
        let (entry, _) = link_unit_with_hashed_names(
            &mut caller,
            runtime,
            memory,
            unit.data,
            hashed_names(unit.names(start)),
            None,
            None,
            Some(unit.root),
            false,
        )
        .map_err(link_error)?;
        if unit.count != 0 {
            lazy_script::register_tier0_directory(
                &mut caller,
                runtime,
                memory,
                unit.directory,
                unit.count,
                base,
            )
            .map_err(trap)?;
        }
        // A returned function can outlive the current call. The host caps
        // successful compiler outputs and their cumulative size per store.
        if !tagged {
            let state = caller.data_mut().offscript_mut().dynamic.as_mut().unwrap();
            state.linked.insert(
                key,
                Linked {
                    entry,
                    root: unit.root,
                },
            );
        }
        return Ok(Some(entry));
    }
}

/// Bound both the host-side collection and the serialized request before
/// copying anything from the program's grow-only canonical-name table.
fn charge_names<T: Host>(
    caller: &mut Caller<'_, T>,
    runtime: Instance,
    memory: Memory,
) -> wasmtime::Result<usize> {
    let (table, count) = name_table(caller, runtime, memory).map_err(trap)?;
    if count == 0 {
        return Ok(0);
    }
    caller
        .data_mut()
        .dynamic_work((count as usize).saturating_mul(size_of::<(u32, Vec<u8>)>()))?;
    let data = memory.data(&*caller);
    let mut bytes = 0usize;
    for i in 0..count as usize {
        let length = read_u32(data, table as usize + 8 + i * 8).map_err(trap)? as usize;
        bytes = bytes.saturating_add(length.saturating_mul(2));
    }
    caller.data_mut().dynamic_work(bytes)?;
    Ok(bytes)
}

/// The trusted guest emits a fixed header, absolute name ranges, bytecode
/// data and the UTF-8 source used by Function.prototype.toString. Validate
/// those ranges before publishing any of the bytes to the execution store.
struct Unit<'a> {
    root: u32,
    directory: u32,
    count: u32,
    pairs: &'a [u8],
    data: &'a [u8],
    text: &'a str,
}

impl<'a> Unit<'a> {
    fn read(output: &'a [u8], start: u32) -> Result<Self> {
        let root = read_u32(output, 4)?;
        let directory = read_u32(output, 8)?;
        let count = read_u32(output, 12)?;
        let len = read_u32(output, 16)?;
        let n = read_u32(output, 20)?;
        let (pairs, rest) = output[24..]
            .split_at_checked(
                (n as usize)
                    .checked_mul(8)
                    .context("dynamic name count overflow")?,
            )
            .context("truncated dynamic names")?;
        let (data, text) = rest
            .split_at_checked(len as usize)
            .context("truncated dynamic data")?;
        let text = std::str::from_utf8(text)?;
        let end = start.checked_add(len).context("dynamic data overflow")?;
        ensure!(
            end <= i32::MAX as u32 && root >= start && root <= end && end - root >= 4,
            "invalid dynamic root"
        );
        if count != 0 {
            ensure!(
                directory >= start && directory <= end && count <= (end - directory) / 4,
                "invalid dynamic directory"
            );
        }
        let mut floor = start;
        for pair in pairs.chunks_exact(8) {
            let offset = read_u32(pair, 0)?;
            let bytes = read_u32(pair, 4)?;
            ensure!(
                offset >= floor && offset < end && bytes & 1 == 0 && bytes <= end - offset,
                "invalid dynamic name"
            );
            floor = offset + bytes.max(1);
        }
        Ok(Self {
            root,
            directory,
            count,
            pairs,
            data,
            text,
        })
    }

    fn names(&self, start: u32) -> impl ExactSizeIterator<Item = (u32, &'a [u8])> + Clone {
        let data = self.data;
        self.pairs.chunks_exact(8).map(move |pair| {
            let offset = u32::from_le_bytes(pair[..4].try_into().unwrap());
            let bytes = u32::from_le_bytes(pair[4..].try_into().unwrap()) as usize;
            let at = (offset - start) as usize;
            (offset, &data[at..at + bytes])
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dynamic_bytecode_envelope_is_bounded_before_linking() -> Result<()> {
        // Two UTF-16 names, one function directory entry and an eval root.
        let words: [u32; 10] = [0, 144, 136, 1, 20, 2, 128, 2, 132, 2];
        let mut bytes = words.map(u32::to_le_bytes).as_flattened().to_vec();
        bytes.extend([b'a', 0, 0, 0, b'b', 0, 0, 0]);
        bytes.extend(140u32.to_le_bytes());
        bytes.extend([0; 8]);
        for n in 0..bytes.len() {
            assert!(Unit::read(&bytes[..n], 128).is_err());
        }
        bytes.extend("é".as_bytes());
        let unit = Unit::read(&bytes, 128)?;
        assert_eq!(unit.text, "é");
        assert!(unit.names(128).eq([(128, &b"a\0"[..]), (132, &b"b\0"[..])]));
        for (word, value) in [
            (1, 127u32),
            (1, 147),
            (2, 124),
            (2, 148),
            (3, u32::MAX),
            (4, u32::MAX),
            (5, u32::MAX),
            (6, 127),
            (7, 1),
            (7, 6),
            (8, 128),
            (8, 149),
            (9, u32::MAX),
        ] {
            let mut bad = bytes.clone();
            bad[word * 4..word * 4 + 4].copy_from_slice(&value.to_le_bytes());
            assert!(Unit::read(&bad, 128).is_err(), "word {word}, value {value}");
        }
        bytes.push(255);
        assert!(Unit::read(&bytes, 128).is_err());
        Ok(())
    }
}
