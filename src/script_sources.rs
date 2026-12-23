//! The text of the scripts a host compiled or loaded, which
//! `Function.prototype.toString` reads through the `offscript:js`
//! `script_source` import.
//!
//! A compiled module carries no source text, only the range of each function
//! in its script and the script's identity: a 64-bit hash and a length in
//! UTF-16 units (`jawsm::script_identity`). Compiling registers the text of
//! every script that has functions here, keeping it for as long as the process
//! runs, subject to the cap below. Prepared classic-script programs instead
//! own transient registrations until their last artifact/store/request drops.
//! A module compiled by one process and run by
//! another needs the text delivered with it. `embed` appends it to the Wasm
//! file as the custom section `offscript.sources`, which costs file size but
//! no instantiated memory, and `load_embedded` registers it again before the
//! module runs. Without the text, `toString` of a source-defined function
//! reports a NativeFunction string.
//!
//! Hosts that cannot use this registry (the browser keeps the page's source
//! itself) implement the import directly.
//!
//! The registry is shared by every store in the process, as is the compiler
//! that fills it: it is for hosts that run the programs they compiled or
//! loaded, not for isolating mutually untrusting programs by script text.

use anyhow::{Result, ensure};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};

// The native runner can validate embedded script records without linking
// the Wasm compiler or its dynamic source-snapshot machinery.
#[cfg(offscript_compact)]
#[path = "../crates/wasm-runtime/src/script_identity.rs"]
mod jawsm;

/// The custom section that carries script text with a module.
pub const SECTION: &str = "offscript.sources";

/// Registered text beyond this many bytes (UTF-8, plus UTF-16 copies made for
/// non-ASCII scripts) evicts the least recently used scripts. A module whose
/// text was evicted reports NativeFunction strings. A compile-and-run process
/// keeps far less: Test262's batches of 32 cases hold about a megabyte.
const CAPACITY: usize = 64 << 20;

static EMBED: AtomicBool = AtomicBool::new(false);

/// Make compiled modules carry the text of their scripts as a custom section,
/// for hosts in other processes that cannot find it otherwise.
pub fn set_embedding(enabled: bool) {
    EMBED.store(enabled, Ordering::Relaxed);
}

enum ScriptText {
    Owned(Box<str>),
    #[cfg(not(offscript_compact))]
    Snapshot(Arc<crate::units::DynamicRequest>),
}
impl std::ops::Deref for ScriptText {
    type Target = str;
    fn deref(&self) -> &str {
        match self {
            Self::Owned(text) => text,
            #[cfg(not(offscript_compact))]
            Self::Snapshot(request) => &request.body,
        }
    }
}
impl AsRef<str> for ScriptText {
    fn as_ref(&self) -> &str { self }
}
impl ScriptText {
    fn retained_bytes(&self) -> usize {
        match self {
            Self::Owned(text) => text.len(),
            #[cfg(not(offscript_compact))]
            Self::Snapshot(request) => request.body.capacity()
                + std::mem::size_of::<crate::units::DynamicRequest>()
                + std::mem::size_of_val(request.names.as_ref())
                + 4 * std::mem::size_of::<usize>(),
        }
    }
}

struct Script {
    text: ScriptText,
    ascii: bool,
    /// Built on first use by the first fetch of a script with non-ASCII text.
    utf16: OnceLock<Box<[u16]>>,
    /// The UTF-16 offset at which each line starts, built by the first stack
    /// trace that shows a position in the script (4 bytes a line).
    lines: OnceLock<Box<[u32]>>,
    units: u32,
    used: std::sync::atomic::AtomicU64,
    /// Registered only by dynamic units (`transient`): the registry drops
    /// the text once no unit holds it (`HeldScript`).
    transient: AtomicBool,
    /// The `HeldScript`s of this text.
    holders: AtomicUsize,
}

impl Script {
    fn weight(&self) -> usize {
        self.text.retained_bytes() + if self.ascii { 0 } else { 2 * self.units as usize }
            + self.lines.get().map_or(0, |lines| 4 * lines.len())
    }
}

#[derive(Default)]
struct Registry {
    scripts: HashMap<(u64, u32), Arc<Script>>,
    /// The identities of the scripts `register_owned` kept, by the address
    /// of their text; `register` checks the registry still holds that text.
    owned: Vec<(usize, (u64, u32))>,
    /// Text registered without its identity (`register_unhashed`), with its
    /// length in UTF-16 units: a lookup that misses hashes the ones of its
    /// length. A cached visit registers every script, and few print a
    /// function from more than one of them.
    pending: Vec<(Box<str>, u32)>,
    /// What a stack trace calls a script: its path or URL (`set_name`).
    names: HashMap<(u64, u32), Arc<str>>,
    /// Names of files whose text has not been hashed, with the length of
    /// the text in bytes (`name_file`).
    file_names: Vec<(usize, Arc<str>)>,
    bytes: usize,
    clock: u64,
}

/// Names beyond this many are dropped together (a name is a path or a URL).
const NAME_CAPACITY: usize = 4096;

/// Name a script for stack traces: its path or URL, shown before the line
/// and column of its frames. Scripts without a name
/// show `<anonymous>`. At most a few thousand names are kept.
pub fn set_name(identity: (u64, u32), name: &str) {
    let mut registry = registry().lock().unwrap_or_else(|e| e.into_inner());
    if registry.names.len() >= NAME_CAPACITY && !registry.names.contains_key(&identity) {
        registry.names.clear();
    }
    registry.names.insert(identity, name.into());
}

