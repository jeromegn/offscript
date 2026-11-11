//! The host half of `Error.prototype.stack` (docs/error-stack.md).
//!
//! A program that creates an error asks the host for its stack through the
//! `ferroscript:js` import `stack_capture`: the host walks the Wasm stack with
//! a walk bounded by the number of frames asked for, and recognises
//!
//! - native frames of source-defined functions by the ending of their Wasm
//!   names (`@<script>.<start>`, `wasm_names::locate_frames`), with the
//!   scripts named by the module's own name;
//! - interpreted frames by the runtime's interpreter loop, each of which
//!   takes the next source descriptor of the list the runtime passes
//!   (`fs_tier0_activations`, innermost first);
//!
//! and hands back one small handle for the frames it found. The guest keeps
//! the handle in the error. Only when the program reads `stack` does it call
//! `stack_format`, which turns the handle into `    at name (script:line:column)`
//! lines from the script registry (src/script_sources.rs).
//!
//! What every error pays is the walk and one hash lookup: errors made at the
//! same place share one list of frames, from bounded tables.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::ops::ControlFlow;
use wasmtime::{AsContextMut, Caller, WasmBacktrace};

/// The most JavaScript frames a stack keeps, whatever `Error.stackTraceLimit`
/// says.
const MAX_FRAMES: usize = 100;
/// Wasm frames walked for each JavaScript frame asked for. A JavaScript call
/// is a few Wasm frames: the function and the runtime's call helpers.
const PCS_PER_FRAME: usize = 6;
const PCS_SLACK: usize = 16;
const MAX_PCS: usize = MAX_FRAMES * PCS_PER_FRAME + PCS_SLACK;
/// What a return address is.
const NOT_JAVASCRIPT: u32 = u32::MAX;
const INTERPRETER: u32 = u32::MAX - 1;
/// Bounds on what a store remembers: return addresses, frames, and stacks.
const MAX_PCS_KNOWN: usize = 1 << 16;
const MAX_ENTRIES: usize = 1 << 16;
/// The lists of frames a store keeps; a handle is a generation (which changes
/// each time the lists are dropped) over an index.
const MAX_LISTS: usize = 1 << 16;
const INDEX_BITS: u32 = 16;

/// A hasher for keys that are already well mixed numbers.
#[derive(Default)]
struct Mixed(u64);

impl Hasher for Mixed {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.0 = (self.0 ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
        }
    }

    fn write_u64(&mut self, value: u64) {
        self.0 = (self.0 ^ value).wrapping_mul(0x9e37_79b9_7f4a_7c15).rotate_left(29);
    }

    fn write_usize(&mut self, value: usize) {
        self.write_u64(value as u64);
    }
}

type Fast<K, V> = HashMap<K, V, BuildHasherDefault<Mixed>>;

/// A JavaScript function as a frame shows it: its script, where its text
/// starts, and the name its Wasm function gives, for when the text is not
/// known.
struct Entry {
    identity: (u64, u32),
    start: u32,
    fallback: Box<str>,
    /// The frame's line as UTF-16 (`\n    at name (location)`), formed by
    /// the first stack that shows it: errors made at one place share it.
    line: Option<Box<[u16]>>,
}

impl Entry {
    fn line(&mut self) -> &[u16] {
        if self.line.is_none() {
            let located = crate::script_sources::locate(self.identity, self.start);
            let mut location = located.script.as_deref().unwrap_or("<anonymous>").to_owned();
            if let Some((line, column)) = located.position {
                location.push_str(&format!(":{line}:{column}"));
            }
            let name = located.function.as_deref().or((!self.fallback.is_empty()).then_some(&*self.fallback));
            let text = match name {
                Some(name) => format!("\n    at {name} ({location})"),
                None => format!("\n    at {location}"),
            };
            self.line = Some(text.encode_utf16().collect());
        }
        self.line.as_deref().unwrap_or_default()
    }
}