/// Only a name explicitly associated with this source. Diagnostics that
/// identify owners must not use the CLI's file-length fallback.
pub(crate) fn registered_name(identity: (u64, u32)) -> Option<Arc<str>> {
    registry().lock().unwrap_or_else(|e| e.into_inner()).names.get(&identity).cloned()
}

/// Whether the registry may drop this script's text when the dynamic units
/// that registered it are released (eval and `Function` code): a stack
/// trace forms such a frame's line when it captures it.
pub(crate) fn is_transient(identity: (u64, u32)) -> bool {
    registry().lock().unwrap_or_else(|e| e.into_inner()).scripts.get(&identity)
        .is_some_and(|script| script.transient.load(Ordering::Relaxed))
}

/// Name the script read from the file at `path` by its canonical path,
/// without reading or hashing it: a stack trace takes the name for the
/// registered script whose text is as long as the file.
pub fn name_file(path: &std::path::Path) {
    let Ok(length) = std::fs::metadata(path).map(|metadata| metadata.len() as usize) else { return };
    let shown = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let mut registry = registry().lock().unwrap_or_else(|e| e.into_inner());
    if registry.file_names.len() >= 64 {
        registry.file_names.clear();
    }
    registry.file_names.push((length, shown.display().to_string().into()));
}

/// What a stack trace shows for a function whose text starts at UTF-16
/// offset `offset` of a script: the script's name, the 1-based line and
/// column of the offset, and the function's name as its text gives it, the
/// last two when the script's text is registered.
pub(crate) struct Located {
    pub script: Option<Arc<str>>,
    pub position: Option<(u32, u32)>,
    pub function: Option<String>,
}

pub(crate) fn locate(identity: (u64, u32), offset: u32) -> Located {
    let text = lookup(identity);
    let script = {
        let registry = registry().lock().unwrap_or_else(|e| e.into_inner());
        registry.names.get(&identity).cloned().or_else(|| {
            let length = text.as_ref()?.text.len();
            registry.file_names.iter().find(|(file, _)| *file == length).map(|(_, name)| name.clone())
        })
    };
    let Some(text) = text.filter(|text| offset <= text.units) else {
        return Located { script, position: None, function: None };
    };
    let lines = registered_lines(identity, &text);
    let line = lines.partition_point(|&start| start <= offset);
    let position = line.checked_sub(1).map(|index| (line as u32, offset - lines[index] + 1));
    // The function's name is in the few hundred units around its start.
    let window = |from: u32, to: u32| -> String {
        let (from, to) = (from.min(text.units) as usize, to.min(text.units) as usize);
        if text.ascii {
            text.text[from..to].to_owned()
        } else {
            let all = text.utf16.get_or_init(|| text.text.encode_utf16().collect());
            String::from_utf16_lossy(&all[from..to])
        }
    };
    let before = window(offset.saturating_sub(256), offset);
    let after = window(offset, offset.saturating_add(256));
    Located { script, position, function: function_name(&before, &after) }
}

// Publish the lazy line table and its registry charge under the same lock as
// eviction/release. The usual already-built lookup remains lock-free.
fn registered_lines(identity: (u64, u32), script: &Arc<Script>) -> &[u32] {
    if let Some(lines) = script.lines.get() { return lines; }
    let mut registry = registry().lock().unwrap_or_else(|e| e.into_inner());
    let mut added = 0;
    let lines = script.lines.get_or_init(|| {
        let lines = line_starts(&script.text);
        added = 4 * lines.len();
        lines
    });
    if registry.scripts.get(&identity).is_some_and(|held| Arc::ptr_eq(held, script)) {
        registry.bytes += added;
    }
    lines
}

/// The 1-based line and column (UTF-16 units) of the place `delta` bytes
/// after the start of a function whose text starts at UTF-16 offset `start`
/// of a registered script: a call site.
pub(crate) fn position_after(identity: (u64, u32), start: u32, delta: u32) -> Option<(u32, u32)> {
    let script = lookup(identity)?;
    let text: &str = &script.text;
    // CreateDynamicFunction shows its code with the name `anonymous`, which
    // the text it parses and counts sites in does not have
    // (`units::Runtime` compiling a dynamic function).
    let delta = match dynamic_function_name(text) {
        Some(at) if start < at && start + delta >= at => delta + "anonymous".len() as u32,
        _ => delta,
    };
    let offset = if script.ascii {
        let at = start.checked_add(delta)?;
        (at as usize <= text.len()).then_some(at)?
    } else {
        // The byte at which the function starts, then the units of `delta`
        // bytes after it.
        let mut units = 0_u32;
        let mut byte = text.len();
        for (index, c) in text.char_indices() {
            if units >= start {
                byte = index;
                break;
            }
            units += c.len_utf16() as u32;
        }
        let end = byte.checked_add(delta as usize).filter(|end| *end <= text.len() && text.is_char_boundary(*end))?;
        start + text[byte..end].encode_utf16().count() as u32
    };
    let lines = registered_lines(identity, &script);
    let line = lines.partition_point(|&at| at <= offset);
    let first = *lines.get(line.checked_sub(1)?)?;
    Some((line as u32, offset - first + 1))
}

/// Where `anonymous` is in the text CreateDynamicFunction shows, `(function
/// anonymous(` or one of its generator and async forms.
fn dynamic_function_name(text: &str) -> Option<u32> {
    ["(function anonymous(", "(function* anonymous(", "(async function anonymous(", "(async function* anonymous("]
        .iter()
        .find(|prefix| text.starts_with(*prefix))
        .map(|prefix| (prefix.len() - "anonymous(".len()) as u32)
}

/// The UTF-16 offsets at which the lines of a script start. Line terminators
/// are LF, CR, CR LF, U+2028 and U+2029, as in the language's grammar.
fn line_starts(text: &str) -> Box<[u32]> {
    let mut starts = vec![0_u32];
    let mut offset = 0_u32;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        offset += c.len_utf16() as u32;
        match c {
            '\r' => {
                if chars.next_if_eq(&'\n').is_some() {
                    offset += 1;
                }
                starts.push(offset);
            }
            '\n' | '\u{2028}' | '\u{2029}' => starts.push(offset),
            _ => {}
        }
    }
    starts.into_boxed_slice()
}

fn identifier_char(c: char) -> bool {
    c == '$' || c == '_' || c.is_alphanumeric() || c == '\u{200c}' || c == '\u{200d}'
}

/// The name a stack trace shows for the function whose text is `after`, with
/// `before` the text that precedes it: a declared or method name (`get x`
/// for an accessor, `new C` for a class constructor), else the name the
/// function takes from the binding or property it initializes (`f = () =>`,
/// `f: function () {}`), else none.
fn function_name(before: &str, after: &str) -> Option<String> {
    let inferred = || inferred_name(before);
    let text = after.trim_start();
    let (first, tail) = split_word(text);
    match first {
        "class" => {
            let (name, _) = split_word(tail);
            let name = Some(name).filter(|name| !name.is_empty() && *name != "extends").map(str::to_owned).or_else(inferred);
            return Some(format!("new {}", name.as_deref().unwrap_or("<anonymous>")));
        }
        "function" => return declared_function(tail).or_else(inferred),
        "async" => {
            let (second, rest) = split_word(tail);
            if second == "function" {
                return declared_function(rest).or_else(inferred);
            }
            if is_arrow(tail) {
                return inferred();
            }
        }
        _ => {}
    }
    if is_arrow(text) {
        return inferred();
    }
    method_name(text)
}

/// The identifier at the start of `text` (after white space) and the text
/// after it; empty when there is none.
fn split_word(text: &str) -> (&str, &str) {
    let text = text.trim_start();
    let length = text.find(|c: char| !identifier_char(c)).unwrap_or(text.len());
    text.split_at(length)
}

/// Whether `text` starts an arrow function: parenthesized parameters or one
/// identifier, then `=>`.
fn is_arrow(text: &str) -> bool {
    let text = text.trim_start();
    if text.starts_with('(') {
        return arrow_after_parameters(text);
    }
    let (word, rest) = split_word(text);
    !word.is_empty() && rest.trim_start().starts_with("=>")
}

/// The name after `function` (and an optional `*`).
fn declared_function(rest: &str) -> Option<String> {
    let rest = rest.trim_start();
    let rest = rest.strip_prefix('*').unwrap_or(rest);
    let (name, _) = split_word(rest);
    (!name.is_empty()).then(|| name.to_owned())
}

/// Whether the parenthesized parameters at the start of `text` are followed
/// by `=>`.
fn arrow_after_parameters(text: &str) -> bool {
    let mut depth = 0_usize;
    for (index, c) in text.char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return text[index + 1..].trim_start().starts_with("=>");
                }
            }
            _ => {}
        }
    }
    false
}

/// The name of a method, accessor or class element whose text is `text`.
fn method_name(text: &str) -> Option<String> {
    let mut rest = text;
    let mut accessor = None;
    loop {
        let (keyword, probe) = split_word(rest);
        let modifier = matches!(keyword, "static" | "async" | "get" | "set");
        // A modifier is a method's own name when `(` follows it.
        if !modifier || probe.trim_start().starts_with(['(', '=']) {
            break;
        }
        if keyword == "get" || keyword == "set" {
            accessor = Some(keyword);
        }
        rest = probe;
    }
    let rest = rest.trim_start();
    let rest = rest.strip_prefix('*').map_or(rest, str::trim_start);
    let key = if let Some(tail) = rest.strip_prefix('#') {
        let (name, _) = split_word(tail);
        format!("#{name}")
    } else if rest.starts_with(['"', '\'']) {
        let quote = rest.chars().next()?;
        let end = rest[1..].find(quote)?;
        rest[1..1 + end].to_owned()
    } else {
        let (name, _) = split_word(rest);
        if name.is_empty() {
            return None;
        }
        name.to_owned()
    };
    Some(match accessor {
        Some(kind) => format!("{kind} {key}"),
        None => key,
    })
}