/// What a store knows about the frames it has seen
/// (`embedding::State::stacks`).
#[derive(Default)]
pub(crate) struct Frames {
    /// Return address to the entry of its function (or `NOT_JAVASCRIPT`, or
    /// `INTERPRETER`), a hash of its Wasm function's name, and the entry of
    /// the function Cranelift inlined there (or `NOT_JAVASCRIPT`).
    pcs: Fast<usize, (u32, u32, u32)>,
    /// Stacks seen: a hash of their return addresses and interpreted
    /// functions, the limit asked for and the function to skip, to the
    /// handle of their frames, or -1 for none.
    chains: Fast<(u64, u64, u64), i32>,
    /// The frames behind each handle's index, innermost first.
    lists: Vec<Box<[u32]>>,
    /// Changes whenever `lists` is dropped, so that an old handle is not taken
    /// for a new one.
    generation: u32,
    entries: Vec<Entry>,
    by_function: Fast<(u64, u32, u32), u32>,
}

/// The parts of a located Wasm name (`name-3@1.42`): the script's index in
/// the module's name, the start of the function's text in UTF-16 units, and
/// the JavaScript name, for when the text is not known (empty for an
/// anonymous function).
fn parse_function_name(name: &str) -> Option<(usize, u32, &str)> {
    let (head, tail) = name.rsplit_once('@')?;
    let (script, start) = tail.split_once('.')?;
    let head = crate::wasm_names::derived_base(head).unwrap_or(head);
    let head = match head.rsplit_once('-') {
        Some((base, counter)) if !counter.is_empty() && counter.bytes().all(|b| b.is_ascii_digit()) => base,
        _ => head,
    };
    let shown = if head == "function" { "" } else { head };
    Some((script.parse().ok()?, start.parse().ok()?, shown))
}

/// The identity of script `index` in a module's name
/// (`ferroscript:<hash>.<length>+<hash>.<length>`).
fn module_script(module_name: &str, index: usize) -> Option<(u64, u32)> {
    let list = module_name.strip_prefix("ferroscript:")?;
    let (hash, length) = list.split('+').nth(index)?.split_once('.')?;
    Some((u64::from_str_radix(hash, 16).ok()?, length.parse().ok()?))
}

/// Undo `jawsm::wat_name_fragment`, which escapes the bytes a Wasm identifier
/// cannot hold as `%XX`.
fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if let Some(byte) = text.get(i + 1..i + 3).and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
                out.push(byte);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

impl Frames {
    fn entry(&mut self, identity: (u64, u32), start: u32, fallback: &str) -> u32 {
        let key = (identity.0, identity.1, start);
        if let Some(&id) = self.by_function.get(&key) {
            return id;
        }
        if self.entries.len() >= MAX_ENTRIES {
            // Drop everything that refers to entries: handles of the old
            // generation then format as nothing.
            self.drop_lists();
            self.pcs.clear();
            self.entries.clear();
            self.by_function.clear();
        }
        let id = self.entries.len() as u32;
        let mut entry = Entry { identity, start, fallback: percent_decode(fallback).into_boxed_str(), line: None };
        // Eval and Function text leaves the registry with its units: name
        // and place the frame while the text is there.
        if crate::script_sources::is_transient(identity) {
            entry.line();
        }
        self.entries.push(entry);
        self.by_function.insert(key, id);
        id
    }

    fn drop_lists(&mut self) {
        self.lists.clear();
        self.chains.clear();
        self.generation = self.generation.wrapping_add(1) & 0x7fff;
    }