/// The name an anonymous function takes from what precedes it: the binding
/// or property before `=` or `:`.
fn inferred_name(before: &str) -> Option<String> {
    let mut text = before.trim_end();
    text = text.strip_suffix('(').map_or(text, str::trim_end);
    let operator = text.chars().next_back()?;
    match operator {
        '=' => {
            let head = &text[..text.len() - 1];
            if head.ends_with(['=', '!', '<', '>']) {
                return None;
            }
            text = head.strip_suffix(['|', '&', '?']).unwrap_or(head);
            text = text.strip_suffix(['|', '&', '?']).unwrap_or(text).trim_end();
        }
        ':' => text = text[..text.len() - 1].trim_end(),
        _ => return None,
    }
    if let Some(head) = text.strip_suffix(['"', '\'']) {
        let quote = text.chars().next_back()?;
        let start = head.rfind(quote)?;
        return Some(head[start + 1..].to_owned());
    }
    let start = text.rfind(|c: char| !identifier_char(c)).map_or(0, |at| at + text[at..].chars().next().map_or(1, char::len_utf8));
    let name = &text[start..];
    let private = text[..start].ends_with('#');
    (!name.is_empty() && !name.starts_with(|c: char| c.is_ascii_digit()))
        .then(|| if private { format!("#{name}") } else { name.to_owned() })
}

/// `register` and `set_name` in one step: keep `text` and show `name` for it
/// in stack traces.
pub fn register_named(text: &str, name: &str) -> (u64, u32) {
    let identity = register(text);
    set_name(identity, name);
    identity
}

thread_local! {
    /// The scripts registered inside `transient` on this thread, held.
    #[cfg(not(offscript_compact))]
    static SNAPSHOT_SOURCE: std::cell::RefCell<Option<Arc<crate::units::DynamicRequest>>> = const { std::cell::RefCell::new(None) };
    static TRANSIENT: std::cell::RefCell<Option<Vec<HeldScript>>> = const { std::cell::RefCell::new(None) };
}

/// Make a large source-only snapshot available to registrations made during
/// compilation. Share its immutable request rather than copying the source.
/// Realm name maps, parameter buffers and oversized backing capacity must not
/// be retained just to keep text alive. Tiny scripts keep owned text. Nested
/// and error paths restore the pin. Slack is at most 1/8 of the text or
/// 64 KiB, whichever is smaller; registry accounting includes that capacity.
#[cfg(not(offscript_compact))]
pub(crate) fn with_snapshot_source<R>(request: &Arc<crate::units::DynamicRequest>, f: impl FnOnce() -> R) -> R {
    if request.body.len() < 64 << 10 || request.names.capacity() != 0
        || request.parameters.capacity() != 0
        || request.body.capacity() - request.body.len() > (request.body.len() / 8).min(64 << 10) {
        return f();
    }
    struct Restore(Option<Arc<crate::units::DynamicRequest>>);
    impl Drop for Restore {
        fn drop(&mut self) { SNAPSHOT_SOURCE.with(|slot| { *slot.borrow_mut() = self.0.take(); }); }
    }
    let _restore = Restore(SNAPSHOT_SOURCE.with(|slot| slot.borrow_mut().replace(request.clone())));
    f()
}

/// Run `f`, registering the scripts it registers as text that a dynamic unit
/// needs only while the unit is alive, and return their holds with its
/// result. A script registered by other means, before or later, stays.
pub(crate) fn transient<R>(f: impl FnOnce() -> R) -> (R, Vec<HeldScript>) {
    let previous = TRANSIENT.with(|held| held.borrow_mut().replace(Vec::new()));
    let result = f();
    let held = TRANSIENT.with(|held| std::mem::replace(&mut *held.borrow_mut(), previous)).unwrap_or_default();
    (result, held)
}

/// A dynamic unit's hold on the text of a script it was compiled from
/// (`transient`). Releasing the last hold of a script registered only by
/// dynamic units removes its text from the registry: a unit's functions
/// need it only while the unit is alive. Dropping a hold instead keeps the
/// text, as `register` would.
pub struct HeldScript {
    script: Weak<Script>,
    identity: (u64, u32),
}

/// Reflection registrations owned by a prepared program and its linked stores.
/// Unlike portable artifact holds, these cannot outlive the executable owner.
#[derive(Default)]
pub(crate) struct ProgramSources(pub(crate) Vec<HeldScript>);

impl Drop for ProgramSources {
    fn drop(&mut self) {
        for source in self.0.drain(..) { source.release(); }
    }
}

impl HeldScript {
    pub(crate) fn identity(&self) -> (u64, u32) { self.identity }

    /// The unit holding this can no longer run: drop the text unless another
    /// unit holds it or something else registered it.
    pub(crate) fn release(mut self) {
        let Some(script) = std::mem::take(&mut self.script).upgrade() else { return };
        if script.holders.fetch_sub(1, Ordering::AcqRel) != 1 || !script.transient.load(Ordering::Relaxed) {
            return;
        }
        let mut registry = registry().lock().unwrap_or_else(|e| e.into_inner());
        // A hold taken meanwhile, or another registration, keeps it.
        if script.holders.load(Ordering::Acquire) == 0
            && script.transient.load(Ordering::Relaxed)
            && registry.scripts.get(&self.identity).is_some_and(|current| Arc::ptr_eq(current, &script))
        {
            registry.scripts.remove(&self.identity);
            registry.bytes -= script.weight();
        }
    }
}

impl Drop for HeldScript {
    fn drop(&mut self) {
        // Evicted already, or released.
        let Some(script) = self.script.upgrade() else { return };
        script.transient.store(false, Ordering::Relaxed);
        script.holders.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Inside `transient`, hold `script`; outside, make it permanent.
fn note_registration(identity: (u64, u32), script: &Arc<Script>) {
    TRANSIENT.with(|held| match held.borrow_mut().as_mut() {
        Some(held) => {
            script.holders.fetch_add(1, Ordering::AcqRel);
            held.push(HeldScript { script: Arc::downgrade(script), identity });
        }
        None => script.transient.store(false, Ordering::Relaxed),
    });
}

fn registry() -> &'static Mutex<Registry> {
    static REGISTRY: OnceLock<Mutex<Registry>> = OnceLock::new();
    REGISTRY.get_or_init(Mutex::default)
}

/// Keep `text` for the host import and return its identity. Scripts with the
/// same identity share one copy.
pub fn register(text: &str) -> (u64, u32) {
    // Text that `register_owned` keeps is found by address, without hashing
    // it again.
    if let Some(identity) = owned_identity(&registry().lock().unwrap_or_else(|e| e.into_inner()), text) {
        return identity;
    }
    let identity = jawsm::script_identity(text);
    insert(identity, text);
    identity
}

/// The identity of `text` when it is the text of a script `register_owned`
/// keeps.
fn owned_identity(registry: &Registry, text: &str) -> Option<(u64, u32)> {
    let address = text.as_ptr() as usize;
    registry
        .owned
        .iter()
        .find(|(owned, identity)| {
            *owned == address
                && registry
                    .scripts
                    .get(identity)
                    .is_some_and(|script| std::ptr::eq(script.text.as_ref(), text))
        })
        .map(|&(_, identity)| identity)
}

/// `register` for text whose identity the compiler already computed.
pub(crate) fn register_identified(identity: (u64, u32), text: &str) {
    insert(identity, text);
}

/// A registered script's text, shared with the registry.
#[derive(Clone)]
pub struct Registered(Arc<Script>);

impl Registered {
    pub(crate) fn retained_bytes(&self) -> usize {
        self.0.weight()
    }
}

impl std::ops::Deref for Registered {
    type Target = str;
    fn deref(&self) -> &str {
        &self.0.text
    }
}

/// The registered script with this identity, shared with the registry.
pub(crate) fn retain(identity: (u64, u32)) -> Option<Registered> {
    lookup(identity).map(Registered)
}

/// `register_owned`, naming the script for stack traces (`set_name`): a
/// page's scripts, each read from its own file.
pub fn register_owned_named(text: String, name: &str) -> Registered {
    let identity = jawsm::script_identity(&text);
    set_name(identity, name);
    register_owned_with(identity, text)
}

/// `register` that keeps `text` itself rather than a copy, and returns it:
/// a host that reads a script to run it then holds the text once.
pub fn register_owned(text: String) -> Registered {
    let identity = jawsm::script_identity(&text);
    register_owned_with(identity, text)
}

fn register_owned_with(identity: (u64, u32), text: String) -> Registered {
    let script = insert_script(identity, text.into_boxed_str());
    let mut registry = registry().lock().unwrap_or_else(|e| e.into_inner());
    let address = script.text.as_ptr() as usize;
    // Forget addresses whose text the registry no longer holds; the list
    // stays as long as the scripts a host holds this way.
    let scripts = std::mem::take(&mut registry.owned);
    registry.owned = scripts
        .into_iter()
        .filter(|(owned, identity)| {
            registry
                .scripts
                .get(identity)
                .is_some_and(|script| script.text.as_ptr() as usize == *owned)
        })
        .collect();
    if !registry.owned.iter().any(|&(owned, _)| owned == address) {
        registry.owned.push((address, identity));
    }
    Registered(script)
}

/// `register` without computing the identity now (about 4 cycles per UTF-16
/// unit, 2.5 ms for a 2.6 MB script): the first lookup that misses computes
/// the identities of all text registered this way.
pub(crate) fn register_unhashed(text: &str) {
    let units = if text.is_ascii() { text.len() } else { text.encode_utf16().count() };
    let Ok(units) = u32::try_from(units) else {
        return register_identified(jawsm::script_identity(text), text);
    };
    let mut registry = registry().lock().unwrap_or_else(|e| e.into_inner());
    // Already kept by `register_owned`.
    if owned_identity(&registry, text).is_some() {
        return;
    }
    registry.bytes += text.len();
    registry.pending.push((text.into(), units));
    if registry.bytes > CAPACITY {
        hash_pending(&mut registry, None);
    }
}

/// Identify the pending text of `units` UTF-16 units, or all of it.
fn hash_pending(registry: &mut Registry, units: Option<u32>) {
    let (hash, keep): (Vec<_>, Vec<_>) = std::mem::take(&mut registry.pending)
        .into_iter()
        .partition(|(_, length)| units.is_none_or(|units| units == *length));
    registry.pending = keep;
    for (text, _) in hash {
        registry.bytes -= text.len();
        insert_into(registry, jawsm::script_identity(&text), text);
    }
}

fn insert(identity: (u64, u32), text: &str) {
    {
        let mut registry = registry().lock().unwrap_or_else(|e| e.into_inner());
        registry.clock += 1;
        let clock = registry.clock;
        if let Some(script) = registry.scripts.get(&identity) {
            script.used.store(clock, Ordering::Relaxed);
            note_registration(identity, script);
            return;
        }
    }
    #[cfg(not(offscript_compact))]
    let owner = SNAPSHOT_SOURCE.with(|slot| slot.borrow().as_ref()
        .filter(|request| std::ptr::eq(request.body.as_str(), text)).cloned());
    #[cfg(not(offscript_compact))]
    if let Some(owner) = owner {
        let mut registry = registry().lock().unwrap_or_else(|e| e.into_inner());
        insert_text_into(&mut registry, identity, ScriptText::Snapshot(owner));
        return;
    }
    insert_script(identity, text.into());
}

fn insert_script(identity: (u64, u32), text: Box<str>) -> Arc<Script> {
    let mut registry = registry().lock().unwrap_or_else(|e| e.into_inner());
    insert_into(&mut registry, identity, text)
}

fn insert_into(registry: &mut Registry, identity: (u64, u32), text: Box<str>) -> Arc<Script> {
    insert_text_into(registry, identity, ScriptText::Owned(text))
}

fn insert_text_into(registry: &mut Registry, identity: (u64, u32), text: ScriptText) -> Arc<Script> {
    registry.clock += 1;
    let clock = registry.clock;
    if let Some(script) = registry.scripts.get(&identity) {
        script.used.store(clock, Ordering::Relaxed);
        note_registration(identity, script);
        return script.clone();
    }
    let script = Arc::new(Script {
        ascii: text.is_ascii(),
        text,
        utf16: OnceLock::new(),
        lines: OnceLock::new(),
        units: identity.1,
        used: clock.into(),
        transient: AtomicBool::new(true),
        holders: AtomicUsize::new(0),
    });
    note_registration(identity, &script);
    registry.bytes += script.weight();
    registry.scripts.insert(identity, script.clone());
    while registry.bytes > CAPACITY && registry.scripts.len() > 1 {
        let Some((&oldest, _)) = registry
            .scripts
            .iter()
            .filter(|(key, _)| **key != identity)
            .min_by_key(|(_, script)| script.used.load(Ordering::Relaxed))
        else {
            break;
        };
        if let Some(evicted) = registry.scripts.remove(&oldest) {
            registry.bytes -= evicted.weight();
        }
    }
    script
}

fn lookup(identity: (u64, u32)) -> Option<Arc<Script>> {
    let mut registry = registry().lock().unwrap_or_else(|e| e.into_inner());
    if !registry.scripts.contains_key(&identity) && !registry.pending.is_empty() {
        hash_pending(&mut registry, Some(identity.1));
    }
    registry.clock += 1;
    let clock = registry.clock;
    let script = registry.scripts.get(&identity)?;
    script.used.store(clock, Ordering::Relaxed);
    Some(script.clone())
}

/// Write the UTF-16 units of a script starting at unit `start`, as
/// little-endian bytes, filling `out`. Returns false outside the script.
fn copy_units(script: &Script, start: usize, out: &mut [u8]) -> bool {
    let count = out.len() / 2;
    let Some(end) = start.checked_add(count).filter(|&end| end <= script.units as usize) else {
        return false;
    };
    if script.ascii {
        for (pair, &byte) in out.chunks_exact_mut(2).zip(&script.text.as_bytes()[start..end]) {
            pair.copy_from_slice(&[byte, 0]);
        }
    } else {
        let all = script
            .utf16
            .get_or_init(|| script.text.encode_utf16().collect());
        for (pair, unit) in out.chunks_exact_mut(2).zip(&all[start..end]) {
            pair.copy_from_slice(&unit.to_le_bytes());
        }
    }
    true
}

/// Read `count` UTF-16 code units (little-endian bytes) from the registered script
/// identified by `identity` starting at `start`, returning `None` if unavailable.
#[cfg(any(
    all(feature = "unikernel-vm", target_os = "linux", target_arch = "x86_64"),
    target_arch = "wasm32"
))]
pub(crate) fn read_units_for_host(identity: (u64, u32), start: usize, count: usize) -> Option<Vec<u8>> {
    let script = lookup(identity)?;
    let byte_len = count.checked_mul(2)?;
    let mut out = vec![0u8; byte_len];
    copy_units(&script, start, &mut out).then_some(out)
}