    /// Remember what a return address is.
    fn learn(&mut self, pc: usize, frame: Option<FrameNames>) -> (u32, u32, u32) {
        let hash = frame.as_ref().map_or(0, |frame| {
            frame.function.bytes().fold(0x811c_9dc5_u32, |hash, byte| (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193))
        });
        let mut located = |module_name: Option<&str>, function: &str| {
            parse_function_name(function)
                .and_then(|(script, start, shown)| {
                    let identity = module_script(module_name?, script)?;
                    Some(self.entry(identity, start, shown))
                })
                .unwrap_or(NOT_JAVASCRIPT)
        };
        let (id, inlined) = match &frame {
            None => (NOT_JAVASCRIPT, NOT_JAVASCRIPT),
            Some(frame) if frame.interpreter => (INTERPRETER, NOT_JAVASCRIPT),
            Some(frame) => {
                let inlined = frame.inlined.as_deref().map_or(NOT_JAVASCRIPT, |name| located(frame.module.as_deref(), name));
                (located(frame.module.as_deref(), &frame.function), inlined)
            }
        };
        if self.pcs.len() >= MAX_PCS_KNOWN {
            self.pcs.clear();
        }
        self.pcs.insert(pc, (id, hash, inlined));
        (id, hash, inlined)
    }

    /// A handle for a list of frames: a generation over the list's index.
    fn handle(&mut self, list: Vec<u32>) -> i32 {
        if self.lists.len() >= MAX_LISTS {
            self.drop_lists();
        }
        let handle = (self.generation << INDEX_BITS) | self.lists.len() as u32;
        self.lists.push(list.into_boxed_slice());
        handle as i32
    }

    /// The index of the frames a handle stands for, unless it is from before
    /// the lists were last dropped.
    fn list_index(&self, handle: i32) -> Option<usize> {
        let handle = u32::try_from(handle).ok()?;
        if handle >> INDEX_BITS != self.generation {
            return None;
        }
        let index = (handle & ((1 << INDEX_BITS) - 1)) as usize;
        (index < self.lists.len()).then_some(index)
    }

    #[cfg(test)]
    fn list(&self, handle: i32) -> Option<&[u32]> {
        self.list_index(handle).map(|index| &*self.lists[index])
    }
}

/// Whether the frame a return address is in is the interpreter's loop, its
/// module's name and its function's name. `None` outside the store's modules
/// or for a function without a name. Functions of the runtime (and of its
/// JavaScript preludes) have no located names, so they are not JavaScript
/// frames.
fn frame_names<T>(caller: &Caller<'_, T>, pc: usize) -> Option<FrameNames> {
    let info = WasmBacktrace::frame_for_pc(caller, pc)?;
    let function = info.func_name()?;
    if function == "fs_tier0_loop" {
        return Some(FrameNames { interpreter: true, module: None, function: String::new(), inlined: None });
    }
    Some(FrameNames {
        interpreter: false,
        module: info.module().name().map(str::to_owned),
        function: function.to_owned(),
        // The call is in code Cranelift inlined from another function: that
        // function's frame comes first (one level: what the inlined function
        // itself inlined is not known).
        inlined: info.inlined_function().and_then(|(_, name)| name.map(str::to_owned)),
    })
}

/// What a return address's frame is, by name (`frame_names`).
struct FrameNames {
    interpreter: bool,
    module: Option<String>,
    function: String,
    inlined: Option<String>,
}

/// A source descriptor (jawsm::function_source): the start of the function's
/// text, then its end and the distance back to its script's header, which
/// holds the script's hash (two words) and length.
fn read_descriptor(memory: &[u8], descriptor: u32) -> Option<((u64, u32), u32)> {
    let word = |at: usize| -> Option<u32> {
        Some(u32::from_le_bytes(memory.get(at..at.checked_add(4)?)?.try_into().ok()?))
    };
    let at = descriptor as usize;
    let start = word(at)?;
    let header = at.checked_sub(word(at + 8)? as usize)?;
    let hash = u64::from(word(header)?) | u64::from(word(header + 4)?) << 32;
    Some(((hash, word(header + 8)?), start))
}

fn capture<T: crate::embedding::Host>(
    mut caller: Caller<'_, T>,
    limit: i32,
    skip: i32,
    interpreted: i32,
    count: i32,
) -> wasmtime::Result<i32> {
    caller.data_mut().runtime_charge(0)?;
    let limit = usize::try_from(limit).unwrap_or(0).min(MAX_FRAMES);
    if limit == 0 {
        return Ok(-1);
    }
    let budget = (limit * PCS_PER_FRAME + PCS_SLACK).min(MAX_PCS);
    // The default limit fits a small buffer; only a larger one allocates.
    let mut small = [0_usize; 10 * PCS_PER_FRAME + PCS_SLACK];
    let mut large = Vec::new();
    let pcs: &mut [usize] = if budget <= small.len() {
        &mut small[..budget]
    } else {
        large.resize(budget, 0);
        &mut large
    };
    let mut walked = 0;
    WasmBacktrace::visit_pcs(&caller, budget, |pc| {
        pcs[walked] = pc;
        walked += 1;
        ControlFlow::Continue(())
    });
    let pcs = &pcs[..walked];

    // The interpreted functions, innermost first, and the function to skip.
    let count = usize::try_from(count).unwrap_or(0).min(MAX_PCS);
    let mut descriptors = [0_u32; 48];
    let mut more = Vec::new();
    let descriptors: &mut [u32] = if count <= descriptors.len() {
        &mut descriptors[..count]
    } else {
        more.resize(count, 0);
        &mut more
    };
    let memory = if count > 0 || skip != 0 {
        caller.get_export("memory").and_then(|export| export.into_memory())
    } else {
        None
    };
    if let Some(memory) = memory {
        let data = memory.data(&caller);
        let base = interpreted as u32 as usize;
        for (index, descriptor) in descriptors.iter_mut().enumerate() {
            let at = base + index * 4;
            *descriptor = data.get(at..at + 4).map_or(0, |bytes| u32::from_le_bytes(bytes.try_into().unwrap()));
        }
    }
    let skip = (skip != 0)
        .then(|| memory.and_then(|memory| read_descriptor(memory.data(&caller), skip as u32)))
        .flatten();

    // A stack seen before, asked for the same way, has its handle already.
    let mut chain = 0xcbf2_9ce4_8422_2325_u64;
    for &pc in pcs {
        chain = (chain ^ pc as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15).rotate_left(23);
    }
    for &descriptor in descriptors.iter() {
        chain = (chain ^ u64::from(descriptor)).wrapping_mul(0x9e37_79b9_7f4a_7c15).rotate_left(23);
    }
    let skipped = skip.map_or(0, |((hash, length), start)| {
        (hash ^ u64::from(length) << 32 ^ u64::from(start)).wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1
    });
    let key = (chain, limit as u64, skipped);
    if let Some(&handle) = caller.data().ferroscript().stacks.chains.get(&key) {
        return Ok(handle);
    }

    let mut list: Vec<u32> = Vec::with_capacity(limit);
    // Every frame walked, for when the function to skip is not found:
    // Cranelift may have inlined it into its caller.
    let mut all: Vec<u32> = Vec::new();
    let mut skipping = skip.is_some();
    let mut next_interpreted = 0;
    // The function and Wasm function of the frame just walked, if it was
    // native JavaScript: one call of an async function or a generator runs
    // in pieces that call one another, each its own Wasm function.
    let mut adjacent: Option<(u32, u32)> = None;
    for &pc in pcs {
        let known = caller.data().ferroscript().stacks.pcs.get(&pc).copied();
        let id = match known {
            Some(id) => id,
            None => {
                let names = frame_names(&caller, pc);
                caller.data_mut().ferroscript_mut().stacks.learn(pc, names)
            }
        };
        let (id, function, inlined) = id;
        // A frame of a function inlined at this call, before the frame of
        // the function that holds the code.
        if inlined != NOT_JAVASCRIPT && inlined != id {
            let entry = &caller.data().ferroscript().stacks.entries[inlined as usize];
            let key = (entry.identity, entry.start);
            if skipping {
                if all.len() < limit {
                    all.push(inlined);
                }
                if skip == Some(key) {
                    skipping = false;
                }
            } else {
                list.push(inlined);
                if list.len() == limit {
                    break;
                }
            }
        }
        let (identity, start, id) = match id {
            NOT_JAVASCRIPT => {
                adjacent = None;
                continue;
            }
            INTERPRETER => {
                adjacent = None;
                let Some(&descriptor) = descriptors.get(next_interpreted) else { break };
                next_interpreted += 1;
                // An activation of a function without a source descriptor.
                if descriptor == 0 || descriptor == u32::MAX {
                    continue;
                }
                let Some(memory) = memory else { continue };
                let Some((identity, start)) = read_descriptor(memory.data(&caller), descriptor) else { continue };
                let id = caller.data_mut().ferroscript_mut().stacks.entry(identity, start, "");
                (identity, start, id)
            }
            id => {
                let same_call = adjacent.is_some_and(|(before, wasm)| before == id && wasm != function);
                adjacent = Some((id, function));
                if same_call {
                    continue;
                }
                let entry = &caller.data().ferroscript().stacks.entries[id as usize];
                (entry.identity, entry.start, id)
            }
        };
        if skipping {
            if all.len() < limit {
                all.push(id);
            }
            // Frames up to and including the function itself.
            if skip == Some((identity, start)) {
                skipping = false;
            }
            continue;
        }
        list.push(id);
        if list.len() == limit {
            break;
        }
    }
    if skipping {
        list = all;
    }
    let stacks = &mut caller.data_mut().ferroscript_mut().stacks;
    let handle = if list.is_empty() { -1 } else { stacks.handle(list) };
    // Forgetting which stacks were seen costs only lookups; handles stay good.
    if stacks.chains.len() >= MAX_LISTS {
        stacks.chains.clear();
    }
    stacks.chains.insert(key, handle);
    Ok(handle)
}