/// Provide the `script_source` import to every guest linked here.
pub(crate) fn link<T: crate::embedding::Host>(linker: &mut wasmtime::Linker<T>) -> wasmtime::Result<()> {
    use wasmtime::{Caller, error::Context};
    linker.func_wrap(
        "offscript:js",
        "script_source",
        |mut caller: Caller<'_, T>,
         low: i32,
         high: i32,
         length: i32,
         start: i32,
         destination: i32,
         count: i32|
         -> wasmtime::Result<i32> {
            caller.data_mut().runtime_charge(count.max(0) as usize * 2)?;
            let identity = (u64::from(low as u32) | u64::from(high as u32) << 32, length as u32);
            let (Some(script), Ok(start), Ok(count), Ok(destination)) = (
                lookup(identity),
                usize::try_from(start),
                usize::try_from(count),
                usize::try_from(destination),
            ) else {
                return Ok(-1);
            };
            let memory = caller
                .get_cached_export(export_key!("memory"))
                .and_then(|export| export.into_memory())
                .context("script source memory")?;
            // Write straight into guest memory: no intermediate buffer.
            let Some(out) = count
                .checked_mul(2)
                .and_then(|bytes| destination.checked_add(bytes).map(|end| destination..end))
                .and_then(|range| memory.data_mut(&mut caller).get_mut(range))
            else {
                return Ok(-1);
            };
            Ok(if copy_units(&script, start, out) { count as i32 } else { -1 })
        },
    )?;
    Ok(())
}