/// The lines of a stack as UTF-16 units: a line feed and `    at ` before each
/// frame, then `name (location)`, or only the location of an anonymous
/// function. A location is the script's name, or `<anonymous>`, and the line
/// and column of the start of the function when the script's text is known.
fn format<T: crate::embedding::Host>(
    mut caller: Caller<'_, T>,
    handle: i32,
    destination: i32,
    capacity: i32,
) -> wasmtime::Result<i32> {
    caller.data_mut().runtime_charge(0)?;
    let (Ok(destination), Ok(capacity)) = (usize::try_from(destination), usize::try_from(capacity)) else {
        return Ok(0);
    };
    let mut units: Vec<u16> = Vec::new();
    {
        let stacks = &mut caller.data_mut().ferroscript_mut().stacks;
        let Some(index) = stacks.list_index(handle) else { return Ok(0) };
        let Frames { lists, entries, .. } = stacks;
        for &id in lists[index].iter() {
            let Some(entry) = entries.get_mut(id as usize) else { continue };
            let line = entry.line();
            if units.len() + line.len() > capacity {
                break;
            }
            units.extend_from_slice(line);
        }
    }
    let memory = caller.get_export("memory").and_then(|export| export.into_memory());
    let Some(memory) = memory else { return Ok(0) };
    let Some(out) = memory
        .data_mut(caller.as_context_mut())
        .get_mut(destination..destination.saturating_add(units.len() * 2))
    else {
        return Ok(0);
    };
    for (pair, unit) in out.chunks_exact_mut(2).zip(&units) {
        pair.copy_from_slice(&unit.to_le_bytes());
    }
    Ok(units.len() as i32)
}

/// Provide the `stack_capture` and `stack_format` imports to every guest
/// linked here.
pub(crate) fn link<T: crate::embedding::Host>(linker: &mut wasmtime::Linker<T>) -> wasmtime::Result<()> {
    linker.func_wrap("ferroscript:js", "stack_capture", capture::<T>)?;
    linker.func_wrap("ferroscript:js", "stack_format", format::<T>)?;
    Ok(())
}