/// Append the registered text of `scripts` to `wasm` as a custom section, when
/// embedding is enabled. Does nothing without scripts.
pub(crate) fn embed<'a>(wasm: Vec<u8>, scripts: impl IntoIterator<Item = &'a (u64, u32)>) -> Vec<u8> {
    let scripts: Vec<&(u64, u32)> = scripts.into_iter().collect();
    // Names (a bundle's module paths) travel with the module whether or not
    // the text does: a host in another process shows them in stack traces.
    let wasm = append_names(wasm, scripts.iter().copied());
    if EMBED.load(Ordering::Relaxed) {
        append_section(wasm, scripts)
    } else {
        wasm
    }
}

/// The custom section of script names (`set_name`) a module carries:
/// (hash, units, name length, name) per named script.
pub const NAMES_SECTION: &str = "offscript.script_names";

fn append_names<'a>(wasm: Vec<u8>, scripts: impl IntoIterator<Item = &'a (u64, u32)>) -> Vec<u8> {
    let registry = registry().lock().unwrap_or_else(|e| e.into_inner());
    let mut payload = Vec::new();
    for &identity in scripts {
        let Some(name) = registry.names.get(&identity) else { continue };
        payload.extend_from_slice(&identity.0.to_le_bytes());
        payload.extend_from_slice(&identity.1.to_le_bytes());
        payload.extend_from_slice(&(name.len() as u32).to_le_bytes());
        payload.extend_from_slice(name.as_bytes());
    }
    drop(registry);
    if payload.is_empty() { return wasm; }
    custom_section(wasm, NAMES_SECTION, &payload)
}

pub(crate) fn custom_section(mut wasm: Vec<u8>, name: &str, payload: &[u8]) -> Vec<u8> {
    wasm.push(0);
    let mut section = Vec::with_capacity(payload.len() + name.len() + 16);
    leb128(&mut section, name.len() as u64);
    section.extend_from_slice(name.as_bytes());
    section.extend_from_slice(payload);
    leb128(&mut wasm, section.len() as u64);
    wasm.extend_from_slice(&section);
    wasm
}

fn append_section<'a>(mut wasm: Vec<u8>, scripts: impl IntoIterator<Item = &'a (u64, u32)>) -> Vec<u8> {
    let mut payload = Vec::new();
    for &identity in scripts {
        let Some(script) = lookup(identity) else { continue };
        payload.extend_from_slice(&identity.0.to_le_bytes());
        payload.extend_from_slice(&identity.1.to_le_bytes());
        payload.extend_from_slice(&(script.text.len() as u32).to_le_bytes());
        payload.extend_from_slice(script.text.as_bytes());
    }
    if payload.is_empty() {
        return wasm;
    }
    wasm.push(0);
    let mut section = Vec::with_capacity(payload.len() + SECTION.len() + 16);
    leb128(&mut section, SECTION.len() as u64);
    section.extend_from_slice(SECTION.as_bytes());
    section.extend_from_slice(&payload);
    leb128(&mut wasm, section.len() as u64);
    wasm.extend_from_slice(&section);
    wasm
}