/// The imports for a standalone artifact: no frames, so errors show their
/// header only.
pub(crate) fn link_without_frames<T: crate::embedding::Host>(linker: &mut wasmtime::Linker<T>) -> wasmtime::Result<()> {
    linker.func_wrap("ferroscript:js", "stack_capture", |_: i32, _: i32, _: i32, _: i32| -> i32 { -1 })?;
    linker.func_wrap("ferroscript:js", "stack_format", |_: i32, _: i32, _: i32| -> i32 { 0 })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn located_names_give_their_script_and_start() {
        assert_eq!(parse_function_name("foo-1@0.42"), Some((0, 42, "foo")));
        assert_eq!(parse_function_name("fs_scalar_body_foo-12@3.4"), Some((3, 4, "foo")));
        assert_eq!(parse_function_name("function-3@0.0"), Some((0, 0, "")));
        assert_eq!(parse_function_name("create_error"), None);
        assert_eq!(parse_function_name("x@1@0.3"), Some((0, 3, "x@1")));
    }

    /// The vendored Wasmtime's walk stops after the frames asked for, however
    /// deep the stack, and names the function of each return address.
    #[test]
    fn the_walk_is_bounded_and_resolves_names() {
        use std::sync::{Arc, Mutex};
        let engine = wasmtime::Engine::default();
        let module = wasmtime::Module::new(
            &engine,
            r#"(module $scripts
                 (import "" "walk" (func $walk (param i32)))
                 (func $f (param i32 i32)
                   local.get 0 i32.eqz
                   if local.get 1 call $walk
                   else local.get 0 i32.const 1 i32.sub local.get 1 call $f end)
                 (func (export "run") (param i32 i32) local.get 0 local.get 1 call $f))"#,
        )
        .unwrap();
        let mut store = wasmtime::Store::new(&engine, ());
        let seen: Arc<Mutex<Vec<Option<String>>>> = Arc::default();
        let sink = seen.clone();
        let walk = wasmtime::Func::wrap(&mut store, move |caller: wasmtime::Caller<'_, ()>, limit: i32| {
            let mut pcs = Vec::new();
            WasmBacktrace::visit_pcs(&caller, limit as usize, |pc| {
                pcs.push(pc);
                ControlFlow::Continue(())
            });
            *sink.lock().unwrap() = pcs
                .iter()
                .map(|&pc| {
                    WasmBacktrace::frame_for_pc(&caller, pc).and_then(|frame| frame.func_name().map(str::to_owned))
                })
                .collect();
        });
        let instance = wasmtime::Instance::new(&mut store, &module, &[walk.into()]).unwrap();
        let run = instance.get_typed_func::<(i32, i32), ()>(&mut store, "run").unwrap();
        // 5000 frames deep, five asked for.
        run.call(&mut store, (5000, 5)).unwrap();
        assert_eq!(*seen.lock().unwrap(), vec![Some("f".to_owned()); 5]);
        // All of a shallow stack: three recursive frames and the export.
        run.call(&mut store, (2, 100)).unwrap();
        let all = seen.lock().unwrap().clone();
        assert_eq!(all.len(), 4);
        assert_eq!(all[..3], vec![Some("f".to_owned()); 3]);
    }

    #[test]
    fn handles_of_dropped_lists_answer_nothing() {
        let mut frames = Frames::default();
        let first = frames.handle(vec![7, 8]);
        assert_eq!(frames.list(first), Some(&[7, 8][..]));
        assert_eq!(frames.list(-1), None);
        // Filling the lists drops them all and starts a new generation.
        for _ in 0..MAX_LISTS {
            frames.handle(vec![1]);
        }
        assert_eq!(frames.list(first), None);
        let fresh = frames.handle(vec![9]);
        assert_eq!(frames.list(fresh), Some(&[9][..]));
        assert!(fresh >= 0);
    }

    #[test]
    fn module_names_list_their_scripts() {
        let name = "ferroscript:00000000000000ff.10+0000000000000001.2";
        assert_eq!(module_script(name, 0), Some((255, 10)));
        assert_eq!(module_script(name, 1), Some((1, 2)));
        assert_eq!(module_script(name, 2), None);
        assert_eq!(module_script("other", 0), None);
    }
}