fn leb128(out: &mut Vec<u8>, mut value: u64) {
    loop {
        let byte = (value & 0x7f) as u8;
        value >>= 7;
        if value == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

fn read_leb128(bytes: &[u8], at: &mut usize) -> Option<u64> {
    let mut value = 0_u64;
    for shift in (0..64).step_by(7) {
        let byte = *bytes.get(*at)?;
        *at += 1;
        value |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Some(value);
        }
    }
    None
}

/// Register the text a module carries as `offscript.sources`, if any, so the
/// host import can answer for it. Other modules are left alone. Call this
/// before instantiating a module that came from bytes.
pub fn load_embedded(wasm: &[u8]) -> Result<()> {
    ensure!(wasm.get(..4) == Some(b"\0asm"), "not a Wasm module");
    let mut at = 8;
    while at < wasm.len() {
        let id = wasm[at];
        at += 1;
        let size = read_leb128(wasm, &mut at).filter(|&size| size <= usize::MAX as u64);
        let size = size.map(|size| size as usize);
        let end = size
            .and_then(|size| at.checked_add(size))
            .filter(|&end| end <= wasm.len());
        let Some(end) = end else {
            anyhow::bail!("truncated Wasm section");
        };
        if id == 0 {
            let section = &wasm[at..end];
            let mut cursor = 0;
            let name = read_leb128(section, &mut cursor)
                .and_then(|length| section.get(cursor..cursor.checked_add(length as usize)?));
            if name == Some(SECTION.as_bytes()) {
                read_section(&section[cursor + SECTION.len()..])?;
            } else if name == Some(NAMES_SECTION.as_bytes()) {
                read_names(&section[cursor + NAMES_SECTION.len()..])?;
            }
        }
        at = end;
    }
    Ok(())
}

fn read_names(mut payload: &[u8]) -> Result<()> {
    while !payload.is_empty() {
        ensure!(payload.len() >= 16, "truncated script name record");
        let identity = (u64::from_le_bytes(payload[..8].try_into()?), u32::from_le_bytes(payload[8..12].try_into()?));
        let length = u32::from_le_bytes(payload[12..16].try_into()?) as usize;
        payload = &payload[16..];
        ensure!(payload.len() >= length, "truncated script name");
        set_name(identity, std::str::from_utf8(&payload[..length])?);
        payload = &payload[length..];
    }
    Ok(())
}

fn read_section(mut payload: &[u8]) -> Result<()> {
    while !payload.is_empty() {
        ensure!(payload.len() >= 16, "truncated script record");
        let hash = u64::from_le_bytes(payload[..8].try_into()?);
        let units = u32::from_le_bytes(payload[8..12].try_into()?);
        let length = u32::from_le_bytes(payload[12..16].try_into()?) as usize;
        payload = &payload[16..];
        ensure!(payload.len() >= length, "truncated script text");
        let text = std::str::from_utf8(&payload[..length])?;
        ensure!(
            jawsm::script_identity(text) == (hash, units),
            "script text does not match its identity"
        );
        insert((hash, units), text);
        payload = &payload[length..];
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A dynamic unit's text leaves the registry with the last unit that
    /// holds it, unless something else registered it; a hold that is only
    /// dropped (the unit was not released) keeps it.
    #[test]
    fn transient_texts_leave_with_their_last_hold() {
        let text = "function transientHoldOne() { return 1; }";
        let identity = jawsm::script_identity(text);
        let ((), first) = transient(|| register_identified(identity, text));
        let ((), second) = transient(|| register_identified(identity, text));
        assert_eq!((first.len(), second.len()), (1, 1));
        first.into_iter().for_each(HeldScript::release);
        assert!(lookup(identity).is_some(), "the other unit's hold keeps the text");
        second.into_iter().for_each(HeldScript::release);
        assert!(lookup(identity).is_none(), "the last release drops the text");

        let kept = "function transientHoldTwo() { return 2; }";
        let identity = jawsm::script_identity(kept);
        let ((), held) = transient(|| register_identified(identity, kept));
        drop(held);
        assert!(lookup(identity).is_some(), "a dropped hold keeps the text");

        let shared = "function transientHoldThree() { return 3; }";
        let identity = jawsm::script_identity(shared);
        let ((), held) = transient(|| register_identified(identity, shared));
        register_identified(identity, shared);
        held.into_iter().for_each(HeldScript::release);
        assert!(lookup(identity).is_some(), "an ordinary registration keeps the text");
    }

    #[test]
    fn both_stack_position_paths_charge_lazy_lines_before_release() {
        let text = "// stackLineAccounting é\r\nfunction stackLineAccounting() { return 1; }";
        let identity = jawsm::script_identity(text);
        let ((), held) = transient(|| register_identified(identity, text));
        let start = text.find("function").unwrap();
        assert_eq!(position_after(identity, 0, start as u32), Some((2, 1)));
        let units = text[..start].encode_utf16().count() as u32;
        assert_eq!(locate(identity, units).position, Some((2, 1)));
        {
            let registry = registry().lock().unwrap_or_else(|e| e.into_inner());
            let actual: usize = registry.scripts.values().map(|script| script.weight()).sum::<usize>()
                + registry.pending.iter().map(|(text, _)| text.len()).sum::<usize>();
            assert_eq!(registry.bytes, actual, "lazy line memory must be charged exactly once");
        }
        held.into_iter().for_each(HeldScript::release);
        assert!(lookup(identity).is_none());
    }

    #[test]
    fn units_are_utf16_slices_of_the_text() {
        let identity = register("ab\u{1F600}cd");
        let script = lookup(identity).unwrap();
        assert_eq!(identity.1, 6);
        let mut out = [0_u8; 6];
        assert!(copy_units(&script, 1, &mut out));
        assert_eq!(out, [b'b', 0, 0x3d, 0xd8, 0x00, 0xde]);
        assert!(!copy_units(&script, 5, &mut [0_u8; 4]));
        let ascii = lookup(register("xyz")).unwrap();
        let mut out = [0_u8; 6];
        assert!(copy_units(&ascii, 0, &mut out));
        assert_eq!(out, [b'x', 0, b'y', 0, b'z', 0]);
    }

    #[test]
    fn embedded_text_survives_a_round_trip() {
        let text = "function f() { return 'embedded'; }";
        let identity = register(text);
        let module = append_section(b"\0asm\x01\0\0\0".to_vec(), &[identity]);
        assert!(module.len() > 8 + text.len());
        // Without scripts, or with embedding off, the module is unchanged.
        assert_eq!(append_section(b"\0asm\x01\0\0\0".to_vec(), &[]).len(), 8);
        assert_eq!(embed(b"\0asm\x01\0\0\0".to_vec(), &[identity]).len(), 8);
        load_embedded(&module).unwrap();
        load_embedded(b"\0asm\x01\0\0\0").unwrap();
        assert!(load_embedded(b"nope").is_err());
    }
}
