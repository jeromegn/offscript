//! Immutable UTF-16 name index and guarded, bounded runtime map-slot caches.
pub(crate) mod compact_ic;
pub(crate) mod hot_reads;
pub(crate) mod method_pair;
mod method_sites;
pub(crate) mod shape_layout;
pub(crate) use method_sites::inline_loop_calls;
pub(crate) use method_sites::{install_interpreter_leaf, interpreter_read};

use anyhow::{Context, Result, ensure};
use std::collections::HashMap;
pub(crate) const SITE_BYTES: usize = 32;

pub(crate) fn mega_ic_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("OFFSCRIPT_MEGA_IC").is_none_or(|v| v != "0"))
}

/// The incoming reference has already passed the array cast. Keep it typed
/// while combining the dense bound and unallocated tail as a uint32. These
/// reads must also work in linked units without calling back into the runtime.
pub(crate) const ARRAY_LENGTH_I32: &str =
    "local.tee $fs_length_array struct.get $Array $length
     local.get $fs_length_array struct.get $Array $sparse_tail i32.add";

pub(crate) fn add_array_length_local(function: &mut tarnik_ast::WatFunction) {
    function.add_local_exact("$fs_length_array", WasmType::ref_null("$Array"));
}

use tarnik_ast::{Global, WasmType, WatInstruction as W, WatModule, cursor::InstructionsCursor};

/// Reuse the existing offset/length table for reverse lookup. Sorting is stable:
/// zero-length data can share an offset with the following segment, so preserve
/// the old linear search's first match rather than inventing a new tie breaker.
pub(crate) fn ordered_names<'a>(data: impl IntoIterator<Item = &'a (usize, Vec<u8>)>) -> Result<Vec<u8>> {
    let mut names: Vec<_> = data.into_iter().collect();
    names.sort_by_key(|(offset, _)| *offset);
    let mut table = i32::try_from(names.len())?.to_le_bytes().to_vec();
    for (offset, value) in names {
        ensure!(value.len() % 2 == 0, "name table contains non-UTF-16 data");
        table.extend(i32::try_from(*offset)?.to_le_bytes());
        table.extend(i32::try_from(value.len() / 2)?.to_le_bytes());
    }
    Ok(table)
}

/// `units`: a separately compiled runtime also searches a linked unit's names.
fn reverse_lookup(module: &mut WatModule, units: bool) -> Result<()> {
    // Two-way cache, private to this module/instance. Only
    // compiled names <=64 UTF-16 units are retained; arbitrary dynamic names
    // never enter. At most 128 strings plus two 128-entry arrays remain rooted.
    // Keep the more recently used entry first in each pair. A direct-mapped
    // cache made common Object.keys/JSON names repeatedly allocate depending
    // on unrelated strings' compiled offsets; a pair tolerates those collisions
    // without increasing the retained-name budget or adding another GC root.
    // A String primitive is immutable; Object.keys arrays and boxed wrappers
    // remain fresh. Even reading/caching every length box bounds this at <46KiB.
    for (name, ty) in [
        ("$fs_name_cache_keys", "$I32Array"),
        ("$fs_name_cache_values", "$AnyrefArray"),
    ] {
        ensure!(!module.globals.contains_key(name), "duplicate name cache");
        module.globals.insert(
            name.into(),
            Global {
                name: name.into(),
                ty: WasmType::ref_null(ty),
                mutable: true,
                init: vec![W::ref_null(WasmType::ref_null(ty))],
            },
        );
    }
    let stamp_atom = matches!(
        module.get_type_by_name("$String"),
        Some(WasmType::Struct(fields))
            if fields.iter().any(|field| field.name.as_deref() == Some("length_box"))
    );
    let f = module
        .get_function_mut("offset_to_string")
        .context("missing reverse name lookup")?;
    for name in [
        "$fs_slot",
        "$fs_low",
        "$fs_high",
        "$fs_mid",
        "$fs_entry",
        "$fs_length",
        "$fs_i",
        "$fs_table",
    ] {
        f.add_local_exact(name, WasmType::I32);
    }
    f.add_local_exact("$fs_cached", WasmType::Anyref);
    f.body.borrow_mut().clear();
    let unit_table = if units {
        "global.get $fs_unit_names
        if
            local.get $target_offset global.get $fs_unit_data_start i32.ge_u
            if global.get $fs_unit_names local.set $fs_table end
        end"
    } else {
        ""
    };
    let stamp = if stamp_atom {
        "local.get $target_offset i32.const 1 i32.sub i32.const 33554431 i32.lt_u
         if
             local.get $result ref.as_non_null struct.get $String $length_box ref.is_null
             if
                 local.get $result ref.as_non_null
                 local.get $target_offset i32.const 6 i32.shl i32.const 63 i32.or ref.i31
                 struct.set $String $length_box
             end
         end"
    } else {
        ""
    };
    // High product bits disperse aligned offsets across 64 two-way sets.
    // Bounds and exact tags are unchanged; no cache capacity is added.
    f.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(r#"
        local.get $target_offset i32.const -1028477387 i32.mul
        i32.const 26 i32.shr_u i32.const 1 i32.shl local.set $fs_slot
        global.get $fs_name_cache_values ref.is_null i32.eqz
        if
            global.get $fs_name_cache_keys local.get $fs_slot array.get $I32Array
            local.get $target_offset i32.eq
            if
                global.get $fs_name_cache_values local.get $fs_slot array.get $AnyrefArray
                local.tee $fs_cached ref.is_null i32.eqz
                if local.get $fs_cached ref.cast (ref $String) return end
            end
            global.get $fs_name_cache_keys local.get $fs_slot i32.const 1 i32.add array.get $I32Array
            local.get $target_offset i32.eq
            if
                global.get $fs_name_cache_values local.get $fs_slot i32.const 1 i32.add array.get $AnyrefArray
                local.tee $fs_cached ref.is_null i32.eqz
                if
                    global.get $fs_name_cache_keys local.get $fs_slot i32.const 1 i32.add
                    global.get $fs_name_cache_keys local.get $fs_slot array.get $I32Array array.set $I32Array
                    global.get $fs_name_cache_values local.get $fs_slot i32.const 1 i32.add
                    global.get $fs_name_cache_values local.get $fs_slot array.get $AnyrefArray array.set $AnyrefArray
                    global.get $fs_name_cache_keys local.get $fs_slot local.get $target_offset array.set $I32Array
                    global.get $fs_name_cache_values local.get $fs_slot local.get $fs_cached array.set $AnyrefArray
                    local.get $fs_cached ref.cast (ref $String) return
                end
            end
        end
        global.get $data_offsets_offset local.set $fs_table
        {unit_table}
        local.get $fs_table i32.load local.set $fs_high
        block $found loop $search
            local.get $fs_low local.get $fs_high i32.ge_u br_if $found
            local.get $fs_low local.get $fs_high i32.add i32.const 1 i32.shr_u local.tee $fs_mid
            i32.const 3 i32.shl local.get $fs_table i32.add i32.load offset=4
            local.get $target_offset i32.lt_u
            if
                local.get $fs_mid i32.const 1 i32.add local.set $fs_low
            else
                local.get $fs_mid local.set $fs_high
            end
            br $search
        end end
        local.get $fs_low local.get $fs_table i32.load i32.ge_u
        if ref.null $String return end
        local.get $fs_low i32.const 3 i32.shl local.get $fs_table
        i32.add i32.const 4 i32.add local.tee $fs_entry i32.load
        local.get $target_offset i32.ne if ref.null $String return end
        local.get $fs_entry i32.load offset=4 local.set $fs_length
        local.get $target_offset local.get $fs_length call $fs_memory_utf16_string local.set $result
        {stamp}
        local.get $fs_length i32.const 64 i32.le_u
        if
            global.get $fs_name_cache_values ref.is_null
            if
                i32.const 128 array.new_default $I32Array global.set $fs_name_cache_keys
                ref.null any i32.const 128 array.new $AnyrefArray global.set $fs_name_cache_values
            end
            global.get $fs_name_cache_keys local.get $fs_slot i32.const 1 i32.add
            global.get $fs_name_cache_keys local.get $fs_slot array.get $I32Array array.set $I32Array
            global.get $fs_name_cache_values local.get $fs_slot i32.const 1 i32.add
            global.get $fs_name_cache_values local.get $fs_slot array.get $AnyrefArray array.set $AnyrefArray
            global.get $fs_name_cache_keys local.get $fs_slot local.get $target_offset array.set $I32Array
            global.get $fs_name_cache_values local.get $fs_slot local.get $result array.set $AnyrefArray
        end
        local.get $result
    "#))));
    Ok(())
}

/// Builtin metadata needs a StaticString, without decoding/copying UTF-16 or
/// entering the bounded decoded-name cache. Reuse the sorted offset table.
fn builtin_names(module: &mut WatModule) -> Result<()> {
    let f = module.get_function_mut("fs_data_name").context("missing builtin name lookup")?;
    for name in ["$fs_low", "$fs_high", "$fs_mid", "$fs_table", "$fs_entry"] {
        f.add_local_exact(name, WasmType::I32);
    }
    f.body.borrow_mut().clear();
    f.add_instruction(W::Identifier(crate::allocator::flat_body(r#"
        global.get $data_offsets_offset local.set $fs_table
        global.get $fs_unit_names
        if
            local.get $target_offset global.get $fs_unit_data_start i32.ge_u
            if global.get $fs_unit_names local.set $fs_table end
        end
        local.get $fs_table i32.load local.set $fs_high
        block $done loop $search
            local.get $fs_low local.get $fs_high i32.ge_u br_if $done
            local.get $fs_low local.get $fs_high i32.add i32.const 1 i32.shr_u local.tee $fs_mid
            i32.const 3 i32.shl local.get $fs_table i32.add i32.load offset=4
            local.get $target_offset i32.lt_u
            if
                local.get $fs_mid i32.const 1 i32.add local.set $fs_low
            else
                local.get $fs_mid local.set $fs_high
            end
            br $search
        end end
        local.get $fs_low local.get $fs_table i32.load i32.lt_u
        if
            local.get $fs_low i32.const 3 i32.shl local.get $fs_table
            i32.add i32.const 4 i32.add local.tee $fs_entry i32.load
            local.get $target_offset i32.eq
            if
                local.get $target_offset local.get $fs_entry i32.load offset=4
                call $new_static_string return
            end
        end
        local.get $target_offset call $offset_to_string call $ToString
    "#)));
    Ok(())
}

fn constant(module: &mut WatModule, name: &str, value: i32) {
    module.globals.insert(
        name.into(),
        Global {
            name: name.into(),
            ty: WasmType::I32,
            init: vec![W::I32Const(value)],
            mutable: false,
        },
    );
}

/// The first slot probed for `hash` in a table of `capacity` slots: the high
/// half of a 32x32-bit product, so any capacity works and the table can grow
/// with the number of names instead of doubling (the runtime's
/// `fs_find_static_string` computes the same).
pub(crate) fn index_slot(hash: u32, capacity: usize) -> usize {
    ((u64::from(hash) * capacity as u64) >> 32) as usize
}

/// Build before adding metadata blobs: only the original UTF-16 segments belong
/// in the name table. There are exactly two slots per name (at least two), so
/// the load factor is 1/2, unsuccessful linear probes always terminate at an
/// empty slot, and each added name adds 16 bytes rather than sometimes
/// doubling the table.
pub(crate) fn string_index<'a, I>(data: I) -> Result<Vec<u8>>
where
    I: IntoIterator<Item = &'a (usize, Vec<u8>)>,
    I::IntoIter: Clone,
{
    let data = data.into_iter();
    let count = data.clone().count();
    string_index_with_room(data, count, 0)
}

pub(crate) const LAZY_INDEX_MIN_NAMES: usize = 256;

/// Only larger lazy top units append enough names to amortize spare capacity.
/// Small units retain their compact layout and existing resize thresholds.
/// Reserve
/// at most 4,096 additional names (64 KiB of slots), and at most double the
/// ordinary index. Eager/runtime/dynamic-unit data keeps its compact layout.
pub(crate) fn lazy_string_index<'a, I>(data: I) -> Result<Vec<u8>>
where
    I: IntoIterator<Item = &'a (usize, Vec<u8>)>,
    I::IntoIter: Clone,
{
    let data = data.into_iter();
    let count = data.clone().count();
    let room = if count >= LAZY_INDEX_MIN_NAMES { count.min(4096) } else { 0 };
    string_index_with_room(data, count, room)
}

/// `count` is the number of names in `data`, which a filtered iterator
/// (raw data left out) only knows by counting.
fn string_index_with_room<'a>(
    data: impl Iterator<Item = &'a (usize, Vec<u8>)>,
    count: usize,
    room: usize,
) -> Result<Vec<u8>> {
    let capacity = count
        .checked_add(room)
        .context("string index capacity overflow")?
        .max(1)
        .checked_mul(2)
        .context("string index capacity overflow")?;
    let bytes = capacity
        .checked_mul(8)
        .context("string index size overflow")?;
    ensure!(
        bytes <= i32::MAX as usize,
        "string index exceeds address space"
    );
    let mut table = vec![0_u8; bytes];
    for (offset, value) in data {
        ensure!(value.len() % 2 == 0, "name table contains non-UTF-16 data");
        let offset = i32::try_from(*offset).context("name offset exceeds address space")?;
        ensure!(offset > 0, "zero is reserved for empty name-index slots");
        let length = i32::try_from(value.len() / 2).context("name too long")?;
        let mut hash = 0x811c9dc5_u32;
        for unit in value.as_chunks::<2>().0 {
            hash = (hash ^ u16::from_le_bytes(*unit) as u32).wrapping_mul(16777619);
        }
        let mut slot = index_slot(hash, capacity);
        while table[slot * 8..slot * 8 + 4] != [0; 4] {
            slot = if slot + 1 == capacity { 0 } else { slot + 1 };
        }
        table[slot * 8..slot * 8 + 4].copy_from_slice(&offset.to_le_bytes());
        table[slot * 8 + 4..slot * 8 + 8].copy_from_slice(&length.to_le_bytes());
    }
    Ok(table)
}

/// Small array-like/arguments indices recur across objects. Give them canonical
/// static names so the runtime can avoid formatting and interning each index.
pub(crate) fn small_index_names(module: &mut WatModule) -> Result<Vec<u8>> {
    let mut offsets = Vec::with_capacity(32 * 4);
    for index in 0..32 {
        let name = index
            .to_string()
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        let (offset, _) = module.add_data(name);
        offsets.extend(i32::try_from(offset)?.to_le_bytes());
    }
    Ok(offsets)
}

/// Give each named property read, method lookup and store in `functions`
/// private slot hints: zero-initialized 32-byte cells reserved after the data
/// so far, passed to the `_at` variants (see fs_read_named_property_miss).
/// Returns the number of sites.
pub(crate) fn read_sites(module: &mut WatModule, functions: &[String]) -> Result<usize> {
    let start = module.data_offset.checked_add(3).context("read site alignment overflow")? & !3;
    let next = place_read_sites(module, functions, start)?;
    module.data_offset = next;
    Ok((next - start) / SITE_BYTES)
}

/// `read_sites` with the cells from `start` (4-aligned) on, without
/// reserving them in the module's data: a script unit places them after its
/// data, which its entry copies in, and zeroes them itself, so that the
/// cells cost no bytes in its Wasm. Returns the end of the cells.
pub(crate) fn place_read_sites(module: &mut WatModule, functions: &[String], start: usize) -> Result<usize> {
    ensure!(start % 4 == 0, "read sites must be aligned");
    let mut next = start;
    let top = crate::backend::top_level(module);
    let relocatable=module.unit_data_base.is_some();
    let length = length_name(module);
    let prototype = name_offset(module, "prototype");
    let native_string_methods: std::collections::BTreeSet<i32> = if crate::native_ops::enabled("STRING") {
        ["charCodeAt", "charAt", "codePointAt"].into_iter()
            .filter_map(|name| module.data_offset_of(&name.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>()))
            .filter_map(|offset| i32::try_from(offset).ok()).collect()
    } else { Default::default() };
    let string_methods: std::collections::BTreeSet<i32> = ["charCodeAt", "charAt", "slice", "substring", "indexOf", "startsWith", "endsWith", "includes"]
        .into_iter().filter_map(|name| module.data_offset_of(&name.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>()))
        .filter_map(|offset| i32::try_from(offset).ok()).collect();
    // Deferred bodies (and shared creators) were removed after this list was
    // collected. A missing name uses WatModule's compatibility scan for
    // in-place renames; doing that for every deleted stub is quadratic. This
    // phase never renames functions, so reject known-absent names once. Keep
    // the original lookup for present names, including its alias/rename rules.
    // Profiling opt-out changes only lookup work, never the emitted artifact.
    let present = std::env::var_os("OFFSCRIPT_PROFILE_LINEAR_READ_SITES").is_none().then(|| {
        module.function_keys().into_iter()
            .map(|key| module.get_function_by_key_unchecked(key).name.clone())
            .collect::<std::collections::HashSet<_>>()
    });
    let mut native_strings = false;
    let mut strings = false;
    let mut splits = false;
    let mut cursor = module.cursor();
    for name in functions.iter().chain(&top).map(String::as_str) {
        if present.as_ref().is_some_and(|present| !present.contains(tarnik_ast::NameText::new(name.strip_prefix('$').unwrap_or(name)))) {
            continue;
        }
        if cursor.set_current_function(name).is_err() {
            continue;
        }
        let inline = inline_mode(&cursor);
        sites(&mut cursor, &mut next, relocatable, &string_methods, &native_string_methods, length, prototype, &mut strings, &mut native_strings, &mut splits, inline)?;
    }
    drop(cursor);
    if strings { module.add_function(string_method_path()); }
    if native_strings { module.add_function(crate::native_ops::string_method_entry()); }
    if splits { module.add_function(crate::element_reads::property_split_at()); }
    if relocatable {for address in (start..next).step_by(SITE_BYTES) {let _=module.data_address(i32::try_from(address)?);}}
    ensure!(next <= i32::MAX as usize, "read sites exceed address space");
    Ok(next)
}


/// `place_read_sites` for a unit numbered like an earlier version
/// (src/layout.rs): a function whose block of sites the earlier version had,
/// with as many sites, keeps it; the others' blocks follow `start`. Returns
/// the end of the new blocks and each function's block (first address and
/// count).
pub(crate) fn place_read_sites_placed(
    module: &mut WatModule,
    functions: &[String],
    start: usize,
    placement: impl Fn(&str, usize) -> Option<usize>,
) -> Result<(usize, Vec<(String, usize, usize)>)> {
    ensure!(start % 4 == 0, "read sites must be aligned");
    ensure!(module.unit_data_base.is_none(), "placed read sites in a relocatable unit");
    let mut next = start;
    let top = crate::backend::top_level(module);
    let length = length_name(module);
    let prototype = name_offset(module, "prototype");
    let native_string_methods: std::collections::BTreeSet<i32> = if crate::native_ops::enabled("STRING") {
        ["charCodeAt", "charAt", "codePointAt"].into_iter()
            .filter_map(|name| module.data_offset_of(&name.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>()))
            .filter_map(|offset| i32::try_from(offset).ok()).collect()
    } else { Default::default() };
    let string_methods: std::collections::BTreeSet<i32> = ["charCodeAt", "charAt", "slice", "substring", "indexOf", "startsWith", "endsWith", "includes"]
        .into_iter().filter_map(|name| module.data_offset_of(&name.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>()))
        .filter_map(|offset| i32::try_from(offset).ok()).collect();
    let mut native_strings = false;
    let mut strings = false;
    let mut splits = false;
    let mut blocks = Vec::new();
    let mut taken = std::collections::HashSet::new();
    for name in functions.iter().chain(&top).map(String::as_str) {
        let Some(function) = module.get_function(name) else { continue };
        let count = count_sites_with(&function.body.borrow(), prototype);
        if count == 0 {
            continue;
        }
        let mut address = match placement(name, count).filter(|address| *address % 4 == 0 && *address + count * SITE_BYTES <= start && taken.insert(*address)) {
            Some(address) => address,
            None => {
                let address = next;
                next += count * SITE_BYTES;
                address
            }
        };
        blocks.push((name.to_string(), address, count));
        let mut cursor = module.cursor();
        cursor.set_current_function(name)?;
        let inline = inline_mode(&cursor);
        sites(&mut cursor, &mut address, false, &string_methods, &native_string_methods, length, prototype, &mut strings, &mut native_strings, &mut splits, inline)?;
        debug_assert_eq!(address, blocks.last().unwrap().1 + count * SITE_BYTES);
    }
    if strings { module.add_function(string_method_path()); }
    if native_strings { module.add_function(crate::native_ops::string_method_entry()); }
    if splits { module.add_function(crate::element_reads::property_split_at()); }
    ensure!(next <= i32::MAX as usize, "read sites exceed address space");
    Ok((next, blocks))
}

/// A statically named `$get_property_value` (an optional link's or an object
/// pattern's read, whose receiver is proven non-nullish) takes a read cell
/// too. Only a constant name can own a cell. `prototype` keeps the plain
/// call: class definitions read it once, and tier 0 recognizes the call in
/// the class creators it shares after the cells are placed.
fn static_value_read(list: &[W], at: usize, prototype: Option<i32>) -> bool {
    matches!(&list[at], W::Call(name) if name == "$get_property_value")
        && at.checked_sub(1).and_then(|at| list[at].data_identity())
            .is_some_and(|name| name > 0 && Some(name) != prototype)
}

/// An upper bound: without the module's names, a `prototype` read counts.
pub(crate) fn count_sites(list: &[W]) -> usize {
    count_sites_with(list, None)
}

fn count_sites_with(list: &[W], prototype: Option<i32>) -> usize {
    let count_sites = |list: &[W]| count_sites_with(list, prototype);
    list.iter()
        .enumerate()
        .map(|(at, instruction)| {
            let own = usize::from(matches!(instruction, W::Call(name)
                if matches!(name.as_str(), "$fs_read_named_property" | "$fs_get_call_property" | "$set_property_value"
                    | "$fs_call_own_query" | "$fs_query_method" | "$fs_own_view" | "$fs_query_in" | "$fs_typeof_named_function")
                    || name == crate::element_reads::PROPERTY_SPLIT)
                || static_value_read(list, at, prototype));
            own + match instruction {
                W::Block { instructions, .. } | W::Loop { instructions, .. } => count_sites(&instructions.borrow()),
                W::If { then, r#else } => count_sites(&then.borrow()) + r#else.as_ref().map_or(0, |other| count_sites(&other.borrow())),
                W::Try { try_block, catches, catch_all } => {
                    count_sites(&try_block.borrow())
                        + catches.iter().map(|(_, arm)| count_sites(&arm.borrow())).sum::<usize>()
                        + catch_all.as_ref().map_or(0, |arm| count_sites(&arm.borrow()))
                }
                _ => 0,
            }
        })
        .sum()
}

/// Compact String.prototype uses the same guarded slot hint as its entries
/// form. Reject accessors here; the general path supplies the string receiver.
fn compact_string_holder(miss: &str) -> String {
    format!(r#"(block $string_dictionary
        local.get $held struct.get $PropertyMap $shape br_on_null $string_dictionary local.set $shape
        local.get $held struct.get $PropertyMap $size
        local.get $site i32.load offset=4 local.tee $hint i32.le_u br_if {miss}
        local.get $shape struct.get $PropertyShape $keys local.get $hint array.get $I32Array
        local.get $name i32.ne br_if {miss}
        local.get $held struct.get $PropertyMap $values local.get $hint array.get $PropertyValuesArray local.tee $compact_value
        ref.test (ref $AccessorMethod) br_if {miss}
        local.get $compact_value return)"#)
}

/// Small enough (~20 CLIF ops, zero prototype cast thanks to typed
/// `$global_string_prototype`) to inline everywhere; checks the recorded
/// compact String.prototype layout (131069) and reads its live slot value,
/// delegating fills, dictionaries and non-string receivers to `fs_read_method_at`.
fn string_method_named(name: &str) -> tarnik_ast::WatFunction {
    use tarnik_ast::WatFunction;
    let mut f = WatFunction::new(name);
    for (param, ty) in [("$target", WasmType::Anyref), ("$name", WasmType::I32), ("$site", WasmType::I32)] {
        f.add_param(param, &ty);
    }
    f.add_result(WasmType::Anyref);
    for (local, ty) in [("$holder", WasmType::r#ref("$Object")), ("$plan", WasmType::I32)] {
        f.add_local_exact(local, ty);
    }
    f.add_instruction(W::Identifier(crate::allocator::flat_body(
        "(block $miss
           local.get $site i32.load offset=24 i32.const 131069 i32.ne br_if $miss
           local.get $target ref.test (ref $String)
           local.get $target ref.test (ref $StaticString) i32.or i32.eqz br_if $miss
           global.get $global_string_prototype br_on_null $miss local.tee $holder
           (block $shape_ok (param (ref $Object)) (result (ref $PropertyShape))
             struct.get $PropertyMap $shape br_on_non_null $shape_ok
             local.get $site i32.const 0 i32.store offset=24 br $miss)
           struct.get $PropertyShape $id
           local.get $site i32.load offset=28 local.tee $plan i32.const 16 i32.shr_u i32.ne
           if local.get $site i32.const 0 i32.store offset=24 br $miss end
           local.get $holder struct.get $PropertyMap $values
           local.get $plan i32.const 65535 i32.and array.get $PropertyValuesArray return)",
    )));
    for op in [W::local_get("$target"), W::local_get("$name"), W::local_get("$site"), W::return_call("$fs_read_method_at")] {
        f.add_instruction(op);
    }
    f
}

fn string_method_path() -> tarnik_ast::WatFunction {
    string_method_named("fs_local_string_method_at")
}

/// Whether the current function's sites go inline: `Some(true)` everywhere
/// (a separate typed function), `Some(false)` only in its typed copy (an
/// inline entry), `None` nowhere.
fn inline_mode(cursor: &InstructionsCursor<'_>) -> Option<bool> {
    let locals = &cursor.current_function().locals;
    locals
        .contains_key(tarnik_ast::NameText::new(INLINE_SITE))
        .then(|| !locals.contains_key(tarnik_ast::NameText::new(INLINE_COPY)))
}

/// The data offset of the name `length`, if the module has it.
fn length_name(module: &WatModule) -> Option<i32> {
    name_offset(module, "length")
}

fn name_offset(module: &WatModule, name: &str) -> Option<i32> {
    module.data_offset_of(&name.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>())
        .and_then(|offset| i32::try_from(offset).ok())
}

/// `o.length` reads: an Array's or a string's length without the Object
/// paths (and, for a split read, without a box); anything else takes the
/// read entry with the same cell.
pub(crate) const LENGTH_READ_AT: &str = "$fs_length_read_at";
pub(crate) const LENGTH_SPLIT_AT: &str = "$fs_length_split_at";
const LENGTH_TYPED_READ: &str = "$fs_length_typed_read";
const LENGTH_TYPED_SPLIT: &str = "$fs_length_typed_split";

fn sites(cursor: &mut InstructionsCursor<'_>, next: &mut usize, relocatable:bool, string_methods: &std::collections::BTreeSet<i32>, native_string_methods: &std::collections::BTreeSet<i32>, length: Option<i32>, prototype: Option<i32>, strings: &mut bool, native_strings: &mut bool, splits: &mut bool, inline: Option<bool>) -> Result<()> {
    while let Some((mut site, block, typed_copy)) = cursor.next_with(|instruction| {
        let site = match instruction {
            W::Call(name) if name == "$fs_query_method" => Some("$fs_query_method_at"),
            W::Call(name) if name == "$fs_own_view" => Some("$fs_own_view_at"),
            W::Call(name) if name == "$fs_query_in" => Some("$fs_query_in_at"),
            W::Call(name) if name == "$fs_call_own_query" => Some("$fs_call_own_query_at"),
            W::Call(name) if name == "$fs_read_named_property" => Some("$fs_read_named_property_at"),
            W::Call(name) if name == "$get_property_value" => Some("$get_property_value"),
            W::Call(name) if name == "$fs_get_call_property" => Some("$fs_read_method_at"),
            W::Call(name) if name == "$fs_typeof_named_function" => Some("$fs_typeof_named_function_at"),
            W::Call(name) if name == "$set_property_value" => Some("$set_property_value_at"),
            W::Call(name) if name == crate::element_reads::PROPERTY_SPLIT => Some(crate::element_reads::PROPERTY_SPLIT_AT),
            _ => None,
        };
        let typed_copy = matches!(instruction, W::Block { label, .. } if label == crate::type_hints::TYPED_COPY);
        (site, instruction.is_block_type(), typed_copy)
    }) {
        if site == Some("$get_property_value") {
            site = static_value_read(&cursor.current_instructions_list().borrow(), cursor.current_position(), prototype)
                .then_some("$fs_read_named_property_at");
        }
        if site == Some("$fs_read_method_at") {
            let position = cursor.current_position();
            let previous = cursor.current_instructions_list().borrow()
                .get(position.wrapping_sub(1)).and_then(W::data_identity);
            if previous.is_some_and(|name| native_string_methods.contains(&name)) {
                *native_strings = true;
                site = Some("$fs_native_string_method_at");
            } else if previous.is_some_and(|name| string_methods.contains(&name)) {
                *strings = true;
                site = Some("$fs_local_string_method_at");
            }
        }
        if matches!(site, Some("$fs_read_named_property_at")) || site == Some(crate::element_reads::PROPERTY_SPLIT_AT) {
            let position = cursor.current_position();
            let previous = cursor.current_instructions_list().borrow()
                .get(position.wrapping_sub(1)).and_then(W::data_identity);
            if previous.is_some() && previous == length {
                site = Some(if site == Some(crate::element_reads::PROPERTY_SPLIT_AT) { LENGTH_SPLIT_AT } else { LENGTH_READ_AT });
            }
        }
        if let Some(target) = site {
            *splits |= target == crate::element_reads::PROPERTY_SPLIT_AT;
            let address=if relocatable {W::global_get(format!("$fs_unit_data_{}",*next))}else{W::I32Const(i32::try_from(*next)?)};
            if (target == crate::element_reads::PROPERTY_SPLIT_AT || target == "$fs_read_named_property_at") && inline == Some(true) {
                for (name, ty) in inline_split_locals() {
                    cursor.current_function_mut().add_local_exact(name, ty);
                }
                cursor.replace_current(inline_split_at(address, target == crate::element_reads::PROPERTY_SPLIT_AT));
            } else if target == "$set_property_value_at" && inline == Some(true) {
                for (name, ty) in inline_store_locals() {
                    cursor.current_function_mut().add_local_exact(name, ty);
                }
                cursor.replace_current(inline_store_at(address));
            } else {
                cursor.replace_current(vec![address, W::call(target)]);
            }
            *next += SITE_BYTES;
        }
        if block {
            let inner = if typed_copy { inline.map(|_| true) } else { inline };
            let mut arms = cursor.enter_block().unwrap();
            while arms.next(cursor) {
                sites(cursor, next, relocatable, string_methods, native_string_methods, length, prototype, strings, native_strings, splits, inner)?;
            }
            cursor.exit_block();
        }
    }
    Ok(())
}

/// A unit's named reads in the loops of a large function take the own hit
/// inline (`inline_split_at`). Units import the runtime's read entry, so
/// Wasmtime never inlines it: each hit pays the cross-module call and the
/// entry's frame (about 50 instructions; inline about 25). Its other sites
/// keep the call (each inline site costs about 60 bytes of Wasm). With
/// `local_reads`, the reads of small functions call a unit-local entry
/// instead (`local_read_entry`), which Wasmtime inlines into them; without
/// it they keep the runtime's. After the sites are placed.
pub(crate) fn inline_loop_reads(module: &mut WatModule, local_reads: bool, local_splits: bool) -> usize {
    inline_loop_reads_with_policy(module, local_reads, local_splits, None)
}

pub(crate) type CallerSizePolicy<'a> = dyn FnMut(&str, bool) -> bool + 'a;

/// A differential compilation can replay the same size decision when linking
/// metadata folds two instructions into one and crosses INLINE_CALLER_SIZE.
pub(crate) fn inline_loop_reads_with_policy(module: &mut WatModule, local_reads: bool, local_splits: bool,
    mut policy: Option<&mut CallerSizePolicy<'_>>,
) -> usize {
    crate::native_ops::localize_byte_stores(module);
    let mut total = 0;
    let mut lengths = false;
    let mut hoisted_lengths = false;
    let mut local_string_methods = false;
    let mut dense = std::collections::BTreeSet::new();
    let native_lengths = crate::native_ops::enabled("LENGTH");
    let native_strings = crate::native_ops::enabled("STRING");
    let array_methods = method_name_set(module, ARRAY_METHOD_NAMES);
    let extra_string_methods = method_name_set(module, EXTRA_STRING_METHOD_NAMES);
    let (mut local_entry, mut local_store, mut local_split, mut local_method) = (false, false, false, false);
    let (mut local_array_method, mut local_str_method) = (false, false);
    let (mut local_length_read, mut local_length_split) = (false, false);
    let mut small_read_sites = 0usize;
    let mut compact_loop_reads = false;
    for function in module.functions_mut() {
        let function_lengths = local_loop_lengths(&mut function.body.borrow_mut(), false);
        lengths |= function_lengths;
        if native_lengths { hoisted_lengths |= crate::native_ops::hoist_lengths(function); }
        if native_strings { local_string_methods |= crate::native_ops::localize_string_methods(function); }
        let speculative_copy = !function
            .locals
            .contains_key(tarnik_ast::NameText::new(INLINE_SITE));
        let small = instruction_count_for_inlining(&function.body.borrow(), speculative_copy)
            < crate::global_records::INLINE_CALLER_SIZE;
        let small = policy.as_mut().map_or(small, |policy| policy(function.name.as_str(), small));
        // Wasmtime inlines the unit's own entries into a small function,
        // but only the first few calls of one with many loop sites: their
        // loop sites go inline too (plain reads as well: an inline site's
        // growth leaves fewer entry calls inlined).
        if !small || loop_sites(&function.body.borrow(), false, speculative_copy) >= INLINE_LOOP_SITES {
            let (reads, stores) = inline_loop_list_with(&mut function.body.borrow_mut(), false, !local_splits);
            if reads > 0 {
                compact_loop_reads |= !local_splits;
                for (name, ty) in inline_split_locals() {
                    function.add_local_exact(name, ty);
                }
            }
            if stores > 0 {
                for (name, ty) in inline_store_locals() {
                    function.add_local_exact(name, ty);
                }
            }
            total += reads + stores;
        }
        if small && local_reads {
            local_dense_calls(&mut function.body.borrow_mut(), &mut dense);
            let flags = local_site_calls(
                &mut function.body.borrow_mut(),
                local_splits,
                true,
                true,
                &array_methods,
                &extra_string_methods,
            );
            local_entry |= flags.reads != 0;
            small_read_sites += flags.reads;
            local_store |= flags.stores;
            local_split |= flags.split;
            local_method |= flags.methods;
            local_array_method |= flags.array_methods;
            local_str_method |= flags.string_methods;
            local_length_read |= flags.len_read;
            local_length_split |= flags.len_split;
        }
    }
    use crate::element_reads::{self, Index};
    if dense.remove(&(Index::Key, false)) { element_reads::local_key(module); }
    if !dense.is_empty() {
        element_reads::local_dense(module, true);
        if dense.iter().any(|(_, split)| !split) { element_reads::local_dense(module, false); }
        for (index, split) in dense {
            if index != Index::Signed { element_reads::index_adapter(module, index, split); }
        }
    }
    let use_cold_read_miss = !local_splits && (compact_loop_reads || small_read_sites >= 8);
    if local_entry {
        module.add_function(if local_splits {
            local_read_entry()
        } else {
            compact_read_entry_with(use_cold_read_miss)
        });
    }
    if use_cold_read_miss {
        install_cold_read_miss(module);
    }
    if local_method {
        module.add_function(method_sites::unit_method_entry("fs_unit_method_at", "$fs_read_method_at"));
    }
    if local_array_method {
        module.add_function(method_sites::unit_array_method_entry("fs_unit_array_method_at", "$fs_read_method_at"));
    }
    if local_split { module.add_function(local_split_entry()); }
    if local_store {
        module.add_function(local_store_entry(local_splits));
        if !local_splits {
            module.add_function(local_store_other_shape());
        }
    }
    if local_length_read { module.add_function(local_length_entry(LOCAL_LENGTH_READ, LENGTH_READ_AT, false)); }
    if local_length_split { module.add_function(local_length_entry(LOCAL_LENGTH_SPLIT, LENGTH_SPLIT_AT, true)); }
    if lengths && module_calls(module, "$fs_local_length_split_at") { local_length_helpers(module); }
    if hoisted_lengths { module.add_function(crate::native_ops::length_probe()); }
    if local_str_method || (local_string_methods && module_calls(module, "$fs_unit_string_method_at")) {
        module.add_function(string_method_named("fs_unit_string_method_at"));
    }
    total
}

fn module_calls(module: &WatModule, target: &str) -> bool {
    fn list_calls(list: &[W], target: &str) -> bool {
        list.iter().any(|w| match w {
            W::Call(name) | W::ReturnCall(name) => name == target,
            _ => {
                let mut found = false;
                crate::late_cleanup::for_each_list(w, |nested| {
                    if !found { found = list_calls(nested, target); }
                });
                found
            }
        })
    }
    module.functions().into_iter().any(|f| list_calls(&f.body.borrow(), target))
}

fn local_dense_calls(list: &mut Vec<W>, used: &mut std::collections::BTreeSet<(crate::element_reads::Index, bool)>) {
    use crate::element_reads::Index;
    let mut converted = false;
    let mut at = 0;
    while at < list.len() {
        let (mut index, split) = match &list[at] {
            W::Call(name) if name == "$get_property_or_array_value" => (Index::Key, false),
            W::Call(name) if name == "$fs_get_numeric_index" => (Index::Number, false),
            W::Call(name) if name == "$fs_element_split_index" => (Index::Number, true),
            instruction => {
                crate::late_cleanup::for_each_list(instruction, |nested| local_dense_calls(nested, used));
                at += 1;
                continue;
            }
        };
        if index == Index::Number && at > 0 {
            index = match list[at - 1] {
                W::F64ConvertI32S => Index::Signed,
                W::F64ConvertI32U => Index::Unsigned,
                _ => Index::Number,
            };
            if index != Index::Number {
                list[at - 1] = W::Nop;
                converted = true;
            }
        }
        used.insert((index, split));
        list[at] = W::call(index.helper(split));
        at += 1;
    }
    if converted { list.retain(|w| !matches!(w, W::Nop)); }
}

fn local_loop_lengths(list: &mut tarnik_ast::InstructionsList, looping: bool) -> bool {
    let mut used = false;
    for index in 0..list.len() {
        // Inlining the typed tail enlarges this helper's frame. A local
        // comparison repays that cost for all primitive receivers; other
        // consumers keep the runtime's lean Array/String entry.
        let compared = looping
            && matches!(&list[index], W::Call(name) if name == LENGTH_SPLIT_AT)
            && matches!(list.get(index + 1), Some(W::Call(name))
                if crate::late_cleanup::comparison(name).is_some());
        let instruction = &mut list[index];
        if compared {
            *instruction = W::call("$fs_local_length_split_at");
            used = true;
        } else {
            let looping = looping || matches!(instruction, W::Loop { .. });
            crate::late_cleanup::for_each_list(instruction, |nested| {
                used |= local_loop_lengths(nested, looping);
            });
        }
    }
    used
}

fn local_length_helpers(module: &mut WatModule) {
    if crate::native_ops::enabled("LENGTH") {
        module.add_function(crate::native_ops::length_entry());
    } else {
        module.add_function(length_split_entry("$fs_local_length_split_at", "$fs_local_length_typed_split"));
        module.add_function(length_typed_entry("$fs_local_length_typed_split", true));
    }
}

// Preserve the decoded receiver for a compact object's length. The split
// still handles arbitrary getter results, including undefined and objects.
// An unmodified arguments object's length is its count.
fn length_split_entry(name: &str, typed: &str) -> tarnik_ast::WatFunction {
    use tarnik_ast::WatFunction;
    let mut f = WatFunction::new(name.trim_start_matches('$'));
    f.add_param("$target", &WasmType::Anyref);
    f.add_param("$name", &WasmType::I32);
    f.add_param("$site", &WasmType::I32);
    f.results = vec![WasmType::F64, WasmType::Anyref];
    f.add_local_exact("$value", WasmType::Anyref);
    f.add_local_exact("$object", WasmType::r#ref("$Object"));
    f.add_local_exact("$shape", WasmType::r#ref("$PropertyShape"));
    f.add_local_exact("$args", WasmType::r#ref("$ArgumentsObject"));
    add_array_length_local(&mut f);
    f.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
        "(block $other
           (block $array_case (result (ref $Array))
             local.get $target
             br_on_cast $array_case anyref (ref $Array)
             drop br $other)
           {ARRAY_LENGTH_I32} f64.convert_i32_u ref.null any return)
         (block $not_string
           (block $string_case (result (ref $String))
             local.get $target
             br_on_cast $string_case anyref (ref $String)
             drop br $not_string)
           struct.get $String $length f64.convert_i32_s ref.null any return)
         (block $not_static
           (block $static_case (result (ref $StaticString))
             local.get $target
             br_on_cast $static_case anyref (ref $StaticString)
             drop br $not_static)
           struct.get $StaticString $length f64.convert_i32_s ref.null any return)
         (block $found (result anyref)
           (block $other_object
             (block $object_case (result (ref $Object))
               local.get $target br_on_cast $object_case anyref (ref $Object)
               drop
               (block $args_case (result (ref $ArgumentsObject))
                 local.get $target br_on_cast $args_case anyref (ref $ArgumentsObject)
                 drop br $other_object)
               local.tee $args struct.get $ArgumentsObject $properties ref.is_null i32.eqz br_if $other_object
               local.get $args struct.get $ArgumentsObject $values array.len f64.convert_i32_s ref.null any return)
             local.tee $object struct.get $Object $value
             local.tee $value ref.is_null
             if
               local.get $object struct.get $PropertyMap $shape br_on_null $other_object
               local.tee $shape struct.get $PropertyShape $id i32.const 1 i32.add
               local.get $site i32.load offset=24 i32.eq
               if
                 local.get $object struct.get $PropertyMap $values
                 local.get $site i32.load offset=28 array.get $PropertyValuesArray br $found
               end
               local.get $object local.get $shape local.get $name local.get $site
               call $fs_read_compact_miss br $found
             end
             local.get $value ref.test (ref $Uint8ArrayRecord) i32.eqz br_if $other_object
             local.get $target local.get $name local.get $site return_call {typed})
           local.get $target local.get $name local.get $site call $fs_read_named_property_at)
         {}",
        crate::element_reads::split_value()
    ))));
    f
}

fn length_typed_entry(name: &str, split: bool) -> tarnik_ast::WatFunction {
    use tarnik_ast::{Nullable, WatFunction};
    let mut f = WatFunction::new(name.trim_start_matches('$'));
    f.add_param("$target", &WasmType::Anyref);
    f.add_param("$name", &WasmType::I32);
    f.add_param("$site", &WasmType::I32);
    if split {
        f.results = vec![WasmType::F64, WasmType::Anyref];
        f.add_local_exact("$value", WasmType::Anyref);
    } else {
        f.add_result(WasmType::Anyref);
    }
    f.add_local_exact("$length", WasmType::I32);
    f.add_local_exact("$object", WasmType::Ref("$Object".into(), Nullable::True));
    f.add_local_exact("$view", WasmType::Ref("$Uint8ArrayRecord".into(), Nullable::True));
    let (hit, miss) = if split {
        ("ref.null any return", format!("call $fs_read_named_property_at {}", crate::element_reads::split_value()))
    } else {
        ("return_call $new_number", "return_call $fs_read_named_property_at".to_string())
    };
    f.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
        "(block $general
         local.get $target ref.cast (ref $Object) local.tee $object
         struct.get $Object $value ref.cast (ref $Uint8ArrayRecord) local.set $view
         local.get $object ref.as_non_null local.get $view ref.as_non_null
         call $fs_typedarray_length_fast local.tee $length
         i32.const 0 i32.ge_s
         (if (then local.get $length f64.convert_i32_s {hit}))
         local.get $object ref.as_non_null local.get $view ref.as_non_null
         call $fs_typedarray_intrinsic_length local.tee $length
         i32.const 0 i32.ge_s
         (if (then local.get $length f64.convert_i32_s {hit})))
         local.get $target local.get $name local.get $site
         {miss}"
    ))));
    f
}


pub(super) const LOCAL_READ: &str = "$fs_unit_read_at";
pub(super) const LOCAL_READ_COMPACT_MISS: &str = "$fs_unit_read_compact_miss";
const COLD_READ_MISS_TYPE: &str = "$fs_cold_read_miss_type";
const COLD_READ_MISS_REF: &str = "$fs_cold_read_miss_ref";
pub(super) const LOCAL_METHOD: &str = "$fs_unit_method_at";
pub(super) const LOCAL_ARRAY_METHOD: &str = "$fs_unit_array_method_at";
pub(super) const LOCAL_STRING_METHOD: &str = "$fs_unit_string_method_at";
pub(super) const LOCAL_LENGTH_READ: &str = "$fs_unit_length_read_at";
const LOCAL_LENGTH_SPLIT: &str = "$fs_unit_length_split_at";

const ARRAY_METHOD_NAMES: &[&str] = &[
    "map", "forEach", "filter", "reduce", "reduceRight", "push", "pop", "shift",
    "unshift", "join", "some", "every", "find", "findIndex", "flat", "flatMap",
    "slice", "indexOf", "lastIndexOf", "includes", "concat", "at",
];

const EXTRA_STRING_METHOD_NAMES: &[&str] = &[
    "split", "replace", "replaceAll", "trim", "trimStart", "trimEnd",
    "toLowerCase", "toUpperCase", "padStart", "padEnd", "repeat",
];

fn method_name_set(module: &WatModule, names: &[&str]) -> std::collections::BTreeSet<i32> {
    names
        .iter()
        .filter_map(|name| module.data_offset_of(&name.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>()))
        .filter_map(|offset| i32::try_from(offset).ok())
        .collect()
}

#[derive(Default)]
struct LocalSiteFlags {
    reads: usize,
    stores: bool,
    split: bool,
    methods: bool,
    array_methods: bool,
    string_methods: bool,
    len_read: bool,
    len_split: bool,
}

/// Calls of the runtime's read and store entries in `list` call the unit's
/// own (`local_read_entry`, `local_store_entry`) instead, and with
/// `splits`, its split reads (`local_split_entry`), plus tiny unit-local
/// Array/String length and method entries.
fn local_site_calls(
    list: &mut tarnik_ast::InstructionsList,
    splits: bool,
    stores_enabled: bool,
    lengths_enabled: bool,
    array_names: &std::collections::BTreeSet<i32>,
    string_names: &std::collections::BTreeSet<i32>,
) -> LocalSiteFlags {
    let mut flags = LocalSiteFlags::default();
    for idx in 0..list.len() {
        let prev_name = idx.checked_sub(2).and_then(|at| list.get(at)).and_then(W::data_identity);
        match &mut list[idx] {
            W::Call(callee) if callee == "$fs_read_named_property_at" => {
                list[idx] = W::call(LOCAL_READ);
                flags.reads += 1;
            }
            W::Call(callee) if callee == "$fs_native_string_method_at" || callee == "$fs_unit_string_method_at" => {
                list[idx] = W::call(LOCAL_STRING_METHOD);
                flags.string_methods = true;
            }
            W::Call(callee) if callee == "$fs_local_string_method_at" => {
                if prev_name.is_some_and(|n| array_names.contains(&n)) {
                    list[idx] = W::call(LOCAL_ARRAY_METHOD);
                    flags.array_methods = true;
                } else {
                    list[idx] = W::call(LOCAL_STRING_METHOD);
                    flags.string_methods = true;
                }
            }
            W::Call(callee) if callee == "$fs_read_method_at" => {
                if prev_name.is_some_and(|n| array_names.contains(&n)) {
                    list[idx] = W::call(LOCAL_ARRAY_METHOD);
                    flags.array_methods = true;
                } else if prev_name.is_some_and(|n| string_names.contains(&n)) {
                    list[idx] = W::call(LOCAL_STRING_METHOD);
                    flags.string_methods = true;
                } else {
                    list[idx] = W::call(LOCAL_METHOD);
                    flags.methods = true;
                }
            }
            W::Call(callee) if stores_enabled && callee == "$set_property_value_at" => {
                list[idx] = W::call(LOCAL_STORE);
                flags.stores = true;
            }
            W::Call(callee) if splits && callee == crate::element_reads::PROPERTY_SPLIT_AT => {
                list[idx] = W::call(LOCAL_SPLIT);
                flags.split = true;
            }
            W::Call(callee) if lengths_enabled && callee == LENGTH_READ_AT => {
                list[idx] = W::call(LOCAL_LENGTH_READ);
                flags.len_read = true;
            }
            W::Call(callee) if lengths_enabled && (callee == LENGTH_SPLIT_AT || callee == "$fs_local_length_split_at") => {
                list[idx] = W::call(LOCAL_LENGTH_SPLIT);
                flags.len_split = true;
            }
            // An inline hit's miss (`inline_split_at`, `inline_store_at`)
            // already failed the local entry's test.
            W::Block { label, .. } if label.as_str() == "$fs_split_done" || label.as_str() == "$fs_store_done" => {}
            instruction => crate::late_cleanup::for_each_list(instruction, |nested| {
                let inner = local_site_calls(nested, splits, stores_enabled, lengths_enabled, array_names, string_names);
                flags.reads += inner.reads;
                flags.stores |= inner.stores;
                flags.split |= inner.split;
                flags.methods |= inner.methods;
                flags.array_methods |= inner.array_methods;
                flags.string_methods |= inner.string_methods;
                flags.len_read |= inner.len_read;
                flags.len_split |= inner.len_split;
            }),
        }
    }
    flags
}

/// Tiny unit-local `o.length` entry for small functions: fast Array / String /
/// StaticString length without a cross-module call; Objects, ArgumentsObject,
/// and TypedArrays tail-call the shared runtime length entry.
fn local_length_entry(name: &str, fallback: &str, split: bool) -> tarnik_ast::WatFunction {
    use tarnik_ast::WatFunction;
    let mut f = WatFunction::new(name.trim_start_matches('$'));
    f.add_param("$target", &WasmType::Anyref);
    f.add_param("$name", &WasmType::I32);
    f.add_param("$site", &WasmType::I32);
    if split {
        f.results = vec![WasmType::F64, WasmType::Anyref];
    } else {
        f.add_result(WasmType::Anyref);
    }
    let finish = if split { "ref.null any return" } else { "struct.new $Number return" };
    add_array_length_local(&mut f);
    f.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
        "(block $miss
           (block $len (result f64)
             (block $not_array
               (block $array_case (result (ref $Array))
                 local.get $target br_on_cast $array_case anyref (ref $Array)
                 drop br $not_array)
               {ARRAY_LENGTH_I32} f64.convert_i32_u br $len)
             (block $not_string
               (block $string_case (result (ref $String))
                 local.get $target br_on_cast $string_case anyref (ref $String)
                 drop br $not_string)
               struct.get $String $length f64.convert_i32_s br $len)
             (block $static_case (result (ref $StaticString))
               local.get $target br_on_cast $static_case anyref (ref $StaticString)
               drop br $miss)
             struct.get $StaticString $length f64.convert_i32_s)
           {finish})"
    ))));
    for instruction in [
        W::local_get("$target"),
        W::local_get("$name"),
        W::local_get("$site"),
        W::return_call(fallback),
    ] {
        f.add_instruction(instruction);
    }
    f
}

const LOCAL_STORE: &str = "$fs_unit_store_at";

// Secondary stores tag a narrow shape above the slot's six low bits,
// leaving dictionary hints positive. The tag cannot match an empty word.
fn compact_store_secondary(site: &str, tag: &str, packed: &str, miss: &str) -> String {
    format!("(block $packed_slot (result i32)
        local.get {site} i32.load local.tee {packed} i32.const 6 i32.shr_u
        {tag} i32.eq
        (if (then local.get {packed} br $packed_slot))
        local.get {site} i32.load offset=4 local.tee {packed} i32.const 6 i32.shr_u
        {tag} i32.ne br_if {miss}
        local.get {packed})
      i32.const 63 i32.and")
}

fn compact_store_slot(site: &str, shape: &str, shape_word: &str, primary: &str, packed: &str, miss: &str) -> String {
    let tag = format!("local.get {shape_word} i32.const 33554432 i32.add");
    let secondary = compact_store_secondary(site, &tag, packed, miss);
    format!("(block $cached_slot (result i32)
        local.get {shape} struct.get $PropertyShape $id i32.const 1 i32.add local.tee {shape_word}
        local.get {site} i32.load offset=24 local.tee {primary} i32.eq
        (if (then local.get {site} i32.load offset=28 br $cached_slot))
        local.get {primary} i32.eqz br_if {miss}
        {secondary})")
}

/// The unit's own store entry: an existing compact own data property at the
/// shape last recorded with a proven writable slot, and the runtime entry
/// otherwise (tail call). Inlined into small functions like
/// `local_read_entry`.
fn local_store_entry(inline_secondary: bool) -> tarnik_ast::WatFunction {
    let mut f = tarnik_ast::WatFunction::new(LOCAL_STORE.trim_start_matches('$'));
    f.add_param("$target", &WasmType::Anyref);
    f.add_param("$name", &WasmType::I32);
    f.add_param("$value", &WasmType::Anyref);
    f.add_param("$site", &WasmType::I32);
    f.add_local_exact("$object", WasmType::Ref("$Object".into(), tarnik_ast::Nullable::False));
    f.add_local_exact("$shape", WasmType::Ref("$PropertyShape".into(), tarnik_ast::Nullable::False));
    let (hit, add) = if inline_secondary {
        for name in ["$slot", "$packed", "$primary", "$shape_word"] {
            f.add_local_exact(name, WasmType::I32);
        }
        let slot = compact_store_slot("$site", "$shape", "$shape_word", "$primary", "$packed", "$add");
        (format!("{slot} local.set $slot
                 local.get $object struct.get $PropertyMap $values local.get $slot
                 local.get $value array.set $PropertyValuesArray return"),
            "$fs_set_property_add_at")
    } else {
        ("local.get $shape struct.get $PropertyShape $id i32.const 1 i32.add
          local.get $site i32.load offset=24 i32.ne br_if $add
          local.get $object struct.get $PropertyMap $values
          local.get $site i32.load offset=28 local.get $value array.set $PropertyValuesArray return".into(),
            "$fs_unit_store_other_shape")
    };
    f.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
        "(block $miss
           (block $object_case (result (ref $Object))
             local.get $target
             br_on_cast $object_case anyref (ref $Object)
             drop br $miss)
           local.tee $object struct.get $Object $value ref.is_null i32.eqz br_if $miss
           local.get $object struct.get $PropertyMap $shape br_on_null $miss local.set $shape
           (block $add {hit})
           local.get $object local.get $shape local.get $name local.get $value local.get $site
           return_call {add})",
    ))));
    for instruction in [
        W::local_get("$target"), W::local_get("$name"), W::local_get("$value"), W::local_get("$site"),
        W::return_call("$set_property_value_miss"),
    ] {
        f.add_instruction(instruction);
    }
    f
}

/// Keep the primary store leaf small in promoted units. Its uncommon shape
/// goes to this unit-local continuation before trying the runtime's add path.
fn local_store_other_shape() -> tarnik_ast::WatFunction {
    use tarnik_ast::{Nullable, WatFunction};
    let mut f = WatFunction::new("fs_unit_store_other_shape");
    f.add_param("$object", &WasmType::Ref("$Object".into(), Nullable::False));
    f.add_param("$shape", &WasmType::Ref("$PropertyShape".into(), Nullable::False));
    f.add_param("$name", &WasmType::I32);
    f.add_param("$value", &WasmType::Anyref);
    f.add_param("$site", &WasmType::I32);
    f.add_local_exact("$packed", WasmType::I32);
    f.add_local_exact("$tag", WasmType::I32);
    let slot = compact_store_secondary("$site", "local.get $tag", "$packed", "$add");
    f.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
        "(block $add
           local.get $shape struct.get $PropertyShape $id i32.const 33554433 i32.add local.set $tag
           {slot} local.set $packed
           local.get $object struct.get $PropertyMap $values local.get $packed local.get $value
           array.set $PropertyValuesArray return)
         local.get $object local.get $shape local.get $name local.get $value local.get $site
         return_call $fs_set_property_add_at",
    ))));
    f
}

/// The read entry of a tier-up unit: only the own data hit, for Wasmtime to
/// inline into the unit's functions. Its ceiling counts CLIF values, not
/// bytes: a callee over 250 is never inlined, and one below it only while
/// the caller and its inlined callees stay under 2,000. This body is under
/// 150. A dictionary arm (75) and the watched-absence arm (80) in it made
/// every hit a call and gave each unit a 610-byte copy.
///
/// Another layout keeps its decoded object and shape: fs_read_compact_miss
/// has the other recorded shapes, the watched absence and the inherited
/// holders. A dictionary and any other receiver take the runtime's entry,
/// which reads a dictionary's own data at the cell's hint. Do not add arms
/// here (see `tier_read_leaf_stays_inlinable`).
fn compact_read_entry() -> tarnik_ast::WatFunction {
    compact_read_entry_with(false)
}

pub(super) fn compact_read_entry_with(use_cold_miss: bool) -> tarnik_ast::WatFunction {
    let mut f = tarnik_ast::WatFunction::new(LOCAL_READ.trim_start_matches('$'));
    f.add_param("$target", &WasmType::Anyref);
    f.add_param("$name", &WasmType::I32);
    f.add_param("$site", &WasmType::I32);
    f.add_result(WasmType::Anyref);
    f.add_local_exact("$object", WasmType::Ref("$Object".into(), tarnik_ast::Nullable::False));
    f.add_local_exact("$shape", WasmType::Ref("$PropertyShape".into(), tarnik_ast::Nullable::False));
    let body = if !use_cold_miss {
        COMPACT_READ.to_string()
    } else {
        COMPACT_READ.replace(
            "return_call $fs_read_compact_miss",
            &format!("global.get {COLD_READ_MISS_REF} return_call_ref {COLD_READ_MISS_TYPE}"),
        )
    };
    f.add_instruction(W::Identifier(crate::allocator::flat_body(&body)));
    // As tree instructions: import selection sees the call.
    for instruction in [W::local_get("$target"), W::local_get("$name"), W::local_get("$site"), W::return_call("$fs_read_named_property_at")] {
        f.add_instruction(instruction);
    }
    f
}

/// Install `fs_unit_read_compact_miss` behind an immutable `ref.func` global
/// so `compact_read_entry_with(true)` invokes it with `return_call_ref` and
/// Cranelift never bottom-up inlines the PIC/absence handler back into
/// `$fs_unit_read_at` (preserving `$fs_unit_read_at` inlining into small callers).
pub(super) fn install_cold_read_miss(module: &mut WatModule) {
    if module.get_function(LOCAL_READ_COMPACT_MISS.trim_start_matches('$')).is_none() {
        module.add_function(unit_read_compact_miss());
    }
    if module.get_type_by_name(COLD_READ_MISS_TYPE).is_none() {
        use tarnik_ast::{Nullable, Signature};
        module.add_type(
            COLD_READ_MISS_TYPE,
            WasmType::Func {
                name: None,
                signature: Box::new(Signature {
                    params: vec![
                        (None, WasmType::Ref("$Object".into(), Nullable::False)),
                        (None, WasmType::Ref("$PropertyShape".into(), Nullable::False)),
                        (None, WasmType::I32),
                        (None, WasmType::I32),
                    ],
                    result: Some(WasmType::Anyref),
                }),
            },
        );
    }
    if !module.globals.contains_key(COLD_READ_MISS_REF) {
        module.globals.insert(
            COLD_READ_MISS_REF.into(),
            Global {
                name: COLD_READ_MISS_REF.into(),
                ty: WasmType::r#ref(COLD_READ_MISS_TYPE),
                mutable: false,
                init: vec![W::ref_func(LOCAL_READ_COMPACT_MISS)],
            },
        );
    }
}

/// Unit-local 4-way compact PIC handler for promoted units. Handles 2nd/3rd/4th
/// shapes (`site[8] == -16`, packed in `site[4]`, `site[12]`, `site[16]`)
/// without crossing into the runtime's `$fs_read_compact_miss`, while keeping
/// zero per-site code growth in callers. Named with `_miss` so `branch_hints`
/// marks branches to it cold.
pub(super) fn unit_read_compact_miss() -> tarnik_ast::WatFunction {
    use tarnik_ast::{Nullable, WatFunction};
    let mut f = WatFunction::new(LOCAL_READ_COMPACT_MISS.trim_start_matches('$'));
    f.add_param("$object", &WasmType::Ref("$Object".into(), Nullable::False));
    f.add_param("$shape", &WasmType::Ref("$PropertyShape".into(), Nullable::False));
    f.add_param("$name", &WasmType::I32);
    f.add_param("$site", &WasmType::I32);
    f.add_result(WasmType::Anyref);
    for local in ["$shape_word", "$slot"] {
        f.add_local_exact(local, WasmType::I32);
    }
    f.add_instruction(W::Identifier(crate::allocator::flat_body(
        "local.get $site i32.load offset=8 i32.const -16 i32.eq
         if
           local.get $shape struct.get $PropertyShape $id i32.const 1 i32.add local.set $shape_word
           (block $pic_miss
             (block $pic_hit (result i32)
               local.get $site i32.load offset=4 local.tee $slot i32.const 6 i32.shr_u
               local.get $shape_word i32.eq
               if local.get $slot br $pic_hit end
               local.get $site i32.load offset=12 local.tee $slot i32.const 6 i32.shr_u
               local.get $shape_word i32.eq
               if local.get $slot br $pic_hit end
               local.get $site i32.load offset=16 local.tee $slot i32.const 6 i32.shr_u
               local.get $shape_word i32.eq
               if local.get $slot br $pic_hit end
               br $pic_miss)
             i32.const 63 i32.and local.set $slot
             local.get $object struct.get $PropertyMap $values local.get $slot
             array.get $PropertyValuesArray return)
         end",
    )));
    for op in [
        W::local_get("$object"),
        W::local_get("$shape"),
        W::local_get("$name"),
        W::local_get("$site"),
        W::return_call("$fs_read_compact_miss"),
    ] {
        f.add_instruction(op);
    }
    f
}

const COMPACT_READ: &str = "(block $miss
   (block $object_case (result (ref $Object))
     local.get $target
     br_on_cast $object_case anyref (ref $Object)
     drop br $miss)
   local.tee $object struct.get $Object $value
   (block $ordinary (param anyref)
     br_on_null $ordinary
     ref.test (ref $RegExpRecord) i32.eqz br_if $miss)
   local.get $object struct.get $PropertyMap $shape br_on_null $miss
   local.tee $shape struct.get $PropertyShape $id i32.const 1 i32.add
   local.get $site i32.load offset=24 i32.ne
   if
     local.get $object local.get $shape local.get $name local.get $site
     return_call $fs_read_compact_miss
   end
   local.get $object struct.get $PropertyMap $values
   local.get $site i32.load offset=28 array.get $PropertyValuesArray return)";

/// The read entry of an eager unit: the own hit, a dictionary's own data
/// property at the cell's entry hint (gbemu's large objects), a watched
/// absence, and the runtime's entry otherwise (tail call). No `;;` comments
/// in the raw text: `flat_body` joins its lines. About 300 CLIF values, over
/// Wasmtime's inlining ceiling: a direct call. `compact_read_entry` is the
/// inlinable one.
fn local_read_entry() -> tarnik_ast::WatFunction {
    let mut f = tarnik_ast::WatFunction::new(LOCAL_READ.trim_start_matches('$'));
    f.add_param("$target", &WasmType::Anyref);
    f.add_param("$name", &WasmType::I32);
    f.add_param("$site", &WasmType::I32);
    f.add_result(WasmType::Anyref);
    f.add_local_exact("$object", WasmType::Ref("$Object".into(), tarnik_ast::Nullable::False));
    f.add_local_exact("$shape", WasmType::Ref("$PropertyShape".into(), tarnik_ast::Nullable::False));
    f.add_local_exact("$slot", WasmType::I32);
    f.add_local_exact("$hint", WasmType::I32);
    f.add_local_exact("$property", WasmType::Ref("$Property".into(), tarnik_ast::Nullable::True));
    let neg = method_sites::compact_negative_absence("$object", "$shape", "$slot", "$name", "$site", "$hint", "ref.null any return");
    f.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
        "(block $miss
           (block $object_case (result (ref $Object))
             local.get $target
             br_on_cast $object_case anyref (ref $Object)
             drop br $miss)
           local.tee $object struct.get $Object $value
           (block $ordinary (param anyref)
             br_on_null $ordinary
             ref.test (ref $RegExpRecord) i32.eqz br_if $miss)
           local.get $object
           (block $compact (param (ref $PropertyMap)) (result (ref $PropertyShape))
             struct.get $PropertyMap $shape br_on_non_null $compact
             local.get $object struct.get $PropertyMap $size
             local.get $site i32.load local.tee $slot i32.le_u br_if $miss
             local.get $object struct.get $PropertyMap $entries local.get $slot
             array.get $PropertyEntriesArray br_on_null $miss local.tee $property
             struct.get $Property $key local.get $name i32.ne br_if $miss
             local.get $property struct.get $Property $flags i32.const 24 i32.and br_if $miss
             local.get $property struct.get $Property $value return)
           local.tee $shape struct.get $PropertyShape $id i32.const 1 i32.add local.tee $slot
           local.get $site i32.load offset=24 i32.ne
           if
             {neg}
             br $miss
           end
           local.get $object struct.get $PropertyMap $values
           local.get $site i32.load offset=28 array.get $PropertyValuesArray return)",
    ))));
    // As tree instructions: import selection sees the call.
    for instruction in [W::local_get("$target"), W::local_get("$name"), W::local_get("$site"), W::return_call("$fs_read_named_property_at")] {
        f.add_instruction(instruction);
    }
    f
}

/// Eager embedder units do not go through the loop-splitting pass. Emit at
/// most one read and one method entry in a unit that actually calls them.
pub(crate) fn localize_linked_reads(module: &mut WatModule) {
    let array_methods = method_name_set(module, ARRAY_METHOD_NAMES);
    let extra_string_methods = method_name_set(module, EXTRA_STRING_METHOD_NAMES);
    let mut totals = LocalSiteFlags::default();
    for f in module.functions_mut() {
        let flags = local_site_calls(&mut f.body.borrow_mut(), false, false, false, &array_methods, &extra_string_methods);
        totals.reads += flags.reads;
        totals.methods |= flags.methods;
        totals.array_methods |= flags.array_methods;
        totals.string_methods |= flags.string_methods;
    }
    if totals.reads != 0 { module.add_function(method_sites::entry(&LOCAL_READ[1..], "$fs_read_named_property_at")); }
    if totals.methods {
        module.add_function(method_sites::unit_method_entry("fs_unit_method_at", "$fs_read_method_at"));
    }
    if totals.array_methods {
        module.add_function(method_sites::unit_array_method_entry("fs_unit_array_method_at", "$fs_read_method_at"));
    }
    if totals.string_methods {
        module.add_function(string_method_named("fs_unit_string_method_at"));
    }
}

const LOCAL_SPLIT: &str = "$fs_unit_split_at";

/// The unit's own split read entry (`o.x` feeding arithmetic): the hits of
/// `local_read_entry` with the value split as `$fs_property_split_at` splits
/// it, and that runtime entry otherwise (tail call). Inlined into small
/// functions, where the imported entry's call costs about 45 instructions.
fn local_split_entry() -> tarnik_ast::WatFunction {
    let mut f = tarnik_ast::WatFunction::new(LOCAL_SPLIT.trim_start_matches('$'));
    f.add_param("$target", &WasmType::Anyref);
    f.add_param("$name", &WasmType::I32);
    f.add_param("$site", &WasmType::I32);
    f.results = vec![WasmType::F64, WasmType::Anyref];
    f.add_local_exact("$object", WasmType::Ref("$Object".into(), tarnik_ast::Nullable::False));
    f.add_local_exact("$shape", WasmType::Ref("$PropertyShape".into(), tarnik_ast::Nullable::False));
    f.add_local_exact("$slot", WasmType::I32);
    f.add_local_exact("$property", WasmType::Ref("$Property".into(), tarnik_ast::Nullable::True));
    f.add_local_exact("$value", WasmType::Anyref);
    f.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
        "(block $miss
           (block $object_case (result (ref $Object))
             local.get $target
             br_on_cast $object_case anyref (ref $Object)
             drop br $miss)
           local.tee $object struct.get $Object $value
           (block $ordinary (param anyref)
             br_on_null $ordinary
             ref.test (ref $RegExpRecord) i32.eqz br_if $miss)
           (block $found (result anyref)
             local.get $object
             (block $compact (param (ref $PropertyMap)) (result (ref $PropertyShape))
               struct.get $PropertyMap $shape br_on_non_null $compact
               local.get $object struct.get $PropertyMap $size
               local.get $site i32.load local.tee $slot i32.le_u br_if $miss
               local.get $object struct.get $PropertyMap $entries local.get $slot
               array.get $PropertyEntriesArray br_on_null $miss local.tee $property
               struct.get $Property $key local.get $name i32.ne br_if $miss
               local.get $property struct.get $Property $flags i32.const 24 i32.and br_if $miss
               local.get $property struct.get $Property $value br $found)
             local.tee $shape struct.get $PropertyShape $id i32.const 1 i32.add
             local.get $site i32.load offset=24 i32.ne
             if
               local.get $object local.get $shape local.get $name local.get $site
               call $fs_read_compact_miss br $found
             end
             local.get $object struct.get $PropertyMap $values
             local.get $site i32.load offset=28 array.get $PropertyValuesArray)
           {value} return)",
        value = crate::element_reads::split_value()
    ))));
    for instruction in [
        W::local_get("$target"), W::local_get("$name"), W::local_get("$site"),
        W::return_call(crate::element_reads::PROPERTY_SPLIT_AT),
    ] {
        f.add_instruction(instruction);
    }
    f
}

pub(crate) fn tier2_local_read_entry(method: bool, typed_miss: bool) -> tarnik_ast::WatFunction {
    if method {
        return method_sites::unit_method_entry("fs_unit_method_at", "$fs_read_method_at");
    }
    if typed_miss { compact_read_entry() } else { local_read_entry() }
}

pub(crate) fn tier2_local_array_method_entry() -> tarnik_ast::WatFunction {
    method_sites::unit_array_method_entry("fs_unit_array_method_at", "$fs_read_method_at")
}

pub(crate) fn tier2_local_string_method_entry() -> tarnik_ast::WatFunction {
    string_method_named("fs_unit_string_method_at")
}

pub(crate) fn tier2_local_split_entry() -> tarnik_ast::WatFunction {
    local_split_entry()
}

pub(crate) fn tier2_local_store_entry(inline_secondary: bool) -> tarnik_ast::WatFunction {
    local_store_entry(inline_secondary)
}

pub(crate) fn tier2_local_store_other_shape() -> tarnik_ast::WatFunction {
    local_store_other_shape()
}

/// A function under `INLINE_CALLER_SIZE` with this many split read and
/// store sites in loops takes all its loop sites inline: Wasmtime stops
/// inlining the unit's entries once the caller and callee sizes pass its
/// sum threshold (2,000 CLIF values), after a few sites (plb-nbody's
/// `advance`: 33 loop sites, about 400 instructions). Plain reads do not
/// count: functions of mostly plain reads miss more (earley-boyer +0.5%
/// when they count).
const INLINE_LOOP_SITES: usize = 8;

/// Instruction count for `INLINE_CALLER_SIZE`, excluding a speculative
/// `$fs_typed_copy` block so duplicating a small function's body cannot flip
/// `small` to `false` and trigger unbounded loop property inlining.
fn instruction_count_for_inlining(list: &[W], skip_typed_copy: bool) -> usize {
    if !skip_typed_copy {
        return crate::global_records::instruction_count(list);
    }
    let mut count = 0;
    for instruction in list {
        if matches!(instruction, W::Block { label, .. } if label == crate::type_hints::TYPED_COPY) {
            continue;
        }
        count += 1;
        crate::late_cleanup::for_each_list(instruction, |inner| {
            count += instruction_count_for_inlining(inner, true);
        });
    }
    count
}

/// The split read and store sites in loops.
fn loop_sites(list: &[W], in_loop: bool, skip_typed_copy: bool) -> usize {
    let mut count = 0;
    for (index, instruction) in list.iter().enumerate() {
        if skip_typed_copy
            && matches!(instruction, W::Block { label, .. } if label == crate::type_hints::TYPED_COPY)
        {
            continue;
        }
        let address = in_loop
            && index > 0
            && list[index - 1].i32_identity().is_some();
        match instruction {
            W::Call(callee) if address && (callee == crate::element_reads::PROPERTY_SPLIT_AT || callee == "$set_property_value_at") => count += 1,
            _ => {
                let nested = in_loop || matches!(instruction, W::Loop { .. });
                crate::late_cleanup::for_each_list(instruction, |list| count += loop_sites(list, nested, skip_typed_copy));
            }
        }
    }
    count
}

#[cfg(test)]
fn inline_loop_list(list: &mut tarnik_ast::InstructionsList, in_loop: bool) -> (usize, usize) {
    inline_loop_list_with(list, in_loop, false)
}

fn inline_loop_list_with(
    list: &mut tarnik_ast::InstructionsList,
    in_loop: bool,
    use_cold_miss: bool,
) -> (usize, usize) {
    let (mut reads, mut stores) = (0, 0);
    let mut out: Vec<W> = Vec::with_capacity(list.len());
    for instruction in std::mem::take(list) {
        // The translator marked this statement as part of an oversized
        // body. Inlining here adds raw Wasm with references to caller
        // locals, so the later splitter would have to keep the entire
        // statement inline. A bundle with many for-of loops can then
        // leave megabytes of native code in one function. Keep the same
        // cached property operations out of line across this boundary.
        if matches!(&instruction, W::Block { label, .. } if label == jawsm::SPLIT_BLOCK_LABEL) {
            out.push(instruction);
            continue;
        }
        let address = in_loop
            && out.last().and_then(W::data_identity).is_some();
        match &instruction {
            // A split read (`o.x` feeding arithmetic) as well: box2d's loops.
            W::Call(callee) if address && (callee == "$fs_read_named_property_at" || callee == crate::element_reads::PROPERTY_SPLIT_AT) => {
                let split = callee == crate::element_reads::PROPERTY_SPLIT_AT;
                let address = out.pop().unwrap();
                out.extend(inline_split_at_with(address, split, use_cold_miss));
                reads += 1;
                continue;
            }
            // An existing own data property's store (`inline_store_at`).
            W::Call(callee) if address && callee == "$set_property_value_at" => {
                let address = out.pop().unwrap();
                out.extend(inline_store_at(address));
                stores += 1;
                continue;
            }
            _ => {}
        }
        let nested = in_loop || matches!(instruction, W::Loop { .. });
        crate::late_cleanup::for_each_list(&instruction, |list| {
            let (r, s) = inline_loop_list_with(list, nested, use_cold_miss);
            reads += r;
            stores += s;
        });
        out.push(instruction);
    }
    *list = out;
    (reads, stores)
}

/// A function with this local (an i32) takes its split property reads'
/// hit path inline (`inline_split_at`): numeric_locals adds it to bodies
/// that type hints specialized, whose field reads are mostly Numbers. The
/// local holds the read's cell.
pub(crate) const INLINE_SITE: &str = "$fs_inline_site";
/// With [`INLINE_SITE`], only sites in the typed copy (the block labelled
/// `type_hints::TYPED_COPY`) go inline: an inline entry's original rest
/// runs only when the guard fails.
pub(crate) const INLINE_COPY: &str = "$fs_inline_copy";

fn inline_split_locals() -> [(&'static str, WasmType); 10] {
    use tarnik_ast::Nullable;
    [
        (INLINE_SITE, WasmType::I32),
        ("$fs_inline_split_hint", WasmType::I32),
        ("$fs_inline_split_entry", WasmType::Ref("$Property".into(), Nullable::True)),
        ("$fs_inline_split_target", WasmType::Anyref),
        ("$fs_inline_split_name", WasmType::I32),
        ("$fs_inline_split_object", WasmType::Ref("$Object".into(), Nullable::True)),
        ("$fs_inline_split_shape", WasmType::Ref("$PropertyShape".into(), Nullable::True)),
        ("$fs_inline_split_value", WasmType::Anyref),
        ("$fs_inline_result_f", WasmType::F64),
        ("$fs_inline_result_r", WasmType::Anyref),
    ]
}

/// `$fs_property_split_at`'s hit path (src/element_reads.rs) in place of
/// its call, with the receiver and name on the stack and the cell at
/// `address`: a plain Object whose compact shape the cell recorded, with a
/// Number in the recorded slot, gives `(number, null)` without a call.
/// The compact miss passes the decoded shape to the shared continuation.
/// Other receivers use the general entry.
///
/// With `split` false, `fs_read_named_property_at` instead: the recorded
/// slot's value itself, whatever it holds.
fn inline_split_at(address: W, split: bool) -> Vec<W> {
    inline_split_at_with(address, split, false)
}

fn inline_split_at_with(address: W, split: bool, use_cold_miss: bool) -> Vec<W> {
    use tarnik_ast::{Nullable, Signature};
    let reference = |name: &str| WasmType::Ref(name.into(), Nullable::False);
    // The found value on the stack: the result locals, then out. A split
    // read takes a Number's value out of its box; anything else misses.
    let found = |split: bool| {
        if !split {
            return vec![W::local_set("$fs_inline_result_r"), W::br("$fs_split_done")];
        }
        vec![
            W::local_tee("$fs_inline_split_value"),
            W::ref_test(reference("$Number")),
            W::I32Eqz,
            W::br_if("$fs_split_miss"),
            W::local_get("$fs_inline_split_value"),
            W::ref_cast(reference("$Number")),
            W::struct_get("$Number", "$value"),
            W::local_set("$fs_inline_result_f"),
            W::ref_null_any(),
            W::local_set("$fs_inline_result_r"),
            W::br("$fs_split_done"),
        ]
    };
    let cell = |offset: i32| vec![W::local_get(INLINE_SITE), W::I32Const(offset), W::I32Add, W::I32Load(None)];
    // A cell that never recorded an own shape (a dictionary's site, such as
    // gbemu's large objects) tries a dictionary's own data property at the
    // cell's entry hint, as the unit's read entry does (a call of the
    // runtime's costs about 70 instructions).
    let mut dictionary = vec![
        W::local_get("$fs_inline_split_target"),
        W::ref_test(reference("$Object")),
        W::I32Eqz,
        W::br_if("$fs_split_miss"),
        W::local_get("$fs_inline_split_target"),
        W::ref_cast(reference("$Object")),
        W::local_tee("$fs_inline_split_object"),
        W::struct_get("$Object", "$value"),
        W::ref_test(WasmType::NullRef),
        W::I32Eqz,
        W::br_if("$fs_split_miss"),
        W::local_get("$fs_inline_split_object"),
        W::struct_get("$PropertyMap", "$shape"),
        W::local_tee("$fs_inline_split_shape"),
        W::ref_test(WasmType::NullRef),
        W::I32Eqz,
        W::br_if("$fs_split_other_shape"),
        W::local_get("$fs_inline_split_object"),
        W::struct_get("$PropertyMap", "$size"),
    ];
    dictionary.extend(cell(0));
    dictionary.extend([
        W::local_tee("$fs_inline_split_hint"),
        W::I32LeU,
        W::br_if("$fs_split_miss"),
        W::local_get("$fs_inline_split_object"),
        W::struct_get("$PropertyMap", "$entries"),
        W::local_get("$fs_inline_split_hint"),
        W::array_get("$PropertyEntriesArray"),
        W::local_tee("$fs_inline_split_entry"),
        W::ref_test(WasmType::NullRef),
        W::br_if("$fs_split_miss"),
        W::local_get("$fs_inline_split_entry"),
        W::struct_get("$Property", "$key"),
        W::local_get("$fs_inline_split_name"),
        W::I32Ne,
        W::br_if("$fs_split_miss"),
        W::local_get("$fs_inline_split_entry"),
        W::struct_get("$Property", "$flags"),
        W::I32Const(24),
        W::I32And,
        W::br_if("$fs_split_miss"),
        W::local_get("$fs_inline_split_entry"),
        W::struct_get("$Property", "$value"),
    ]);
    dictionary.extend(found(split));
    let mut own = cell(24);
    own.extend([W::br_if("$fs_split_own")]);
    own.extend(dictionary);
    let mut hit = vec![W::block("$fs_split_own", Signature::default(), own)];
    hit.extend([
        W::local_get("$fs_inline_split_target"),
        W::ref_test(reference("$Object")),
        W::I32Eqz,
        W::br_if("$fs_split_miss"),
        W::local_get("$fs_inline_split_target"),
        W::ref_cast(reference("$Object")),
        W::local_tee("$fs_inline_split_object"),
        W::struct_get("$Object", "$value"),
        W::ref_test(WasmType::NullRef),
        W::I32Eqz,
        W::br_if("$fs_split_miss"),
        // A null shape (a dictionary) never matches: ids + 1 are positive
        // and an empty cell holds 0, which took the dictionary path.
        W::local_get("$fs_inline_split_object"),
        W::struct_get("$PropertyMap", "$shape"),
        W::ref_test(reference("$PropertyShape")),
        W::I32Eqz,
        W::br_if("$fs_split_miss"),
        W::local_get("$fs_inline_split_object"),
        W::struct_get("$PropertyMap", "$shape"),
        W::local_tee("$fs_inline_split_shape"),
        W::struct_get("$PropertyShape", "$id"),
        W::I32Const(1),
        W::I32Add,
    ]);
    hit.extend(cell(24));
    hit.extend([W::I32Ne, W::br_if("$fs_split_other_shape")]);
    hit.extend([W::local_get("$fs_inline_split_object"), W::struct_get("$PropertyMap", "$values")]);
    hit.extend(cell(28));
    // A compact slot under a recorded positive shape id is plain data.
    hit.push(W::array_get("$PropertyValuesArray"));
    hit.extend(found(split));
    let mut compact = vec![
        W::block("$fs_split_other_shape", Signature::default(), hit),
        W::local_get("$fs_inline_split_object"),
        W::Identifier("ref.as_non_null".into()),
        W::local_get("$fs_inline_split_shape"),
        W::Identifier("ref.as_non_null".into()),
        W::local_get("$fs_inline_split_name"),
        W::local_get(INLINE_SITE),
    ];
    if use_cold_miss {
        compact.push(W::global_get(COLD_READ_MISS_REF));
        compact.push(W::Identifier(format!("call_ref {COLD_READ_MISS_TYPE}")));
    } else {
        compact.push(W::call("$fs_read_compact_miss"));
    }
    // The typed miss already performed Get, including any getter. Split
    // its result here so a nonnumber cannot repeat that lookup.
    if split {
        compact.push(W::Identifier(crate::allocator::flat_body(
            "local.set $fs_inline_split_value
             (block $boxed (result (ref $Number))
               local.get $fs_inline_split_value
               br_on_cast $boxed anyref (ref $Number)
               drop f64.const 0 local.set $fs_inline_result_f
               i32.const 7300731 ref.i31 local.get $fs_inline_split_value
               local.get $fs_inline_split_value ref.is_null select (result anyref)
               local.set $fs_inline_result_r br $fs_split_done)
             struct.get $Number $value local.set $fs_inline_result_f
             ref.null any local.set $fs_inline_result_r br $fs_split_done",
        )));
    } else {
        compact.extend(found(false));
    }
    if !split {
        return vec![
            W::local_set("$fs_inline_split_name"),
            W::local_set("$fs_inline_split_target"),
            address,
            W::local_set(INLINE_SITE),
            W::block(
                "$fs_split_done",
                Signature::default(),
                vec![
                    W::block("$fs_split_miss", Signature::default(), compact),
                    W::local_get("$fs_inline_split_target"),
                    W::local_get("$fs_inline_split_name"),
                    W::local_get(INLINE_SITE),
                    W::call("$fs_read_named_property_at"),
                    W::local_set("$fs_inline_result_r"),
                ],
            ),
            W::local_get("$fs_inline_result_r"),
        ];
    }
    vec![
        W::local_set("$fs_inline_split_name"),
        W::local_set("$fs_inline_split_target"),
        address,
        W::local_set(INLINE_SITE),
        W::block(
            "$fs_split_done",
            Signature::default(),
            vec![
                W::block("$fs_split_miss", Signature::default(), compact),
                W::local_get("$fs_inline_split_target"),
                W::local_get("$fs_inline_split_name"),
                W::local_get(INLINE_SITE),
                W::call(crate::element_reads::PROPERTY_SPLIT_AT),
                W::local_set("$fs_inline_result_r"),
                W::local_set("$fs_inline_result_f"),
            ],
        ),
        W::local_get("$fs_inline_result_f"),
        W::local_get("$fs_inline_result_r"),
    ]
}

fn inline_store_locals() -> [(&'static str, WasmType); 11] {
    use tarnik_ast::Nullable;
    [
        (INLINE_SITE, WasmType::I32),
        ("$fs_inline_store_entry", WasmType::Ref("$Property".into(), Nullable::True)),
        ("$fs_inline_store_target", WasmType::Anyref),
        ("$fs_inline_store_name", WasmType::I32),
        ("$fs_inline_store_value", WasmType::Anyref),
        ("$fs_inline_store_object", WasmType::Ref("$Object".into(), Nullable::True)),
        ("$fs_inline_store_shape", WasmType::Ref("$PropertyShape".into(), Nullable::True)),
        ("$fs_inline_store_slot", WasmType::I32),
        ("$fs_inline_store_shape_word", WasmType::I32),
        ("$fs_inline_store_primary", WasmType::I32),
        ("$fs_inline_store_packed", WasmType::I32),
    ]
}

/// `set_property_value_at`'s replacing hit path (`site_paths` below) in
/// place of its call, with the receiver, name and value on the stack and the
/// cell at `address`: a compact shape match proves the recorded slot is
/// writable data. The cell's dictionary hint is validated against a live entry.
fn inline_store_at(address: W) -> Vec<W> {
    use tarnik_ast::{Nullable, Signature};
    let reference = |name: &str| WasmType::Ref(name.into(), Nullable::False);
    let miss = "$fs_store_miss";
    // A negative primary word marks a dictionary. Try an existing
    // writable data property at the cell's entry hint, as the miss takes
    // it, and the miss otherwise (gbemu's emulator object).
    let dictionary = vec![
        W::local_get(INLINE_SITE),
        W::I32Const(24),
        W::I32Add,
        W::I32Load(None),
        W::I32Const(0),
        W::I32GeS,
        W::br_if("$fs_store_compact"),
        W::local_get("$fs_inline_store_target"),
        W::ref_test(reference("$Object")),
        W::I32Eqz,
        W::br_if(miss),
        W::local_get("$fs_inline_store_target"),
        W::ref_cast(reference("$Object")),
        W::local_tee("$fs_inline_store_object"),
        W::struct_get("$Object", "$value"),
        W::ref_test(WasmType::NullRef),
        W::I32Eqz,
        W::br_if(miss),
        W::local_get("$fs_inline_store_object"),
        W::struct_get("$PropertyMap", "$shape"),
        W::ref_test(WasmType::NullRef),
        W::I32Eqz,
        W::br_if(miss),
        W::local_get("$fs_inline_store_object"),
        W::struct_get("$PropertyMap", "$size"),
        W::local_get(INLINE_SITE),
        W::I32Load(None),
        W::local_tee("$fs_inline_store_slot"),
        W::I32LeU,
        W::br_if(miss),
        W::local_get("$fs_inline_store_object"),
        W::struct_get("$PropertyMap", "$entries"),
        W::local_get("$fs_inline_store_slot"),
        W::array_get("$PropertyEntriesArray"),
        W::local_tee("$fs_inline_store_entry"),
        W::ref_test(WasmType::NullRef),
        W::br_if(miss),
        W::local_get("$fs_inline_store_entry"),
        W::struct_get("$Property", "$key"),
        W::local_get("$fs_inline_store_name"),
        W::I32Ne,
        W::br_if(miss),
        // Writable, neither getter, setter nor pinned (PROPERTY_* in jawsm).
        W::local_get("$fs_inline_store_entry"),
        W::struct_get("$Property", "$flags"),
        W::I32Const(281),
        W::I32And,
        W::I32Const(1),
        W::I32Ne,
        W::br_if(miss),
        W::local_get("$fs_inline_store_value"),
        W::ref_test(reference("$AccessorMethod")),
        W::br_if(miss),
        W::local_get("$fs_inline_store_entry"),
        W::local_get("$fs_inline_store_value"),
        W::struct_set("$Property", "$value"),
        W::br("$fs_store_done"),
    ];
    let slot = compact_store_slot(INLINE_SITE, "$fs_inline_store_shape", "$fs_inline_store_shape_word",
        "$fs_inline_store_primary", "$fs_inline_store_packed", "$fs_inline_store_add");
    let hit = vec![
        W::block("$fs_store_compact", Signature::default(), dictionary),
        W::Identifier(crate::allocator::flat_body(&format!(
            "(block $obj (result (ref $Object))
               local.get $fs_inline_store_target br_on_cast $obj anyref (ref $Object) drop br {miss})
             local.tee $fs_inline_store_object struct.get $Object $value ref.is_null i32.eqz br_if {miss}
             local.get $fs_inline_store_object struct.get $PropertyMap $shape br_on_null {miss}
             local.set $fs_inline_store_shape
             (block $fs_inline_store_add
               {slot} local.set $fs_inline_store_slot
               local.get $fs_inline_store_object struct.get $PropertyMap $values local.get $fs_inline_store_slot
               local.get $fs_inline_store_value array.set $PropertyValuesArray br $fs_store_done)
             local.get $fs_inline_store_object ref.as_non_null local.get $fs_inline_store_shape ref.as_non_null
             local.get $fs_inline_store_name local.get $fs_inline_store_value local.get {INLINE_SITE}
             call $fs_set_property_add_at br $fs_store_done"
        ))),
    ];
    vec![
        W::local_set("$fs_inline_store_value"),
        W::local_set("$fs_inline_store_name"),
        W::local_set("$fs_inline_store_target"),
        address,
        W::local_set(INLINE_SITE),
        W::block(
            "$fs_store_done",
            Signature::default(),
            vec![
                W::block(miss, Signature::default(), hit),
                W::local_get("$fs_inline_store_target"),
                W::local_get("$fs_inline_store_name"),
                W::local_get("$fs_inline_store_value"),
                W::local_get(INLINE_SITE),
                W::call("$set_property_value_miss"),
            ],
        ),
    ]
}

/// The hit paths of the property sites (vendor/jawsm/src/wasm.rs keeps
/// their readable versions as the stubs these replace): each tests the
/// receiver's type once (`br_on_cast`) where the DSL's `ref_test!` and `as`
/// test it twice, and reads the shape without a second null check, which
/// leaves a compact own read or store about a third shorter. The misses are
/// the DSL's `_miss` functions, tail-called with the same arguments.
///
/// The text keeps `if`, `else` and `end` on lines of their own: the WAT
/// printer's exception modernizer (src/exceptions.rs) pairs them by line.
pub(crate) fn install_site_paths(module: &mut WatModule) -> Result<()> {
    site_paths(module, false)
}

/// Whole modules can inline the own entry into JS callers. Separately compiled
/// runtimes cannot: keep their other shape/hint paths together to avoid tails.
pub(crate) fn install_whole_site_paths(module: &mut WatModule) -> Result<()> {
    site_paths(module, true)
}

/// Load the compact holder's current value after the caller has matched
/// the receiver shape. Both tiers use the native tag, epoch and first
/// prototype identity. A table collision takes the caller's miss branch.
pub(crate) fn compact_holder_load(site: &str, object: &str, entry: &str, key: &str) -> String {
    format!("{site} i32.const -1640531535 i32.mul i32.const 22 i32.shr_u local.tee {entry}
        i32.const 4 i32.shl global.get $fs_holder_cache_offset i32.add local.set {key}
        local.get {key} i32.load {site} i32.ne br_if $miss
        local.get {key} i32.load offset=4 global.get $fs_watch_epoch i32.ne br_if $miss
        (block $first_case (result (ref $Object))
          local.get {object} struct.get $Object $own_prototype br_on_cast $first_case anyref (ref $Object)
          drop br $miss)
        struct.get $PropertyMap $identity i32.const 536870911 i32.and
        local.get {key} i32.load offset=8 i32.ne br_if $miss
        global.get $fs_holder_refs local.get {entry} array.get $FSObjectArray
        br_on_null $miss struct.get $PropertyMap $values
        local.get {key} i32.load offset=12 array.get $PropertyValuesArray")
}

fn site_paths(module: &mut WatModule, inline_own: bool) -> Result<()> {
    use tarnik_ast::{Nullable, WatFunction};
    let reference = |name: &str| WasmType::Ref(name.into(), Nullable::False);
    let nullable = |name: &str| WasmType::Ref(name.into(), Nullable::True);
    // A site records a shape id only after proving this name is an own data
    // property (and writable at a store). IDs are immutable and never reused.
    // Keep its slot separate from the legacy hint used by other receiver kinds.
    let own = |value: &str| {
        format!(
            "local.get $shape struct.get $PropertyShape $id i32.const 1 i32.add local.tee $shape_word
             local.get $site i32.load offset=24 i32.ne
             if
               ;; A negative identity denotes an own accessor, not raw data.
               i32.const 0 local.get $shape_word i32.sub
               local.get $site i32.load offset=24 i32.ne br_if $miss
               local.get $map local.get $site i32.load offset=28 local.get $target
               return_call $fs_compact_value
             end
             local.get $site i32.load offset=28 local.set $slot
             {value}"
        )
    };
    // An Object without an internal value and with a compact map.
    let receiver = "(block $object_case (result (ref $Object))
           local.get $target
           br_on_cast $object_case anyref (ref $Object)
           drop br $miss)
         local.tee $object struct.get $Object $value ref.is_null i32.eqz br_if $miss
         local.get $object local.tee $map
         struct.get $PropertyMap $shape br_on_null $miss local.set $shape";
    // The same, except that a dictionary's own data property at the cell's
    // entry hint (fs_read_own_entry_at) is read too: `Math.PI`, a namespace
    // object's member.
    let dictionary = "local.get $object local.tee $map
         (block $compact (param (ref $PropertyMap)) (result (ref $PropertyShape))
           struct.get $PropertyMap $shape br_on_non_null $compact
           local.get $map struct.get $PropertyMap $size
           local.get $site i32.load local.tee $slot
           i32.le_u br_if $miss
           local.get $map struct.get $PropertyMap $entries local.get $slot
           array.get $PropertyEntriesArray br_on_null $miss local.tee $property
           struct.get $Property $key local.get $name i32.ne br_if $miss
           local.get $property struct.get $Property $flags i32.const 24 i32.and br_if $miss
           local.get $property struct.get $Property $value return)
         local.set $shape";
    let different_shape = "local.get $site i32.load offset=8
        local.get $shape struct.get $PropertyShape $id i32.const 1 i32.add i32.ne";
    let holder_slot = format!("{} return", compact_holder_load("local.get $site", "$object", "$entry", "$key"));
    let inherited = format!("{different_shape} br_if $miss {holder_slot}");
    // A store that adds `name` as the site recorded for this shape
    // (set_property_value_miss): an extensible receiver whose watched chain
    // holds (fs_watched_chain_holds) gets the shape's last transition, if it
    // is by `name`, and the value in the next slot of its values array,
    // which grows as in fs_compact_append; anything else misses. The chain
    // record does not depend on the receiver's layout, so another shape whose
    // immutable key filter proves that it lacks `name` uses it too, as does a
    // receiver without a prototype. Intrinsic receivers take the miss, which
    // invalidates the indexed-prototype cell.
    let key_bit_name = method_sites::inline_key_bit("$name");
    let grown_capacity = crate::allocator::flat_body(
        "local.tee $slot i32.const 8 i32.eq
         if i32.const 6 local.set $slot end
         local.get $slot",
    );
    let copy_values = crate::allocator::flat_body(
        "local.get $hint
         if
           local.get $grown i32.const 0 local.get $values i32.const 0 local.get $hint
           array.copy $PropertyValuesArray $PropertyValuesArray
         end",
    );
    // The site entry keeps the recorded shape's add inline; the unit entries' add
    // path (fs_set_property_add_at) also takes the shared chain records.
    let add_tail = format!(
        "(block $next_found (result (ref $PropertyShape))
           (block $probe
             local.get $shape struct.get $PropertyShape $transition local.tee $walk br_on_null $probe
             struct.get $PropertyShape $key local.get $name i32.ne br_if $probe
             local.get $walk ref.as_non_null br $next_found)
           ;; Another constructor's chain from the same parent (every
           ;; instance starts at the one empty shape, whose recent
           ;; transition alternates). Follow the same linear probe sequence as
           ;; fs_property_transition_flags for data flags. The table is at
           ;; most half full, so a missing key always reaches a null slot.
           global.get $fs_property_shape_hints local.tee $hints array.len local.tee $slot i32.eqz br_if $miss
           local.get $name local.get $name i32.const 10 i32.shr_s i32.xor
           local.get $shape struct.get $PropertyShape $id i32.const 131 i32.mul i32.xor
           local.get $slot i32.const 1 i32.sub local.tee $slot i32.and local.set $hint
           (block $hit
             (loop $probe_shape
               local.get $hints local.get $hint array.get $PropertyShapes local.tee $walk br_on_null $miss
               struct.get $PropertyShape $key local.get $name i32.eq
               if
                 local.get $walk struct.get $PropertyShape $parent local.get $shape ref.eq br_if $hit
               end
               local.get $hint i32.const 1 i32.add local.get $slot i32.and local.set $hint
               br $probe_shape))
           ;; As fs_property_transition_flags: the recent transition again.
           local.get $shape local.get $walk struct.set $PropertyShape $transition
           local.get $walk ref.as_non_null)
         local.set $next
         local.get $next struct.get $PropertyShape $attributes ref.is_null i32.eqz br_if $miss
         local.get $map struct.get $PropertyMap $values local.tee $values array.len
         local.get $map struct.get $PropertyMap $size local.tee $hint
         i32.le_u
         if
           ;; Grow as fs_compact_append does: 4, 6, then twice, at most {keys}.
           ;; Four slots occupy the same 32-byte allocation as three.
           local.get $values array.len i32.eqz
           if (result i32)
             i32.const 4
           else
             local.get $values array.len i32.const 1 i32.shl
           end
           {grown_capacity} i32.const {keys} i32.gt_u
           if
             i32.const {keys} local.set $slot
           end
           local.get $slot array.new_default $PropertyValuesArray local.set $grown
           {copy_values}
           local.get $map local.get $grown struct.set $PropertyMap $values
           local.get $grown local.set $values
         end
         local.get $values local.get $hint local.get $value array.set $PropertyValuesArray
         local.get $map local.get $next struct.set $PropertyMap $shape
         local.get $map local.get $hint i32.const 1 i32.add struct.set $PropertyMap $size
         local.get $map struct.get $PropertyMap $identity i32.const {watched} i32.and
         if
           return_call $fs_watch_bump
         end
         return",
        watched = 1 << 30,
        keys = 64,
    );
    let add_exact = format!(
        "local.get $map struct.get $PropertyMap $identity i32.const {closed} i32.and br_if $miss
         local.get $site i32.load offset=20 i32.const 512 i32.lt_s br_if $miss
         local.get $site i32.load offset=16 global.get $fs_watch_epoch i32.ne br_if $miss
         local.get $site i32.load offset=8
         local.get $shape struct.get $PropertyShape $id i32.const 1 i32.add
         i32.ne
         if
           local.get $name i32.const 0 i32.le_s br_if $miss
           local.get $shape struct.get $PropertyShape $filter
           {key_bit_name} i64.and i64.const 0 i64.ne br_if $miss
         end
         (block $first_case (result (ref $Object))
           local.get $object struct.get $Object $own_prototype
           br_on_cast $first_case anyref (ref $Object)
           drop br $miss)
         struct.get $PropertyMap $identity
         i32.const {mask} i32.and
         local.get $site i32.load offset=12 i32.const {watched} i32.or
         i32.ne br_if $miss
         {add_tail}",
        mask = 0x5fff_ffff,
        watched = 1 << 30,
        closed = i32::MIN | 1 << 29,
    );
    let add = format!(
        "local.get $map struct.get $PropertyMap $identity i32.const {closed} i32.and br_if $miss
         (block $chain_ok
           (block $first_case (result (ref $Object))
             local.get $object struct.get $Object $own_prototype
             br_on_cast $first_case anyref (ref $Object)
             (block $no_prototype (param anyref)
               br_on_null $no_prototype
               (block $null_case (param anyref) (result (ref i31))
                 br_on_cast $null_case anyref (ref i31) drop br $miss)
               i31.get_u i32.const 2 i32.ne br_if $miss)
             local.get $name i32.const 0 i32.le_s br_if $miss
             local.get $shape struct.get $PropertyShape $filter
             {key_bit_name} i64.and i64.const 0 i64.ne br_if $miss
             br $chain_ok)
           struct.get $PropertyMap $identity
           i32.const {mask} i32.and
           local.get $site i32.load offset=12 i32.const {watched} i32.or
           i32.ne br_if $miss
           local.get $site i32.load offset=20 i32.const 512 i32.lt_s br_if $miss
           local.get $site i32.load offset=16 global.get $fs_watch_epoch i32.ne br_if $miss
           local.get $site i32.load offset=8
           local.get $shape struct.get $PropertyShape $id i32.const 1 i32.add
           i32.ne
           if
             local.get $name i32.const 0 i32.le_s br_if $miss
             local.get $shape struct.get $PropertyShape $filter
             {key_bit_name} i64.and i64.const 0 i64.ne br_if $miss
           end
         )
         {add_tail}",
        mask = 0x5fff_ffff,
        watched = 1 << 30,
        // Non-extensible (bit 31) or an intrinsic prototype (FS_MAP_INTRINSIC).
        closed = i32::MIN | 1 << 29,
    );
    // Another layout or no prototype at a site entry: the shared-record add
    // when the key filter proves that the receiver lacks `name`.
    let general_add = format!(
        "local.get $shape struct.get $PropertyShape $filter {key_bit_name} i64.and i64.eqz
         if
           local.get $object local.get $shape local.get $name local.get $value local.get $site
           return_call $fs_set_property_add_general
         end"
    );
    // A direct compact data holder is cheaper than a validity-table probe:
    // the receiver shape proves absence and the holder shape fixes slot/flags.
    let has_getter_ref = module.get_function("fs_call_getter").is_some();
    if has_getter_ref && !module.globals.contains_key("$fs_call_getter_ref") {
        module.add_type(
            "$fs_getter_type",
            WasmType::Func {
                name: None,
                signature: Box::new(tarnik_ast::Signature {
                    params: vec![
                        (None, reference("$Function")),
                        (None, WasmType::Anyref),
                    ],
                    result: Some(WasmType::Anyref),
                }),
            },
        );
        module.globals.insert(
            "$fs_call_getter_ref".into(),
            tarnik_ast::Global {
                name: "$fs_call_getter_ref".into(),
                ty: reference("$fs_getter_type"),
                init: vec![W::RefFunc("$fs_call_getter".into())],
                mutable: false,
            },
        );
    }
    let call_getter = if has_getter_ref {
        "global.get $fs_call_getter_ref return_call_ref $fs_getter_type"
    } else {
        "return_call $fs_call_getter"
    };
    let direct_slot = format!("local.get $site i32.load offset=20 i32.const 1 i32.ne br_if $direct_miss
         (block $direct_object (result (ref $Object))
           local.get $object struct.get $Object $own_prototype
           br_on_cast $direct_object anyref (ref $Object)
           drop br $direct_miss)
         local.tee $holder struct.get $Object $value ref.is_null i32.eqz br_if $direct_miss
         (block $compact_holder (result (ref $PropertyShape))
           local.get $holder struct.get $PropertyMap $shape br_on_non_null $compact_holder
           ;; Large prototypes (notably parsers) remain dictionaries. Validate
           ;; their live entry directly, just as the original method path did.
           local.get $holder struct.get $PropertyMap $size
           local.get $site i32.load offset=4 local.tee $hint i32.le_u br_if $direct_miss
           local.get $holder struct.get $PropertyMap $entries local.get $hint
           array.get $PropertyEntriesArray br_on_null $direct_miss local.tee $property
           struct.get $Property $key local.get $name i32.ne br_if $direct_miss
           local.get $property struct.get $Property $flags i32.const 24 i32.and br_if $direct_miss
           local.get $property struct.get $Property $value return)
         local.set $held_shape
         (block $direct_hint
           local.get $held_shape struct.get $PropertyShape $id i32.const 1 i32.add
           local.get $site i32.load offset=16 i32.ne br_if $direct_hint
           local.get $holder struct.get $PropertyMap $values
           local.get $site i32.load offset=4 array.get $PropertyValuesArray return)
         local.get $held_shape struct.get $PropertyShape $id i32.const 1 i32.add
         local.tee $held_word local.get $site i32.load offset=16 i32.add i32.eqz
         if
           local.get $holder struct.get $PropertyMap $values
           local.get $site i32.load offset=4 array.get $PropertyValuesArray
           local.tee $compact_value
           (block $direct_acc (param anyref) (result (ref $AccessorMethod))
             br_on_cast $direct_acc anyref (ref $AccessorMethod)
             return)
           struct.get $AccessorMethod $get
           (block $direct_get (param (ref null $Function)) (result (ref $Function))
             br_on_non_null $direct_get
             ref.null any return)
           local.get $target {call_getter}
         end
         ;; Different prototypes can share the receiver's own shape. A live
         ;; key hint preserves their cheap path without a chain-cache refill.
         local.get $holder struct.get $PropertyMap $size
         local.get $site i32.load offset=4 local.tee $hint i32.le_u br_if $direct_miss
         local.get $held_shape struct.get $PropertyShape $keys local.get $hint array.get $I32Array
         local.get $name i32.ne br_if $direct_miss
         local.get $holder struct.get $PropertyMap $values local.get $hint array.get $PropertyValuesArray
         local.tee $compact_value ref.test (ref $AccessorMethod)
         if
           ;; A negative direct-holder shape records an accessor. Always
           ;; load its live descriptor and pass the original receiver.
           local.get $site i32.const 0 local.get $held_word i32.sub i32.store offset=16
           local.get $compact_value ref.cast (ref $AccessorMethod) struct.get $AccessorMethod $get
           (block $direct_hint_get (param (ref null $Function)) (result (ref $Function))
             br_on_non_null $direct_hint_get
             ref.null any return)
           local.get $target {call_getter}
         end
         local.get $site local.get $held_word i32.store offset=16
         local.get $compact_value return");
    // The direct holder is the receiver's own prototype: another receiver
    // shape whose key filter proves that it lacks `name` reads it too.
    let direct_holder = format!(
        "(block $direct_miss
           local.get $site i32.load offset=8 local.tee $key i32.const 0 i32.le_s br_if $direct_miss
           local.get $key local.get $shape struct.get $PropertyShape $id i32.const 1 i32.add i32.ne
           if
             local.get $shape struct.get $PropertyShape $filter
             {key_bit_name} i64.and i64.const 0 i64.ne br_if $direct_miss
           end
           {direct_slot})"
    );
    let compact_string = compact_string_holder("$string_miss");
    // A shared slot is cheaper than a secondary-cache dispatch when layouts
    // keep the same field position. The null attributes pointer proves data.
    // Warm the primary in place on a cold hint hit: calling a fill helper here
    // would add a GC frame to every hot read.
    let own_hint = |secondary: &str| format!("(block $hint_miss
         local.get $map struct.get $PropertyMap $size
         local.get $site i32.load local.tee $slot i32.le_u br_if $hint_miss
         local.get $shape struct.get $PropertyShape $keys local.get $slot array.get $I32Array
         local.get $name i32.ne br_if $hint_miss
         local.get $shape struct.get $PropertyShape $attributes ref.is_null i32.eqz br_if $hint_miss
         local.get $site i32.load offset=24 i32.const 1 i32.sub i32.const 65535 i32.ge_u
         if
           local.get $site local.get $shape struct.get $PropertyShape $id i32.const 1 i32.add i32.store offset=24
           local.get $site local.get $slot i32.store offset=28
         {secondary}
         end
         local.get $map struct.get $PropertyMap $values local.get $slot array.get $PropertyValuesArray return)");
    // Keep the own-read entry within the existing inlining budget. Prototype
    // checks belong in a typed tail helper, not in every monomorphic caller.
    // Runtimes split too (measured): with the other paths in the entry,
    // their live values took callee-saved registers, which every own hit
    // saved and restored.
    // Whole modules install the paths twice (the runtime's, then their own);
    // the helper is the same in both.
    // `o.length` (LENGTH_READ_AT, LENGTH_SPLIT_AT): Arrays, then strings
    // (an own, nonconfigurable data property of both), then typed arrays
    // (LENGTH_TYPED_READ, LENGTH_TYPED_SPLIT), then the read entry.
    if module.get_function(LENGTH_READ_AT.trim_start_matches('$')).is_none() {
        // Keep LENGTH_READ_AT and LENGTH_SPLIT_AT as small Array/String/
        // StaticString leaves (~15 CLIF ops) so Cranelift inlines and LICM-hoists
        // loop bounds (`k < s.length`, `i < arr.length`), outlining Objects,
        // ArgumentsObjects and TypedArrays into fs_length_object_{read,split}.
        module.add_function(local_length_entry(LENGTH_READ_AT, "$fs_length_object_read", false));
        module.add_function(local_length_entry(LENGTH_SPLIT_AT, "$fs_length_object_split", true));
        let mut obj_read = WatFunction::new("fs_length_object_read");
        obj_read.add_param("$target", &WasmType::Anyref);
        obj_read.add_param("$name", &WasmType::I32);
        obj_read.add_param("$site", &WasmType::I32);
        obj_read.add_result(WasmType::Anyref);
        obj_read.add_local_exact("$object", reference("$Object"));
        obj_read.add_local_exact("$shape", reference("$PropertyShape"));
        obj_read.add_local_exact("$args", reference("$ArgumentsObject"));
        obj_read.add_local_exact("$value", WasmType::Anyref);
        obj_read.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
            "(block $other_object
               (block $object_case (result (ref $Object))
                 local.get $target br_on_cast $object_case anyref (ref $Object)
                 drop
                 (block $args_case (result (ref $ArgumentsObject))
                   local.get $target br_on_cast $args_case anyref (ref $ArgumentsObject)
                   drop br $other_object)
                 local.tee $args struct.get $ArgumentsObject $properties ref.is_null i32.eqz br_if $other_object
                 local.get $args struct.get $ArgumentsObject $values array.len f64.convert_i32_s
                 struct.new $Number return)
               local.tee $object struct.get $Object $value
               local.tee $value ref.is_null
               if
                 local.get $object struct.get $PropertyMap $shape br_on_null $other_object
                 local.tee $shape struct.get $PropertyShape $id i32.const 1 i32.add
                 local.get $site i32.load offset=24 i32.eq
                 if
                   local.get $object struct.get $PropertyMap $values
                   local.get $site i32.load offset=28 array.get $PropertyValuesArray return
                 end
                 local.get $object local.get $shape local.get $name local.get $site
                 return_call $fs_read_compact_miss
               end
               local.get $value ref.test (ref $Uint8ArrayRecord) i32.eqz br_if $other_object
               local.get $target local.get $name local.get $site
               return_call {typed})
             local.get $target local.get $name local.get $site
             return_call $fs_read_named_property_at",
            typed = LENGTH_TYPED_READ,
        ))));
        module.add_function(obj_read);
        module.add_function(length_split_entry("$fs_length_object_split", LENGTH_TYPED_SPLIT));
        module.add_function(length_typed_entry(LENGTH_TYPED_READ, false));
        module.add_function(length_typed_entry(LENGTH_TYPED_SPLIT, true));
    }
    let primary = crate::allocator::flat_body(&method_sites::compact_primary());
    if module.get_function("fs_read_compact_hint_warm").is_none() {
        let mut warm = WatFunction::new("fs_read_compact_hint_warm");
        warm.add_param("$object", &reference("$Object"));
        warm.add_param("$shape_word", &WasmType::I32);
        warm.add_param("$slot", &WasmType::I32);
        warm.add_param("$site", &WasmType::I32);
        warm.add_result(WasmType::Anyref);
        warm.add_instruction(W::Identifier(crate::allocator::flat_body(
            "local.get $site local.get $shape_word local.get $slot call $fs_cache_read_shape
             local.get $object struct.get $PropertyMap $values local.get $slot array.get $PropertyValuesArray",
        )));
        module.add_function(warm);
    }
    if module.get_function("fs_read_compact_miss").is_none() {
        let mut f = WatFunction::new("fs_read_compact_miss");
        f.add_param("$object", &reference("$Object"));
        f.add_param("$shape", &reference("$PropertyShape"));
        f.add_param("$name", &WasmType::I32);
        f.add_param("$site", &WasmType::I32);
        f.add_result(WasmType::Anyref);
        for (name, ty) in [
            ("$target", WasmType::Anyref), ("$map", reference("$PropertyMap")),
            ("$shape_word", WasmType::I32), ("$record_word", WasmType::I32),
            ("$slot", WasmType::I32), ("$hint", WasmType::I32),
            ("$entry", WasmType::I32), ("$key", WasmType::I32),
            ("$holder", reference("$Object")), ("$held_shape", reference("$PropertyShape")),
            ("$held_word", WasmType::I32), ("$property", nullable("$Property")),
            ("$compact_value", WasmType::Anyref),
        ] { f.add_local_exact(name, ty); }
        let holder = holder_slot.replace("br_if $miss", "br_if $holder_miss").replace("br $miss", "br $holder_miss").replace("br_on_null $miss", "br_on_null $holder_miss");
        let other_layout = crate::allocator::flat_body(&format!(
            "local.get $record_word i32.const 0 i32.le_s br_if $miss
             local.get $shape struct.get $PropertyShape $filter {key_bit_name}
             i64.and i64.const 0 i64.ne br_if $miss
             local.get $site i32.load offset=20 i32.const 1 i32.eq br_if $inherited
             local.get $site i32.load16_s offset=26 i32.const 0 i32.gt_s br_if $inherited
             br $miss"
        ));
        let pic = method_sites::probe_compact_pic();
        let neg = crate::allocator::flat_body(&format!(
            "(block $neg_miss
               local.get $record_word i32.const 0 i32.le_s br_if $neg_miss
               local.get $site i32.load offset=20 i32.const 512 i32.sub i32.const 512 i32.ge_u br_if $neg_miss
               local.get $site i32.load offset=16 global.get $fs_watch_epoch i32.ne br_if $neg_miss
               local.get $record_word local.get $shape_word i32.ne
               if
                 local.get $shape struct.get $PropertyShape $filter
                 {key_bit_name} i64.and i64.const 0 i64.ne br_if $neg_miss
               end
               (block $neg_proto (result (ref $Object))
                 local.get $object struct.get $Object $own_prototype
                 br_on_cast $neg_proto anyref (ref $Object) drop br $neg_miss)
               struct.get $PropertyMap $identity i32.const 1610612735 i32.and
               local.get $site i32.load offset=12 i32.const 1073741824 i32.or
               i32.ne br_if $neg_miss
               ref.null any return)"
        ));
        // Without a prototype (null, or JavaScript's null as an i31), a name
        // the receiver lacks is absent, and no site or chain record ever says
        // so: `events.newListener` in each `emitter.on()`, for one.
        let lone = crate::allocator::flat_body(&format!(
            "(block $not_lone
               local.get $object struct.get $Object $value ref.is_null i32.eqz br_if $not_lone
               local.get $name i32.const 0 i32.le_s br_if $not_lone
               local.get $shape struct.get $PropertyShape $filter
               {key_bit_name} i64.and i64.const 0 i64.ne br_if $not_lone
               local.get $object struct.get $Object $own_prototype
               ref.test (ref null i31) i32.eqz br_if $not_lone
               ref.null any return)"
        ));
        // The validated hint can prove a second layout at the same slot.
        // Train it via tail-call so fs_read_compact_miss keeps zero non-tail
        // calls (no stack frame / callee-saved spills) while remaining >50
        // CLIF ops so bottom-up inlining never merges it into fs_read_named_property_at.
        let compact_hint = own_hint(
            "else
               local.get $record_word i32.eqz
               local.get $record_word i32.const -16 i32.eq
               local.get $site i32.load offset=16 i32.eqz i32.and i32.or
               if
                 local.get $object local.get $shape_word local.get $slot local.get $site
                 return_call $fs_read_compact_hint_warm
               end",
        );
        let inherited_primary = crate::allocator::flat_body(&method_sites::compact_watched_primary(
            "local.get $shape_word", None, method_sites::PRIMARY_STALE));
        f.add_instruction(W::Identifier(format!("
local.get $shape struct.get $PropertyShape $id i32.const 1 i32.add local.set $shape_word
local.get $site i32.load offset=8 local.set $record_word
{pic}
{lone}
{neg}
local.get $object local.set $target
local.get $object local.set $map
(block $miss
  (block $inherited
    local.get $record_word local.get $shape_word i32.eq
    if
      local.get $site i32.load offset=20 i32.const 512 i32.ge_s br_if $miss
      br $inherited
    end
    {compact_hint}
    local.get $site i32.load offset=24 i32.const 0 local.get $shape_word i32.sub i32.eq
    if
      local.get $shape struct.get $PropertyShape $attributes ref.is_null
      if
        local.get $object struct.get $PropertyMap $values
        local.get $site i32.load offset=28 array.get $PropertyValuesArray return
      end
      local.get $object struct.get $PropertyMap $values
      local.get $site i32.load offset=28 array.get $PropertyValuesArray
      local.tee $compact_value
      (block $own_acc (param anyref) (result (ref $AccessorMethod))
        br_on_cast $own_acc anyref (ref $AccessorMethod)
        return)
      struct.get $AccessorMethod $get
      (block $own_get (param (ref null $Function)) (result (ref $Function))
        br_on_non_null $own_get
        ref.null any return)
      local.get $object {call_getter}
    end
    {other_layout})
  {inherited_primary}
  (block $direct_miss {direct_slot})
  (block $holder_miss {holder}))
local.get $object local.get $shape local.get $name local.get $site return_call $fs_read_compact_property_miss")));
        module.add_function(f);
    }
    // A method site's plain compact receiver of a shape its cell did not
    // record first tries the chain cache's record for that shape
    // (fs_read_chain_direct: a polymorphic site, `this.task.run()` in
    // richards), without the general miss's frame and own-slot search;
    // anything else takes the general miss.
    if module.get_function("fs_read_method_other_shape").is_none() {
        let mut f = WatFunction::new("fs_read_method_other_shape");
        f.add_param("$object", &reference("$Object"));
        f.add_param("$name", &WasmType::I32);
        f.add_param("$site", &WasmType::I32);
        f.add_result(WasmType::Anyref);
        f.add_local_exact("$found", WasmType::Anyref);
        f.add_instruction(W::Identifier(crate::allocator::flat_body(
            "(block $miss
               (block $hit (result anyref)
                 local.get $object
                 local.get $object struct.get $PropertyMap $shape br_on_null $miss
                 struct.get $PropertyShape $id i32.const 1 i32.add
                 local.get $name local.get $site
                 call $fs_read_chain_direct local.tee $found
                 br_on_cast_fail $hit anyref (ref $Number)
                 global.get $fs_inherited_miss ref.eq br_if $miss
                 local.get $found)
               return)
             local.get $object local.get $name local.get $site
             return_call $fs_read_named_property_miss",
        )));
        module.add_function(f);
    }
    // Site stores receive JavaScript values. AccessorMethod is an internal
    // descriptor payload, installed through set_property/propertymap_set;
    // it cannot escape an ordinary JS read. Test it in the generic runtime
    // stores, rather than on every lowered assignment and constructor field.
    // The whole-program own reader and its typed shape continuation fit
    // the existing Cranelift inlining budgets. Its untyped miss can also
    // consume the shared runtime's packed record for a built-in receiver.
    if module.get_function("fs_whole_read_miss").is_none() {
        module.add_function(method_sites::whole_miss());
    }
    let read_miss = "$fs_whole_read_miss";
    let read_object = if inline_own {
        receiver.split_once("local.get $object local.tee $map").unwrap().0.to_string()
    } else {
        receiver.split_once("local.get $object local.tee $map").unwrap().0
            .replace("drop br $miss)", "drop
               global.get $fs_lookup_cache_enabled i32.eqz br_if $miss
               local.get $name i32.const 0 i32.le_s br_if $miss
               (block $function_case (result (ref $Function))
                 local.get $target
                 br_on_cast $function_case anyref (ref $Function)
                 drop br $miss)
               local.get $name local.get $site
               return_call $fs_read_function_at)")
    };
    // Keep `fs_read_named_property_at` a 1-cast (~20 CLIF op) leaf so Cranelift
    // inlines own-slot hits into every caller (including large SSR functions),
    // while `fs_read_compact_miss` handles PIC and monomorphic/polymorphic
    // watched negative absence framelessly.
    let read_own = "(block $other
           local.get $shape struct.get $PropertyShape $id i32.const 1 i32.add
           local.get $site i32.load offset=24 i32.ne br_if $other
           local.get $object struct.get $PropertyMap $values local.get $site i32.load offset=28
           array.get $PropertyValuesArray return)
         local.get $object local.get $shape local.get $name local.get $site return_call $fs_read_compact_miss";
    // Keep dictionary validation inside the standalone entry. In a whole
    // module it belongs out of line to leave the compact leaf inlinable.
    let read_compact = if inline_own {
        format!("(block $dictionary
                   local.get $object struct.get $PropertyMap $shape br_on_null $dictionary local.set $shape
                   {read_own})
                 local.get $object local.get $object local.get $name local.get $site return_call $fs_read_dictionary_at")
    } else {
        format!("{dictionary} {read_own}")
    };
    let read_entry = format!(
        "(block $miss {read_object} {read_compact})
         local.get $target local.get $name local.get $site return_call {read_miss}"
    );
    let primary = primary.as_str();
    let store_slot = compact_store_slot("$site", "$shape", "$shape_word", "$primary", "$packed", "$add");
    let functions = [
        (
            "fs_read_named_property_at",
            false,
            read_entry
        ),
        (
            "set_property_value_at",
            true,
            format!(
                "(block $miss
                   {receiver}
                   (block $add
                     {store_slot} local.set $slot
                     local.get $map struct.get $PropertyMap $values local.get $slot
                     local.get $value array.set $PropertyValuesArray return)
                   (block $miss {add_after_shape})
                   {general_add}
                   local.get $object local.get $shape local.get $name local.get $value local.get $site
                   return_call $fs_set_compact_miss
                 )
                 local.get $target local.get $name local.get $value local.get $site
                 return_call $set_property_value_miss",
                add_after_shape = add_exact.replacen(
                    "local.get $shape struct.get $PropertyShape $id i32.const 1 i32.add",
                    "local.get $shape_word", 1,
                ),
            )
        ),
        (
            // A method is usually its receiver's direct prototype's (a
            // class instance's): the cell's depth-1 record first.
            "fs_read_method_at",
            false,
            format!(
                "(block $miss
                   (block $object_case (result (ref $Object))
                     local.get $target
                     br_on_cast $object_case anyref (ref $Object)
                     drop
                     ;; Strings, Functions, Arrays and other primitives:
                     ;; fs_read_method_nonobject, out of this body.
                     local.get $target local.get $name local.get $site
                     return_call $fs_read_method_nonobject)
                   ;; A Map, Set, Date or Error has ordinary named
                   ;; properties (fs_plain_object_value), so the cell's
                   ;; records apply to it as to a plain Object. Only
                   ;; compact ones: a slot object with an entries map (a
                   ;; RegExp, whose lastIndex makes one) takes the miss
                   ;; without the extra test.
                   local.tee $object struct.get $Object $value ref.is_null i32.eqz
                   if
                     local.get $object struct.get $PropertyMap $shape ref.is_null br_if $miss
                     local.get $object struct.get $Object $value call $fs_plain_object_value
                     i32.eqz br_if $miss
                   end
                   {dictionary}
                   {primary}
                   {direct_holder}
                   (block $inherited
                     {}
                   )
                   ;; A recorded receiver shape lacks the name, so the
                   ;; holder cache needs no own-hint test first.
                   (block $other_shape
                     {}
                   )
                   local.get $object local.get $name local.get $site
                   return_call $fs_read_method_hint_at
                 )
                 local.get $target local.get $name local.get $site
                 return_call $fs_read_named_property_miss",
                own("local.get $map struct.get $PropertyMap $values local.get $slot
                     array.get $PropertyValuesArray return").replace("br_if $miss", "br_if $inherited"),
                // A shape the cell did not record: fs_read_method_other_shape.
                inherited.replacen("i32.ne br_if $miss", "i32.ne br_if $other_shape", 1)
            ),
        ),
    ];
    // fs_read_method_at for a receiver shape its cell did not record: the
    // own slot hint, then fs_read_method_other_shape. Out of the body so
    // that the hit paths keep fewer live values.
    if module.get_function_mut("fs_read_method_hint_at").is_none() {
        let mut function = WatFunction::new("fs_read_method_hint_at");
        function.add_param("$object", &reference("$Object"));
        function.add_param("$name", &WasmType::I32);
        function.add_param("$site", &WasmType::I32);
        function.add_result(WasmType::Anyref);
        function.add_local_exact("$map", reference("$PropertyMap"));
        function.add_local_exact("$shape", reference("$PropertyShape"));
        function.add_local_exact("$slot", WasmType::I32);
        let own_hint = own_hint("");
        function.add_instruction(W::Identifier(format!(
            "(block $other
               local.get $object local.tee $map struct.get $PropertyMap $shape
               br_on_null $other local.set $shape
               {own_hint})
             local.get $object local.get $name local.get $site
             return_call $fs_read_method_other_shape"
        )));
        module.add_function(function);
    }
    // fs_read_method_at's non-Object receivers, out of its body so that its
    // Object paths keep fewer live values.
    if module.get_function_mut("fs_read_method_nonobject").is_none() {
        let mut function = WatFunction::new("fs_read_method_nonobject");
        function.add_param("$target", &WasmType::Anyref);
        function.add_param("$name", &WasmType::I32);
        function.add_param("$site", &WasmType::I32);
        function.add_result(WasmType::Anyref);
        for (local, ty) in [
            ("$held", reference("$PropertyMap")),
            ("$shape", reference("$PropertyShape")),
            ("$hint", WasmType::I32),
            ("$property", nullable("$Property")),
            ("$compact_value", WasmType::Anyref),
            ("$array", nullable("$Array")),
        ] {
            function.add_local_exact(local, ty);
        }
        function.add_instruction(W::Identifier(format!(
            "                     ;; The cell's -2 mark (fs_read_primitive_holder_fill)
                     ;; proves this name is neither length nor an index: an
                     ;; Array without own named properties reads its direct
                     ;; prototype's live entry at the hint, as
                     ;; fs_read_primitive_holder_at does, in this body.
                     (block $array_miss
                       local.get $site i32.load offset=8 i32.const -2 i32.ne br_if $array_miss
                       (block $array_case (result (ref $Array))
                         local.get $target
                         br_on_cast $array_case anyref (ref $Array)
                         drop br $array_miss)
                       local.tee $array struct.get $Array $properties ref.is_null i32.eqz br_if $array_miss
                       (block $array_holder (result (ref $Object))
                         local.get $array struct.get $Array $own_prototype
                         br_on_cast $array_holder anyref (ref $Object)
                         drop br $array_miss)
                       local.tee $held struct.get $PropertyMap $value
                       ref.test (ref $ProxyRecord) br_if $array_miss
                       {compact_array}
                       local.get $held struct.get $PropertyMap $size
                       local.get $site i32.load offset=4 local.tee $hint i32.le_u br_if $array_miss
                       local.get $held struct.get $PropertyMap $entries local.get $hint
                       array.get $PropertyEntriesArray br_on_null $array_miss local.tee $property
                       struct.get $Property $key local.get $name i32.ne br_if $array_miss
                       local.get $property struct.get $Property $flags i32.const 24 i32.and br_if $array_miss
                       local.get $property struct.get $Property $value return)
                     ;; Functions (`f.apply`, `X.prototype`, class statics)
                     ;; before the string mark test.
                     (block $not_function
                       (block $function_first (result (ref $Function))
                         local.get $target
                         br_on_cast $function_first anyref (ref $Function)
                         drop br $not_function)
                       local.get $name local.get $site
                       return_call $fs_read_function_at)
                     ;; The cell's -3 mark proves this name is neither
                     ;; length nor an index: a primitive string has no own
                     ;; property to shadow its direct prototype's entry.
                     ;; Read the live entry, so replacements, deletion,
                     ;; descriptors and realm switches need no invalidation.
                     (block $string_miss
                       local.get $site i32.load offset=8 i32.const -3 i32.ne br_if $string_miss
                       local.get $target ref.test (ref $String)
                       local.get $target ref.test (ref $StaticString) i32.or i32.eqz br_if $string_miss
                       (block $string_holder (result (ref $Object))
                         global.get $global_string_prototype
                         br_on_cast $string_holder anyref (ref $Object)
                         drop br $string_miss)
                       local.tee $held struct.get $PropertyMap $value
                       ref.test (ref $ProxyRecord) br_if $string_miss
                       ;; String.prototype is normally a dictionary. Compact
                       ;; maps retain the general holder path.
                       {compact_string}
                       local.get $held struct.get $PropertyMap $size
                       local.get $site i32.load offset=4 local.tee $hint i32.le_u br_if $string_miss
                       local.get $held struct.get $PropertyMap $entries local.get $hint
                       array.get $PropertyEntriesArray br_on_null $string_miss local.tee $property
                       struct.get $Property $key local.get $name i32.ne br_if $string_miss
                       local.get $property struct.get $Property $flags i32.const 24 i32.and br_if $string_miss
                       local.get $property struct.get $Property $value return)
                     ;; Arrays and other primitives.
                     local.get $target local.get $name local.get $site
                     return_call $fs_read_primitive_holder_at",
            compact_string = compact_string_holder("$string_miss"),
            compact_array = compact_string_holder("$array_miss").replace("$string_dictionary", "$array_dictionary"),
        )));
        module.add_function(function);
    }
    // The add path after a unit's own receiver test (`local_store_entry`):
    // the recorded shape's add, then the shared-record add for a receiver
    // whose key filter proves that it lacks `name`.
    let add_function = |name: &str, body: &str, fallback: &str| {
        let mut function = WatFunction::new(name);
        function.add_param("$object", &reference("$Object"));
        function.add_param("$shape", &reference("$PropertyShape"));
        function.add_param("$name", &WasmType::I32);
        function.add_param("$value", &WasmType::Anyref);
        function.add_param("$site", &WasmType::I32);
        for (local, ty) in [
            ("$map", reference("$PropertyMap")),
            ("$slot", WasmType::I32),
            ("$hint", WasmType::I32),
            ("$next", reference("$PropertyShape")),
            ("$values", reference("$PropertyValuesArray")),
            ("$grown", reference("$PropertyValuesArray")),
            ("$walk", nullable("$PropertyShape")),
            ("$hints", reference("$PropertyShapes")),
        ] {
            function.add_local_exact(local, ty);
        }
        function.add_instruction(W::Identifier(format!(
            "local.get $object local.set $map
             (block $miss {body})
             {fallback}
             local.get $object local.get $shape local.get $name local.get $value local.get $site
             return_call $fs_set_compact_miss"
        )));
        function
    };
    if module.get_function("fs_set_property_add_general").is_none() {
        module.add_function(add_function("fs_set_property_add_general", &add, ""));
    }
    if let Some(stub) = module.get_function_mut("fs_set_property_add_at") {
        let function = add_function("fs_set_property_add_at", &add_exact, &general_add);
        ensure!(stub.params.len() == function.params.len(), "add site signature changed");
        stub.replace(function);
    }
    // Both reader forms call these helpers. Whole-only custom targets can
    // reach this pass without the earlier JavaScript runtime installation.
    method_sites::install_helpers(module);
    for (name, store, body) in functions {
        let mut function = WatFunction::new(name);
        function.add_param("$target", &WasmType::Anyref);
        function.add_param("$name", &WasmType::I32);
        if store {
            function.add_param("$value", &WasmType::Anyref);
        } else {
            function.add_result(WasmType::Anyref);
        }
        function.add_param("$site", &WasmType::I32);
        if store {
            function.add_local_exact("$primary", WasmType::I32);
            function.add_local_exact("$packed", WasmType::I32);
        }
        for (local, ty) in [
            ("$object", reference("$Object")),
            ("$map", reference("$PropertyMap")),
            ("$shape", reference("$PropertyShape")),
            ("$slot", WasmType::I32),
            ("$shape_word", WasmType::I32),
            ("$compact_value", WasmType::Anyref),
            ("$row", WasmType::I32),
            ("$entry", WasmType::I32),
            ("$key", WasmType::I32),
            ("$holder", reference("$Object")),
            ("$held", reference("$PropertyMap")),
            ("$held_shape", reference("$PropertyShape")),
            ("$held_word", WasmType::I32),
            ("$hint", WasmType::I32),
            ("$property", nullable("$Property")),
            ("$next", reference("$PropertyShape")),
            ("$values", reference("$PropertyValuesArray")),
            ("$grown", reference("$PropertyValuesArray")),
            ("$walk", nullable("$PropertyShape")),
            ("$hints", reference("$PropertyShapes")),
        ] {
            function.add_local_exact(local, ty);
        }
        function.add_instruction(W::Identifier(body));
        if name == "fs_read_method_at" {
            let mut general = function;
            general.name = "fs_read_method_general".into();
            if let Some(existing) = module.get_function_mut("fs_read_method_general") {
                existing.replace(general);
            } else {
                module.add_function(general);
            }
            if inline_own && module.get_function("fs_read_other_method_site").is_none() {
                module.add_function(method_sites::unit_array_method_entry(
                    "fs_read_other_method_site",
                    "$fs_read_method_nonobject",
                ));
            }
            // Whole programs inline `unit_method_entry` into JavaScript callers.
            // A separate runtime's callers cannot, so its one copy serves the
            // other receivers in a single frame via `runtime_method_entry`.
            let entry = if inline_own {
                method_sites::unit_method_entry
            } else {
                method_sites::runtime_method_entry
            };
            let fast = entry("fs_read_method_at", "$fs_read_method_general");
            let stub = module.get_function_mut(name).context("property site stub")?;
            ensure!(stub.params.len() == fast.params.len(), "property site signature changed");
            stub.replace(fast);
        } else {
            let stub = module.get_function_mut(name).context("property site stub")?;
            ensure!(stub.params.len() == function.params.len(), "property site signature changed");
            stub.replace(function);
        }
    }
    if inline_own {
        if let Some(stub) = module.get_function_mut("fs_native_string_method_at") {
            stub.replace(string_method_named("fs_native_string_method_at"));
        }
        let array_methods = method_name_set(module, ARRAY_METHOD_NAMES);
        if !array_methods.is_empty() {
            fn rewrite_whole_array_methods(list: &mut [W], array_names: &std::collections::BTreeSet<i32>) {
                for idx in 0..list.len() {
                    let prev_name = idx.checked_sub(2).and_then(|at| list.get(at)).and_then(W::data_identity);
                    match &mut list[idx] {
                        W::Call(callee)
                            if (callee == "$fs_read_method_at" || callee == "$fs_local_string_method_at")
                                && prev_name.is_some_and(|n| array_names.contains(&n)) =>
                        {
                            list[idx] = W::call("$fs_read_other_method_site");
                        }
                        instruction => crate::late_cleanup::for_each_list(instruction, |nested| {
                            rewrite_whole_array_methods(nested, array_names);
                        }),
                    }
                }
            }
            for f in module.functions_mut() {
                if !f.name.starts_with("fs_read_") && f.name != "fs_local_string_method_at" && f.name != "fs_native_string_method_at" {
                    rewrite_whole_array_methods(&mut f.body.borrow_mut(), &array_methods);
                }
            }
        }
    }
    install_compact_runtime_paths(module)
}

/// Runtime paths behind computed reads and compact stores, replaced after
/// the site entries.
fn install_compact_runtime_paths(module: &mut WatModule) -> Result<()> {
    use tarnik_ast::{Nullable, WatFunction};
    let reference = |name: &str| WasmType::Ref(name.into(), Nullable::False);
    let nullable = |name: &str| WasmType::Ref(name.into(), Nullable::True);
    let key_bit = method_sites::inline_key_bit("$key");
    let key_bit_offset = method_sites::inline_key_bit("$key_offset");
    // fs_compact_store (literals, constructors, computed stores): when the
    // recent transition is not by `key`, a clear filter bit proves the key
    // absent without fs_compact_slot, and the transition table's first two
    // probes run here before fs_property_transition's general search.
    if let Some(stub) = module.get_function_mut("fs_compact_store") {
        let mut f = WatFunction::new("fs_compact_store");
        f.add_param("$map", &reference("$PropertyMap"));
        f.add_param("$key", &WasmType::I32);
        f.add_param("$value", &WasmType::Anyref);
        f.add_result(WasmType::I32);
        for (local, ty) in [
            ("$shape", reference("$PropertyShape")),
            ("$next", reference("$PropertyShape")),
            ("$walk", nullable("$PropertyShape")),
            ("$hints", reference("$PropertyShapes")),
            ("$values", reference("$PropertyValuesArray")),
            ("$grown", reference("$PropertyValuesArray")),
            ("$size", WasmType::I32),
            ("$slot", WasmType::I32),
            ("$mask", WasmType::I32),
        ] {
            f.add_local_exact(local, ty);
        }
        f.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
            "(block $fail
               local.get $key i32.const 0 i32.le_s br_if $fail
               local.get $map struct.get $PropertyMap $shape br_on_null $fail local.set $shape
               local.get $value ref.test (ref $AccessorMethod) br_if $fail
               (block $append (result (ref $PropertyShape))
                 (block $trans_miss
                   local.get $shape struct.get $PropertyShape $transition local.tee $walk br_on_null $trans_miss
                   struct.get $PropertyShape $key local.get $key i32.ne br_if $trans_miss
                   local.get $walk struct.get $PropertyShape $count i32.const 7 i32.shr_s i32.const 7 i32.ne br_if $trans_miss
                   local.get $walk ref.as_non_null br $append)
                 (block $absent
                   local.get $shape struct.get $PropertyShape $filter
                   {key_bit} i64.and i64.eqz br_if $absent
                   local.get $map local.get $key call $fs_compact_slot local.tee $slot
                   i32.const 0 i32.lt_s br_if $absent
                   local.get $shape struct.get $PropertyShape $attributes ref.is_null i32.eqz
                   if
                     local.get $map local.get $key local.get $value i32.const 7
                     return_call $fs_compact_define
                   end
                   local.get $map struct.get $PropertyMap $values local.get $slot local.get $value
                   array.set $PropertyValuesArray
                   i32.const 1 return)
                 (block $probe_miss
                   global.get $fs_property_shape_hints local.tee $hints array.len local.tee $mask i32.eqz br_if $probe_miss
                   local.get $mask i32.const 1 i32.sub local.set $mask
                   local.get $key local.get $key i32.const 10 i32.shr_s i32.xor
                   local.get $shape struct.get $PropertyShape $id i32.const 131 i32.mul i32.xor
                   local.get $mask i32.and local.set $slot
                   (block $probe2
                     local.get $hints local.get $slot array.get $PropertyShapes local.tee $walk br_on_null $probe_miss
                     struct.get $PropertyShape $key local.get $key i32.ne br_if $probe2
                     local.get $walk struct.get $PropertyShape $parent local.get $shape ref.eq i32.eqz br_if $probe2
                     local.get $walk struct.get $PropertyShape $count i32.const 7 i32.shr_s i32.const 7 i32.ne br_if $probe2
                     local.get $shape local.get $walk struct.set $PropertyShape $transition
                     local.get $walk ref.as_non_null br $append)
                   local.get $hints local.get $slot i32.const 1 i32.add local.get $mask i32.and
                   array.get $PropertyShapes local.tee $walk br_on_null $probe_miss
                   struct.get $PropertyShape $key local.get $key i32.ne br_if $probe_miss
                   local.get $walk struct.get $PropertyShape $parent local.get $shape ref.eq i32.eqz br_if $probe_miss
                   local.get $walk struct.get $PropertyShape $count i32.const 7 i32.shr_s i32.const 7 i32.ne br_if $probe_miss
                   local.get $shape local.get $walk struct.set $PropertyShape $transition
                   local.get $walk ref.as_non_null br $append)
                 local.get $shape local.get $key call $fs_property_transition br_on_null $fail)
               local.set $next
               local.get $map struct.get $PropertyMap $values local.tee $values array.len
               local.get $map struct.get $PropertyMap $size local.tee $size
               i32.le_u
               if
                 local.get $values array.len local.tee $slot i32.eqz
                 if
                   i32.const 4 local.set $slot
                 else
                   local.get $slot i32.const 1 i32.shl local.tee $slot i32.const 8 i32.eq
                   if
                     i32.const 6 local.set $slot
                   else
                     local.get $slot i32.const 64 i32.gt_u
                     if i32.const 64 local.set $slot end
                   end
                 end
                 local.get $slot array.new_default $PropertyValuesArray local.set $grown
                 local.get $size
                 if
                   local.get $grown i32.const 0 local.get $values i32.const 0 local.get $size
                   array.copy $PropertyValuesArray $PropertyValuesArray
                 end
                 local.get $map local.get $grown struct.set $PropertyMap $values
                 local.get $grown local.set $values
               end
               local.get $values local.get $size local.get $value array.set $PropertyValuesArray
               local.get $map local.get $next struct.set $PropertyMap $shape
               local.get $map local.get $size i32.const 1 i32.add struct.set $PropertyMap $size
               local.get $map struct.get $PropertyMap $identity i32.const 1073741824 i32.and
               if call $fs_watch_bump end
               i32.const 1 return)
             i32.const 0"
        ))));
        ensure!(stub.params.len() == f.params.len(), "fs_compact_store signature changed");
        stub.replace(f);
    }

    // fs_get_property_or_array_value_general (`o[k]` with a string key) for a
    // plain Object: its own data slot through the key filter, then the
    // inherited lookup; other receivers and keys take the original, kept as
    // fs_get_property_or_array_value_slow.
    // An absent name (a sparse table, an optional field) leaves on the shape's
    // filter, already loaded here, before the slot hint and key array loads.
    if module.get_function("fs_get_property_or_array_value_slow").is_none()
        && let Some(orig) = module.get_function("fs_get_property_or_array_value_general").cloned()
    {
        let mut slow = orig;
        slow.name = "fs_get_property_or_array_value_slow".into();
        module.add_function(slow);
        let mut f = WatFunction::new("fs_get_property_or_array_value_general");
        f.add_param("$target", &WasmType::Anyref);
        f.add_param("$prop_name", &WasmType::Anyref);
        f.add_result(WasmType::Anyref);
        for (local, ty) in [
            ("$object", reference("$Object")),
            ("$shape", reference("$PropertyShape")),
            ("$prop", nullable("$Property")),
            ("$parent", WasmType::Anyref),
            ("$key_offset", WasmType::I32),
            ("$slot", WasmType::I32),
        ] {
            f.add_local_exact(local, ty);
        }
        f.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
            "(block $slow
               (block $obj (result (ref $Object))
                 local.get $target br_on_cast $obj anyref (ref $Object)
                 drop br $slow)
               local.tee $object struct.get $Object $value ref.is_null i32.eqz br_if $slow
               (block $resolved (result i32)
                 (block $not_static
                   (block $static_key (result (ref $StaticString))
                     local.get $prop_name br_on_cast $static_key anyref (ref $StaticString)
                     drop br $not_static)
                   call $get_data_offset_static_str br $resolved)
                 (block $str_key (result (ref $String))
                   local.get $prop_name br_on_cast $str_key anyref (ref $String)
                   drop br $slow)
                 local.get $object struct.get $PropertyMap $shape ref.is_null
                 local.get $object struct.get $PropertyMap $interner ref.is_null i32.eqz i32.and
                 if
                   local.get $object local.get $prop_name ref.cast (ref $String)
                   call $fs_own_string_entry local.tee $prop
                   ref.is_null i32.eqz
                   if
                     local.get $prop local.get $target return_call $get_value_of_property
                   end
                 end
                 call $get_data_offset_str)
               local.tee $key_offset i32.const 0 i32.gt_s
               if
                 (block $dict
                   local.get $object struct.get $PropertyMap $shape br_on_null $dict local.set $shape
                   local.get $shape struct.get $PropertyShape $filter
                   {key_bit_offset} i64.and i64.const 0 i64.ne
                   if
                     global.get $fs_lookup_cache_enabled
                     if
                       global.get $fs_property_slots_offset
                       local.get $key_offset local.get $key_offset i32.const 12 i32.shr_s i32.xor
                       local.get $shape struct.get $PropertyShape $id i32.const 131 i32.mul i32.xor
                       i32.const 4095 i32.and i32.const 2 i32.shl i32.add
                       i32.load local.tee $slot
                       local.get $object struct.get $PropertyMap $size i32.lt_u
                       if
                         local.get $shape struct.get $PropertyShape $keys local.get $slot array.get $I32Array
                         local.get $key_offset i32.eq
                         if
                           local.get $shape struct.get $PropertyShape $attributes ref.is_null
                           if
                             local.get $object struct.get $PropertyMap $values local.get $slot array.get $PropertyValuesArray return
                           end
                           local.get $object local.get $slot local.get $target return_call $fs_compact_value
                         end
                       end
                     end
                     local.get $shape local.get $object struct.get $PropertyMap $size
                     local.get $key_offset call $fs_compact_slot_search local.tee $slot
                     i32.const 0 i32.ge_s
                     if
                       local.get $shape struct.get $PropertyShape $attributes ref.is_null
                       if
                         local.get $object struct.get $PropertyMap $values local.get $slot array.get $PropertyValuesArray return
                       end
                       local.get $object local.get $slot local.get $target return_call $fs_compact_value
                     end
                   end
                   local.get $object struct.get $Object $own_prototype local.tee $parent
                   local.get $key_offset call $fs_chain_lacks
                   if ref.null any return end
                   local.get $target local.get $key_offset local.get $parent i32.const 0
                   return_call $fs_get_property_value_walk)
                 local.get $object local.get $key_offset call $propertymap_get local.tee $prop
                 ref.is_null i32.eqz
                 if
                   local.get $prop local.get $target return_call $get_value_of_property
                 end
                 local.get $object struct.get $Object $own_prototype local.tee $parent
                 local.get $key_offset call $fs_chain_lacks
                 if ref.null any return end
                 local.get $target local.get $key_offset local.get $parent i32.const 0
                 return_call $fs_get_property_value_walk
               end
               local.get $object struct.get $PropertyMap $shape ref.is_null i32.eqz
               if
                 local.get $object struct.get $Object $own_prototype call $fs_chain_has_no_interners
                 if ref.null any return end
               end )
             local.get $target local.get $prop_name
             return_call $fs_get_property_or_array_value_slow"
        ))));
        let stub = module.get_function_mut("fs_get_property_or_array_value_general").unwrap();
        ensure!(stub.params.len() == f.params.len(), "fs_get_property_or_array_value_general signature changed");
        stub.replace(f);
    }

    // Fast path for `obj[key] = value` when `obj` is a plain compact Object
    // and `key` is a StaticString (e.g. Preact's `e[c] = G`, `a[u] = [r]`,
    // `r[a] = true`). Probes the direct-mapped compact slot cache inline and
    // appends via `fs_append_enumerated` when the shape filter proves absence.
    // A Symbol key goes straight to its own store: the general body's frame
    // saves registers for paths that a Symbol never takes. Only an Object
    // receiver tests for one: array element stores leave before that.
    guard_runtime_path(
        module,
        "set_property_or_array_value",
        &["$target", "$prop_name", "$value"],
        &[
            ("$object", reference("$Object")),
            ("$shape", reference("$PropertyShape")),
            ("$key_offset", WasmType::I32),
            ("$slot", WasmType::I32),
            ("$symbol_key", reference("$Symbol")),
        ],
        &format!(
            "(block $general (block $other
               (block $obj (result (ref $Object))
                 local.get $target br_on_cast $obj anyref (ref $Object) drop br $general)
               local.tee $object struct.get $Object $value ref.is_null i32.eqz br_if $other
               local.get $object struct.get $PropertyMap $shape br_on_null $other local.set $shape
               local.get $shape struct.get $PropertyShape $attributes ref.is_null i32.eqz br_if $other
               (block $static_key (result (ref $StaticString))
                 local.get $prop_name br_on_cast $static_key anyref (ref $StaticString) drop br $other)
               call $get_data_offset_static_str local.tee $key_offset i32.const 0 i32.le_s br_if $other
               local.get $value ref.test (ref $AccessorMethod) br_if $other
               global.get $fs_lookup_cache_enabled
               if
                 global.get $fs_property_slots_offset
                 local.get $key_offset local.get $key_offset i32.const 12 i32.shr_s i32.xor
                 local.get $shape struct.get $PropertyShape $id i32.const 131 i32.mul i32.xor
                 i32.const 4095 i32.and i32.const 2 i32.shl i32.add
                 i32.load local.tee $slot
                 local.get $object struct.get $PropertyMap $size i32.lt_u
                 if
                   local.get $shape struct.get $PropertyShape $keys local.get $slot array.get $I32Array
                   local.get $key_offset i32.eq
                   if
                     local.get $object struct.get $PropertyMap $values local.get $slot local.get $value
                     array.set $PropertyValuesArray return
                   end
                 end
               end
               local.get $shape struct.get $PropertyShape $filter
               {key_bit_offset} i64.and i64.eqz
               if
                 local.get $object local.get $shape local.get $key_offset local.get $value
                 call $fs_append_enumerated if return end
               end )
             (block $symbol (result (ref $Symbol))
               local.get $prop_name br_on_cast $symbol anyref (ref $Symbol) drop br $general)
             local.set $symbol_key
             local.get $target local.get $symbol_key local.get $value
             return_call $set_property_value_sym)"
        ),
    )?;

    install_miss_paths(module)
}

/// Keep `name`'s original body as `{name}_general` and give `name` the
/// guarded fast path `body`, whose fallback tail-calls the original with the
/// same arguments. Idempotent: whole modules install the site paths twice.
pub(crate) fn guard_runtime_path(module: &mut WatModule, name: &str, params: &[&str], locals: &[(&str, WasmType)], body: &str) -> Result<()> {
    let general = format!("{name}_general");
    if module.get_function(&general).is_some() {
        return Ok(());
    }
    let Some(original) = module.get_function(name).cloned() else { return Ok(()) };
    ensure!(original.params.len() == params.len(), "{name} signature changed");
    let mut function = tarnik_ast::WatFunction::new(name);
    for (param, (_, ty)) in params.iter().zip(&original.params) {
        function.add_param(*param, ty);
    }
    for result in &original.results {
        function.add_result(result.clone());
    }
    for (local, ty) in locals {
        function.add_local_exact(*local, ty.clone());
    }
    let arguments: String = params.iter().map(|param| format!("local.get {param} ")).collect();
    function.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
        "{body}\n{arguments}return_call ${general}"
    ))));
    let mut renamed = original;
    renamed.name = general.into();
    module.add_function(renamed);
    module.get_function_mut(name).context("guarded runtime path")?.replace(function);
    Ok(())
}

/// Negative and slot-object fast paths in front of the general named-read
/// misses. Each proves its result from the live receiver and prototype
/// maps (no cached absence), so no invalidation is needed.
fn install_miss_paths(module: &mut WatModule) -> Result<()> {
    use tarnik_ast::Nullable;
    let reference = |name: &str| WasmType::Ref(name.into(), Nullable::False);
    let nullable = |name: &str| WasmType::Ref(name.into(), Nullable::True);
    let name_offset = |name: &str| module.data_offset_of(&name.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>())
        .and_then(|offset| i32::try_from(offset).ok());
    let lazy: Option<Vec<i32>> = ["name", "length", "prototype", "caller", "arguments"].iter().map(|name| name_offset(name)).collect();
    let length = name_offset("length");
    // `value.peek` on an Array (preact-render-to-string's signal test, at a
    // site that also sees plain objects): a name that is neither `length`
    // nor an index, on an Array without own named properties, whose chain
    // provably lacks it (fs_chain_lacks: a watched, epoch-checked proof) is
    // undefined. The cell is neither read nor written, so a site shared with
    // other receiver kinds does not refill fs_read_primitive_holder_fill on
    // each alternation. A cell marked -2 holds the Array holder record.
    let array_lacks = length.map_or(String::new(), |length| format!(
        "(block $not_array
          (block $array_case (result (ref $Array))
            local.get $target br_on_cast $array_case anyref (ref $Array) drop br $not_array)
          local.tee $array struct.get $Array $properties ref.is_null i32.eqz br_if $general
          local.get $name i32.const {length} i32.eq br_if $general
          local.get $site i32.load offset=8 i32.const -2 i32.eq br_if $general
          local.get $name i32.load16_u i32.const 48 i32.sub i32.const 10 i32.lt_u br_if $general
          local.get $array struct.get $Array $own_prototype local.get $name call $fs_chain_lacks i32.eqz br_if $general
          ref.null any return)"));
    // `re.test(s)`: a RegExp keeps its own `lastIndex` in an entries map, so
    // every method read missed through the dictionary, own-entry and
    // inherited-record helpers. The map's key filter proves the receiver
    // lacks the name; the direct prototype's own data property at the cell's
    // holder hint (validated by key and flags) is then the [[Get]] result.
    // A clear bit of a nonnegative (untagged) filter is the same proof that
    // fs_dictionary_index makes first, without its two calls.
    let dictionary_lacks = |map: &str, found: &str| format!(
        "(block $own_absent
          local.get {map} struct.get $PropertyMap $key_filter local.tee $hint i32.const 0 i32.ge_s
          if local.get $hint local.get $name call $fs_map_key_bit i32.and i32.eqz br_if $own_absent end
          local.get {map} local.get $name call $fs_dictionary_index i32.const 0 i32.ge_s br_if {found})");
    let has_anyref_array = module.get_type_by_name("$AnyrefArray").is_some()
        && module.get_function("fs_read_compact_miss").is_some();
    let compact_slot_redirect = if has_anyref_array {
        "local.set $object
        (block $dict_regexp
          local.get $object struct.get $PropertyMap $shape br_on_null $dict_regexp local.set $shape
          local.get $object struct.get $Object $value ref.test (ref $AnyrefArray) i32.eqz br_if $general
          local.get $object local.get $shape local.get $name local.get $site
          return_call $fs_read_compact_miss)"
    } else {
        "local.tee $object struct.get $PropertyMap $shape ref.is_null i32.eqz br_if $general"
    };
    guard_runtime_path(module, "fs_read_named_property_miss", &["$target", "$name", "$site"], &[
        ("$object", reference("$Object")), ("$holder", reference("$Object")), ("$array", reference("$Array")),
        ("$shape", reference("$PropertyShape")), ("$hint", WasmType::I32), ("$property", nullable("$Property")),
    ], &format!("(block $general
        local.get $name i32.const 0 i32.le_s br_if $general
        global.get $fs_lookup_cache_enabled i32.eqz br_if $general
        {array_lacks}
        (block $object_case (result (ref $Object))
          local.get $target br_on_cast $object_case anyref (ref $Object) drop br $general)
        {compact_slot_redirect}
        local.get $object struct.get $Object $value ref.test (ref $RegExpRecord) i32.eqz br_if $general
        {own_absent}
        (block $holder_case (result (ref $Object))
          local.get $object struct.get $Object $own_prototype br_on_cast $holder_case anyref (ref $Object) drop br $general)
        local.tee $holder struct.get $Object $value ref.is_null i32.eqz br_if $general
        local.get $site i32.load offset=4 local.tee $hint
        local.get $holder struct.get $PropertyMap $size i32.ge_u br_if $general
        (block $dictionary
          local.get $holder struct.get $PropertyMap $shape br_on_null $dictionary local.tee $shape
          struct.get $PropertyShape $keys local.get $hint array.get $I32Array local.get $name i32.ne br_if $general
          local.get $shape struct.get $PropertyShape $attributes ref.is_null i32.eqz br_if $general
          local.get $holder struct.get $PropertyMap $values local.get $hint array.get $PropertyValuesArray return)
        local.get $holder struct.get $PropertyMap $entries local.get $hint
        array.get $PropertyEntriesArray br_on_null $general local.tee $property
        struct.get $Property $key local.get $name i32.ne br_if $general
        local.get $property struct.get $Property $flags i32.const 24 i32.and br_if $general
        local.get $property struct.get $Property $value return)",
        own_absent = dictionary_lacks("$object", "$general")))?;
    let (Some(lazy), Some(length)) = (lazy, length) else { return Ok(()) };
    // `Component.contextType`, `fn.defaultProps`: a name that a function,
    // Function.prototype and Object.prototype all lack. A cell marked -8
    // (the holder lacked it once) otherwise takes the complete walk on every
    // read. Own absence is proven as fs_read_function_at proves it, the
    // holder's by its complete map lookup and the rest by fs_chain_lacks.
    let lazy_names: String = lazy.iter().map(|offset| format!("local.get $name i32.const {offset} i32.eq br_if $general ")).collect();
    // A complete lookup: a set filter bit can be a collision. Leaves 1
    // when `owner`'s properties are not a map, else proves absence or exits.
    let key_bit_name = method_sites::inline_key_bit("$name");
    let map_lacks = |owner: &str| format!(
        "(block $lacks_done (result i32)
          (block $map_case (result (ref $PropertyMap))
            local.get {owner} struct.get $Function $properties br_on_cast $map_case anyref (ref $PropertyMap)
            drop i32.const 1 br $lacks_done)
          local.set $map
          local.get {owner} struct.get $Function $builtin i32.const 96 i32.and i32.const 64 i32.eq br_if $general
          (block $map_absent
            (block $compact (result (ref $PropertyShape))
              local.get $map struct.get $PropertyMap $shape br_on_non_null $compact
              {dictionary}
              br $map_absent)
            struct.get $PropertyShape $filter {key_bit_name} i64.and i64.eqz br_if $map_absent
            local.get $map local.get $name call $fs_compact_slot i32.const 0 i32.ge_s br_if $general)
          i32.const 0)",
        dictionary = dictionary_lacks("$map", "$general"));
    // `f.call(...)`, `f.apply(...)`: a cell marked -7 (fs_read_map_fill_at)
    // records the hint of Function.prototype's own data property. With no
    // other realm (fs_read_function_at's use_hint), a function whose own
    // properties lack the name reads the holder's live entry at the hint,
    // validated by key and flags as fs_read_map_hint_at does.
    let held_hint = format!(
        "global.get $fs_realm_count br_if $general
         {own}
         (if (then {lazy_names}))
         (block $hint_holder (result (ref $Function))
           local.get $callee struct.get $Function $own_prototype br_on_cast $hint_holder anyref (ref $Function) drop br $general)
         local.tee $holder struct.get $Function $home_object ref.test (ref $ProxyRecord) br_if $general
         (block $hint_map (result (ref $PropertyMap))
           local.get $holder struct.get $Function $properties br_on_cast $hint_map anyref (ref $PropertyMap) drop br $general)
         local.tee $map struct.get $PropertyMap $size
         local.get $site i32.load offset=4 local.tee $hint i32.le_u br_if $general
         (block $hint_dictionary
           local.get $map struct.get $PropertyMap $shape br_on_null $hint_dictionary local.tee $shape
           struct.get $PropertyShape $keys local.get $hint array.get $I32Array local.get $name i32.ne br_if $general
           local.get $shape struct.get $PropertyShape $attributes ref.is_null i32.eqz br_if $general
           local.get $map struct.get $PropertyMap $values local.get $hint array.get $PropertyValuesArray return)
         local.get $map struct.get $PropertyMap $entries local.get $hint
         array.get $PropertyEntriesArray br_on_null $general local.tee $property
         struct.get $Property $key local.get $name i32.ne br_if $general
         local.get $property struct.get $Property $flags i32.const 24 i32.and br_if $general
         local.get $property struct.get $Property $value return",
        own = map_lacks("$callee"));
    // A function's own data property (a static member, `F.prototype`) at the
    // cell's own hint, which fs_read_function_at records. The live key (and
    // an entry's flags) validates the hint on every read, so a stale one can
    // only miss. Accessors keep the general path, which supplies the receiver.
    let own_hint = "(block $own_map (result (ref $PropertyMap))
            local.get $callee struct.get $Function $properties br_on_cast $own_map anyref (ref $PropertyMap) drop br $general)
          local.tee $map struct.get $PropertyMap $size
          local.get $site i32.load local.tee $hint i32.le_u br_if $general
          local.get $callee struct.get $Function $builtin i32.const 96 i32.and i32.const 64 i32.eq br_if $general
          (block $own_dictionary
            local.get $map struct.get $PropertyMap $shape br_on_null $own_dictionary
            struct.get $PropertyShape $keys local.get $hint array.get $I32Array local.get $name i32.ne br_if $general
            local.get $map struct.get $PropertyMap $values local.get $hint array.get $PropertyValuesArray
            local.tee $value ref.test (ref $AccessorMethod) br_if $general
            local.get $value return)
          local.get $map struct.get $PropertyMap $entries local.get $hint
          array.get $PropertyEntriesArray br_on_null $general local.tee $property
          struct.get $Property $key local.get $name i32.ne br_if $general
          local.get $property struct.get $Property $flags i32.const 24 i32.and br_if $general
          local.get $property struct.get $Property $value return";
    guard_runtime_path(module, "fs_read_function_at", &["$callee", "$name", "$site"], &[
        ("$map", reference("$PropertyMap")), ("$holder", reference("$Function")), ("$hint", WasmType::I32),
        ("$shape", reference("$PropertyShape")), ("$property", nullable("$Property")), ("$value", WasmType::Anyref),
    ], &format!("(block $general
        local.get $site i32.eqz br_if $general
        local.get $name i32.const 0 i32.le_s br_if $general
        local.get $callee struct.get $Function $home_object ref.test (ref $ProxyRecord) br_if $general
        local.get $site i32.load offset=8 local.tee $hint i32.const -8 i32.eq
        if
          {own}
          (if (then {lazy_names}))
          (block $holder_case (result (ref $Function))
            local.get $callee struct.get $Function $own_prototype br_on_cast $holder_case anyref (ref $Function) drop br $general)
          local.tee $holder struct.get $Function $home_object ref.test (ref $ProxyRecord) br_if $general
          {held}
          br_if $general
          local.get $holder struct.get $Function $own_prototype local.get $name call $fs_chain_lacks i32.eqz br_if $general
          ref.null any return
        end
        local.get $hint i32.const -7 i32.ne
        if
          {own_hint}
        end
        {held_hint})",
        own = map_lacks("$callee"),
        held = map_lacks("$holder"),
    ))?;
    // A non-index name other than length cannot be own on an array with
    // no named property map. Check the current prototype, even at sites
    // that alternate between plain objects and arrays.
    let array_absent = format!("
        local.get $name i32.const {length} i32.eq br_if $general
        local.get $name i32.load16_u i32.const 48 i32.sub i32.const 10 i32.lt_u br_if $general
        (block $array_case (result (ref $Array))
          local.get $target br_on_cast $array_case anyref (ref $Array) drop br $general)
        local.tee $array struct.get $Array $properties ref.is_null i32.eqz br_if $general
        local.get $array struct.get $Array $own_prototype local.get $name call $fs_chain_lacks i32.eqz br_if $general");
    guard_runtime_path(module, "fs_read_primitive_holder_at", &["$target", "$name", "$site"], &[
        ("$array", reference("$Array")),
    ], &format!("(block $general
        local.get $site i32.load offset=8 i32.const -1 i32.ne br_if $general
        local.get $name i32.const 0 i32.le_s br_if $general
        {array_absent}
        ref.null any return)"))?;
    // For typeof obj.name === "function" an absent property answers
    // the question without materializing undefined or invoking ToBoolean.
    let typeof_neg = method_sites::compact_negative_absence(
        "$object", "$shape", "$shape_word", "$name", "$site", "$hint", "i32.const 0 return",
    );
    guard_runtime_path(module, "fs_typeof_named_function_at", &["$target", "$name", "$site"], &[
        ("$array", reference("$Array")),
        ("$object", reference("$Object")),
        ("$shape", reference("$PropertyShape")),
        ("$shape_word", WasmType::I32),
        ("$hint", WasmType::I32),
    ], &format!("(block $general
        local.get $site i32.eqz br_if $general
        local.get $name i32.const 0 i32.le_s br_if $general
        global.get $fs_lookup_cache_enabled i32.eqz br_if $general
        (block $obj (result (ref $Object))
          local.get $target br_on_cast $obj anyref (ref $Object) drop
          {array_absent}
          i32.const 0 return)
        local.tee $object struct.get $Object $value ref.is_null i32.eqz br_if $general
        local.get $object struct.get $PropertyMap $shape br_on_null $general
        local.tee $shape struct.get $PropertyShape $id i32.const 1 i32.add local.set $shape_word
        {typeof_neg})"))?;
    // `"class" in props` (Preact `_renderToString` on polymorphic props
    // shapes): a frameless leaf checking compact own hit (`site[24]`) and
    // polymorphic watched negative absence (`shape.filter` + watched chain).
    let query_in_neg = method_sites::compact_negative_absence(
        "$object", "$shape", "$shape_word", "$name", "$site", "$hint", "i32.const 0 ref.i31 return",
    );
    guard_runtime_path(module, "fs_query_in_at", &["$target", "$name", "$site"], &[
        ("$object", reference("$Object")),
        ("$shape", reference("$PropertyShape")),
        ("$shape_word", WasmType::I32),
        ("$hint", WasmType::I32),
    ], &format!("(block $general
        local.get $site i32.eqz br_if $general
        local.get $name i32.const 0 i32.le_s br_if $general
        global.get $fs_lookup_cache_enabled i32.eqz br_if $general
        (block $obj (result (ref $Object))
          local.get $target br_on_cast $obj anyref (ref $Object) drop br $general)
        local.tee $object struct.get $Object $value ref.is_null i32.eqz br_if $general
        local.get $object struct.get $PropertyMap $shape br_on_null $general
        local.tee $shape struct.get $PropertyShape $id i32.const 1 i32.add local.tee $shape_word
        local.get $site i32.load offset=24 i32.eq
        if i32.const 1 ref.i31 return end
        {query_in_neg})"))?;
    Ok(())
}

fn install_megamorphic_cache(module: &mut WatModule, units: bool) -> Result<()> {
    use tarnik_ast::Nullable;
    if !mega_ic_enabled() || module.get_function("fs_read_compact_miss").is_none() {
        return Ok(());
    }
    let reference = |name: &str| WasmType::Ref(name.into(), Nullable::False);
    if module.get_type_by_name("$MegamorphicTable").is_none() {
        module.add_type(
            "$MegamorphicTable",
            WasmType::Array {
                mutable: true,
                ty: Box::new(WasmType::I32),
            },
        );
    }
    if !module.globals.contains_key("$fs_megamorphic_table") {
        module.globals.insert(
            "$fs_megamorphic_table".into(),
            Global {
                name: "$fs_megamorphic_table".into(),
                ty: WasmType::ref_null("$MegamorphicTable"),
                mutable: true,
                init: vec![W::ref_null(WasmType::ref_null("$MegamorphicTable"))],
            },
        );
    }
    if module.get_function("fs_megamorphic_populate").is_none() {
        let mut pop = tarnik_ast::WatFunction::new("fs_megamorphic_populate");
        for param in ["$shape_word", "$name", "$tag", "$slot"] {
            pop.add_param(param, &WasmType::I32);
        }
        pop.add_local_exact("$table", reference("$MegamorphicTable"));
        pop.add_local_exact("$idx", WasmType::I32);
        let idx_expr = method_sites::megamorphic_index("$shape_word", "$name");
        pop.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
            "local.get $name i32.const 0 i32.le_s
             local.get $shape_word i32.const 1 i32.add i32.const 3 i32.lt_u i32.or
             if return end
             (block $have_table (result (ref $MegamorphicTable))
               global.get $fs_megamorphic_table br_on_non_null $have_table
               i32.const {words} array.new_default $MegamorphicTable
               local.tee $table global.set $fs_megamorphic_table
               local.get $table)
             local.set $table
             {idx_expr} local.set $idx
             local.get $table local.get $idx local.get $shape_word array.set $MegamorphicTable
             local.get $table local.get $idx i32.const 1 i32.add local.get $name array.set $MegamorphicTable
             local.get $table local.get $idx i32.const 2 i32.add local.get $tag array.set $MegamorphicTable
             local.get $table local.get $idx i32.const 3 i32.add local.get $slot array.set $MegamorphicTable",
            words = method_sites::MEGA_TABLE_WORDS,
        ))));
        module.add_function(pop);
    }
    let call_getter = if module.globals.contains_key("$fs_call_getter_ref") {
        "global.get $fs_call_getter_ref return_call_ref $fs_getter_type"
    } else {
        "return_call $fs_call_getter"
    };

    // 1. Probe `$fs_megamorphic_table` framelessly at the end of `fs_read_compact_miss`
    // once a site's primary/4-way PIC/inherited fast paths have already warmed & missed.
    if let Some(compact_miss) = module.get_function_mut("fs_read_compact_miss") {
        compact_miss.add_local_exact("$mega_table", reference("$MegamorphicTable"));
        let tail = "local.get $object local.get $shape local.get $name local.get $site return_call $fs_read_compact_property_miss";
        let probe = method_sites::megamorphic_probe(
            "$object",
            "$object",
            "$shape_word",
            "$name",
            "$mega_table",
            "$holder",
            "$entry",
            "$key",
            "$slot",
            call_getter,
        );
        let replacement = crate::allocator::flat_body(&format!(
            "local.get $record_word i32.const 0 i32.gt_s
             local.get $site i32.load offset=24 i32.const 65535 i32.gt_u i32.or
             local.get $record_word i32.const -16 i32.eq
             local.get $site i32.load offset=16 i32.const 0 i32.ne i32.and i32.or
             if {probe} end
             {tail}"
        ));
        let mut patched = false;
        for w in compact_miss.body.borrow_mut().iter_mut() {
            if let W::Identifier(text) = w
                && !text.contains("$fs_megamorphic_table")
                && text.contains(tail)
            {
                *text = text.replacen(tail, &replacement, 1);
                patched = true;
                break;
            }
        }
        ensure!(patched, "fs_read_compact_miss megamorphic patch target missing");
    }

    // 2. Probe `$fs_megamorphic_table` on secondary method misses (`runtime_method_entry`
    // and `fs_read_method_other_shape`; `fs_read_method_hint_at` tails directly into
    // `fs_read_method_other_shape` on own-hint misses).
    if units
        && module.get_function("fs_read_other_method_site").is_none()
        && module.get_function("fs_read_method_general").is_some()
        && let Some(method_at) = module.get_function_mut("fs_read_method_at")
    {
        let upgraded = method_sites::runtime_method_entry_with_mega(
            "fs_read_method_at",
            "$fs_read_method_general",
            true,
            call_getter,
        );
        ensure!(method_at.params.len() == upgraded.params.len(), "fs_read_method_at signature changed");
        method_at.replace(upgraded);
    }
    if let Some(other_shape) = module.get_function_mut("fs_read_method_other_shape") {
        other_shape.add_local_exact("$mega_table", reference("$MegamorphicTable"));
        other_shape.add_local_exact("$mega_proto", reference("$Object"));
        other_shape.add_local_exact("$shape", reference("$PropertyShape"));
        other_shape.add_local_exact("$shape_word", WasmType::I32);
        other_shape.add_local_exact("$idx", WasmType::I32);
        other_shape.add_local_exact("$tag", WasmType::I32);
        other_shape.add_local_exact("$slot", WasmType::I32);
        let probe = method_sites::megamorphic_probe(
            "$object",
            "$object",
            "$shape_word",
            "$name",
            "$mega_table",
            "$mega_proto",
            "$idx",
            "$tag",
            "$slot",
            call_getter,
        );
        let body = crate::allocator::flat_body(&format!(
            "(block $miss
               local.get $object struct.get $PropertyMap $shape br_on_null $miss local.tee $shape
               struct.get $PropertyShape $id i32.const 1 i32.add local.set $shape_word
               local.get $site i32.load offset=24 local.get $site i32.load offset=8 i32.or
               if {probe} end
               (block $hit (result anyref)
                 local.get $object local.get $shape_word local.get $name local.get $site
                 call $fs_read_chain_direct local.tee $found
                 br_on_cast_fail $hit anyref (ref $Number)
                 global.get $fs_inherited_miss ref.eq br_if $miss
                 local.get $found)
               return)
             local.get $object local.get $name local.get $site
             return_call $fs_read_named_property_miss"
        ));
        other_shape.set_body(vec![W::Identifier(body)]);
    }

    // 3. Populate `$fs_megamorphic_table` when `fs_read_chain_direct` resolves a depth-1
    // compact prototype data/method property on an already-warmed (polymorphic) site.
    guard_runtime_path(
        module,
        "fs_read_chain_direct",
        &["$object", "$shape_word", "$name", "$site"],
        &[
            ("$found", WasmType::Anyref),
            ("$proto", reference("$Object")),
            ("$proto_word", WasmType::I32),
            ("$was_warm", WasmType::I32),
        ],
        "local.get $site i32.load offset=24 local.get $site i32.load offset=8 i32.or local.set $was_warm
         local.get $object local.get $shape_word local.get $name local.get $site
         call $fs_read_chain_direct_general local.set $found
         (block $done
           local.get $was_warm i32.eqz br_if $done
           (block $hit (result anyref)
             local.get $found br_on_cast_fail $hit anyref (ref $Number)
             global.get $fs_inherited_miss ref.eq br_if $done
             local.get $found)
           drop
           local.get $site i32.load offset=20 i32.const 1 i32.ne br_if $done
           local.get $site i32.load offset=8 local.get $shape_word i32.ne br_if $done
           local.get $site i32.load offset=16 local.tee $proto_word i32.const 2 i32.lt_s br_if $done
           (block $proto_ok (result (ref $Object))
             local.get $object struct.get $Object $own_prototype
             br_on_cast $proto_ok anyref (ref $Object) drop br $done)
           local.tee $proto struct.get $Object $key_filter i32.eqz
           if
             local.get $proto struct.get $Object $value ref.is_null
             if
               (block $ps (result (ref $PropertyShape))
                 local.get $proto struct.get $PropertyMap $shape br_on_non_null $ps br $done)
               struct.get $PropertyShape $attributes ref.is_null
               if
                 local.get $proto local.get $proto_word struct.set $Object $key_filter
               end
             end
           end
           i32.const 0 local.get $proto_word i32.sub
           local.get $shape_word
           local.get $shape_word i32.const 1 i32.eq
           local.get $object struct.get $PropertyMap $size i32.eqz i32.and
           select
           local.get $name local.get $proto_word local.get $site i32.load offset=4
           call $fs_megamorphic_populate)
         local.get $found return",
    )?;

    // 4. Resolve & populate `$fs_megamorphic_table` in `fs_read_compact_property_miss`
    // for own data/getter and depth-1 compact prototype data/method/getter properties
    // once a site is already warmed (`was_warm != 0`, keeping 100% monomorphic workloads
    // at 0 B `$fs_megamorphic_table` allocation and zero monomorphic pollution),
    // also stamping `site[16] = -proto_word` on depth-1 prototype getters.
    let key_bit_name = method_sites::inline_key_bit("$name");
    guard_runtime_path(
        module,
        "fs_read_compact_property_miss",
        &["$object", "$shape", "$name", "$site"],
        &[
            ("$proto", reference("$Object")),
            ("$proto_shape", reference("$PropertyShape")),
            ("$acc", reference("$AccessorMethod")),
            ("$val", WasmType::Anyref),
            ("$shape_word", WasmType::I32),
            ("$proto_word", WasmType::I32),
            ("$slot", WasmType::I32),
            ("$was_warm", WasmType::I32),
        ],
        &format!(
            "(block $general
               local.get $object struct.get $Object $key_filter i32.eqz
               if
                 local.get $object struct.get $Object $value ref.is_null
                 local.get $shape struct.get $PropertyShape $attributes ref.is_null i32.and
                 local.get $shape struct.get $PropertyShape $id i32.const 0 i32.gt_s i32.and
                 if
                   local.get $object
                   local.get $shape struct.get $PropertyShape $id i32.const 1 i32.add
                   struct.set $Object $key_filter
                 end
               end
               global.get $fs_lookup_cache_enabled i32.eqz br_if $general
               local.get $name i32.const 0 i32.le_s br_if $general
               local.get $site i32.load offset=24 local.get $site i32.load offset=8 i32.or local.set $was_warm
               local.get $shape struct.get $PropertyShape $id i32.const 1 i32.add local.set $shape_word
               local.get $shape struct.get $PropertyShape $filter {key_bit_name} i64.and i64.const 0 i64.ne
               if
                 local.get $object local.get $name call $fs_compact_slot local.tee $slot
                 i32.const 0 i32.ge_s
                 if
                   local.get $site local.get $slot i32.store
                   local.get $object struct.get $PropertyMap $values local.get $slot
                   array.get $PropertyValuesArray local.set $val
                   local.get $shape struct.get $PropertyShape $attributes ref.is_null
                   if
                     local.get $site local.get $shape_word local.get $slot call $fs_cache_read_shape
                     local.get $was_warm
                     if
                       local.get $shape_word local.get $name i32.const 0 local.get $slot call $fs_megamorphic_populate
                     end
                     local.get $val return
                   end
                   (block $own_acc (result (ref $AccessorMethod))
                     local.get $val br_on_cast $own_acc anyref (ref $AccessorMethod)
                     drop
                     local.get $site local.get $shape_word local.get $slot call $fs_cache_read_shape
                     local.get $was_warm
                     if
                       local.get $shape_word local.get $name i32.const 0 local.get $slot call $fs_megamorphic_populate
                     end
                     local.get $val return)
                   local.set $acc
                   local.get $site i32.load offset=24 i32.eqz
                   if
                     local.get $site i32.const 0 local.get $shape_word i32.sub i32.store offset=24
                     local.get $site local.get $slot i32.store offset=28
                   end
                   local.get $was_warm
                   if
                     local.get $shape_word local.get $name i32.const -2 local.get $slot call $fs_megamorphic_populate
                   end
                   local.get $acc struct.get $AccessorMethod $get
                   (block $own_get (param (ref null $Function)) (result (ref $Function))
                     br_on_non_null $own_get
                     ref.null any return)
                   local.get $object {call_getter}
                 end
               end
               (block $proto_obj (result (ref $Object))
                 local.get $object struct.get $Object $own_prototype
                 br_on_cast $proto_obj anyref (ref $Object) drop br $general)
               local.tee $proto struct.get $Object $value ref.is_null i32.eqz br_if $general
               local.get $proto struct.get $PropertyMap $shape br_on_null $general local.tee $proto_shape
               struct.get $PropertyShape $filter {key_bit_name} i64.and i64.eqz br_if $general
               local.get $proto local.get $name call $fs_compact_slot local.tee $slot
               i32.const 0 i32.lt_s br_if $general
               local.get $proto_shape struct.get $PropertyShape $id i32.const 1 i32.add local.set $proto_word
               local.get $proto struct.get $Object $key_filter i32.eqz
               if
                 local.get $proto_shape struct.get $PropertyShape $attributes ref.is_null
                 if
                   local.get $proto local.get $proto_word struct.set $Object $key_filter
                 end
               end
               local.get $proto struct.get $PropertyMap $values local.get $slot
               array.get $PropertyValuesArray local.set $val
               (block $proto_acc (result (ref $AccessorMethod))
                 local.get $val br_on_cast $proto_acc anyref (ref $AccessorMethod)
                 drop
                 local.get $was_warm i32.eqz br_if $general
                 i32.const 0 local.get $proto_word i32.sub
                 local.get $shape_word
                 local.get $shape_word i32.const 1 i32.eq
                 local.get $object struct.get $PropertyMap $size i32.eqz i32.and
                 select
                 local.get $name local.get $proto_word local.get $slot
                 call $fs_megamorphic_populate
                 local.get $shape_word i32.const 1 i32.ne br_if $general
                 local.get $val return)
               local.set $acc
               local.get $was_warm
               if
                 i32.const 0 local.get $proto_word i32.sub
                 local.get $shape_word
                 local.get $shape_word i32.const 1 i32.eq
                 local.get $object struct.get $PropertyMap $size i32.eqz i32.and
                 select
                 local.get $name
                 i32.const 0 local.get $proto_word i32.const 2 i32.add i32.sub
                 local.get $slot call $fs_megamorphic_populate
               end
               local.get $site i32.load offset=24 i32.eqz
               if
                 local.get $site i32.load offset=8 i32.eqz
                 local.get $site i32.load offset=8 local.get $shape_word i32.eq
                 local.get $site i32.load offset=20 i32.const 1 i32.eq i32.and i32.or
                 if
                   local.get $site local.get $slot i32.store offset=4
                   local.get $site local.get $shape_word i32.store offset=8
                   local.get $site i32.const 0 local.get $proto_word i32.sub i32.store offset=16
                   local.get $site i32.const 1 i32.store offset=20
                 end
               end
               local.get $acc struct.get $AccessorMethod $get
               (block $proto_get (param (ref null $Function)) (result (ref $Function))
                 br_on_non_null $proto_get
                 ref.null any return)
               local.get $object {call_getter})"
        ),
    )?;

    // 5. Probe & populate `$fs_megamorphic_table` in `fs_get_property_or_array_value_general`
    // (`obj[key]`) when `string_lengths::install` has installed the `$String.$length_box`
    // atomized dynamic-key fast path. Remember to pass `$target` (not unwrapped `$object`)
    // as the getter receiver so passthrough Proxies preserve `this === proxy`.
    let has_length_box = matches!(
        module.get_type_by_name("$String"),
        Some(WasmType::Struct(fields)) if fields.iter().any(|f| f.name.as_deref() == Some("length_box"))
    );
    let has_proxy_unwrap = module.get_function("fs_unwrap_passthrough_proxy").is_some();
    let has_chain_no_interners = module.globals.contains_key("$fs_chain_no_interners")
        && module.globals.contains_key("$fs_watch_epoch");
    if has_length_box
        && !module.is_frozen("fs_get_property_or_array_value_general")
        && let Some(dyn_read) = module.get_function_mut("fs_get_property_or_array_value_general")
    {
        let value_check = if has_proxy_unwrap {
            "local.set $object
             (block $plain
               local.get $object struct.get $Object $value br_on_null $plain
               call $fs_unwrap_passthrough_proxy
               br_on_null $slow
               local.set $object)"
        } else {
            "local.tee $object struct.get $Object $value ref.is_null i32.eqz br_if $slow"
        };
        for (local, ty) in [
            ("$object", reference("$Object")),
            ("$shape", reference("$PropertyShape")),
            ("$proto_shape", reference("$PropertyShape")),
            ("$acc", reference("$AccessorMethod")),
            ("$prop", WasmType::ref_null("$Property")),
            ("$proto", WasmType::Anyref),
            ("$proto_obj", reference("$Object")),
            ("$proof", reference("$I32Array")),
            ("$keys", reference("$I32Array")),
            ("$str", WasmType::ref_null("$String")),
            ("$mega_table", reference("$MegamorphicTable")),
            ("$val", WasmType::Anyref),
            ("$key_offset", WasmType::I32),
            ("$shape_word", WasmType::I32),
            ("$proto_word", WasmType::I32),
            ("$hint", WasmType::I32),
            ("$slot", WasmType::I32),
            ("$size", WasmType::I32),
            ("$i", WasmType::I32),
        ] {
            dyn_read.add_local_exact(local, ty);
        }
        let key_bit_offset = method_sites::inline_key_bit("$key_offset");
        let mega_probe = method_sites::megamorphic_probe(
            "$object",
            "$target",
            "$shape_word",
            "$key_offset",
            "$mega_table",
            "$proto_obj",
            "$i",
            "$size",
            "$proto_word",
            call_getter,
        );
        let chain_no_interners_check = if has_chain_no_interners {
            "local.get $object struct.get $Object $own_prototype local.tee $proto
             ref.is_null if ref.null any return end
             block $chain_slow
               block $proto_i31 (result anyref)
                 local.get $proto br_on_cast_fail $proto_i31 anyref (ref i31)
                 i31.get_u i32.const 2 i32.eq if ref.null any return end
                 br $chain_slow
               end
               block $proto_plain0 (param anyref) (result (ref $Object))
                 br_on_cast $proto_plain0 anyref (ref $Object) drop br $chain_slow
               end
               local.set $proto_obj
               global.get $fs_watch_epoch local.tee $size i32.const 0 i32.le_s br_if $chain_slow
               global.get $fs_chain_no_interners br_on_null $chain_slow local.tee $proof
               local.get $proto_obj struct.get $Object $identity i32.const 536870911 i32.and local.tee $hint
               i32.const 63 i32.and i32.const 1 i32.shl local.tee $i
               array.get $I32Array local.get $hint i32.ne br_if $chain_slow
               local.get $proof local.get $i i32.const 1 i32.add array.get $I32Array
               local.get $size i32.eq if ref.null any return end
             end
             local.get $proto call $fs_chain_has_no_interners
             if ref.null any return end"
        } else {
            "local.get $object struct.get $Object $own_prototype call $fs_chain_has_no_interners
             if ref.null any return end"
        };
        let body = crate::allocator::flat_body(&format!(
            "(block $slow
               (block $obj (result (ref $Object))
                 local.get $target br_on_cast $obj anyref (ref $Object)
                 drop br $slow)
               {value_check}
               (block $have_key
                 (block $not_string
                   (block $str_key (result (ref $String))
                     local.get $prop_name br_on_cast $str_key anyref (ref $String)
                     drop br $not_string)
                   local.set $str
                   (block $no_atom (result anyref)
                     local.get $str struct.get $String $length_box
                     br_on_cast_fail $no_atom anyref (ref i31)
                     i31.get_u local.tee $hint
                     i32.const 6 i32.shr_u local.set $key_offset
                     local.get $hint i32.const 63 i32.and local.set $slot
                     (block $hint_miss
                       local.get $object struct.get $PropertyMap $shape br_on_null $hint_miss local.set $shape
                       local.get $slot local.get $object struct.get $PropertyMap $size i32.ge_u br_if $hint_miss
                       local.get $shape struct.get $PropertyShape $keys local.get $slot array.get $I32Array
                       local.get $key_offset i32.ne br_if $hint_miss
                       local.get $shape struct.get $PropertyShape $attributes ref.is_null
                       if
                         local.get $object struct.get $PropertyMap $values local.get $slot array.get $PropertyValuesArray return
                       end
                       local.get $object local.get $slot local.get $target return_call $fs_compact_value)
                     br $have_key)
                   drop
                   local.get $object struct.get $PropertyMap $shape ref.is_null
                   local.get $object struct.get $PropertyMap $interner ref.is_null i32.eqz i32.and
                   if
                     local.get $object local.get $str ref.as_non_null
                     call $fs_own_string_entry local.tee $prop
                     ref.is_null i32.eqz
                     if
                       local.get $prop local.get $target return_call $get_value_of_property
                     end
                   end
                   global.get $fs_unit_names i32.eqz
                   if
                     local.get $str ref.as_non_null struct.get $String $info i32.const 1073741824 i32.and
                     if i32.const 63 local.set $slot i32.const 0 local.set $key_offset br $have_key end
                   end
                   local.get $str ref.as_non_null call $get_data_offset_str local.tee $key_offset
                   i32.const 1 i32.sub i32.const 33554431 i32.lt_u
                   if
                     local.get $str ref.as_non_null struct.get $String $length_box ref.is_null
                     if
                       local.get $str ref.as_non_null
                       local.get $key_offset i32.const 6 i32.shl i32.const 63 i32.or ref.i31
                       struct.set $String $length_box
                     end
                   end
                   i32.const 63 local.set $slot br $have_key)
                 (block $static_key (result (ref $StaticString))
                   local.get $prop_name br_on_cast $static_key anyref (ref $StaticString)
                   drop br $slow)
                 call $get_data_offset_static_str local.set $key_offset)
               local.get $key_offset i32.const 0 i32.gt_s
               if
                 (block $dict
                   local.get $object struct.get $PropertyMap $shape br_on_null $dict local.tee $shape
                   struct.get $PropertyShape $id i32.const 1 i32.add local.set $shape_word
                   {mega_probe}
                   local.get $shape struct.get $PropertyShape $filter
                   {key_bit_offset} i64.and i64.const 0 i64.ne
                   if
                     (block $found_slot (result i32)
                       local.get $object struct.get $PropertyMap $size local.set $size
                       local.get $shape struct.get $PropertyShape $keys local.set $keys
                       local.get $size i32.const 4 i32.le_u
                       if
                         local.get $size i32.const 0 i32.gt_u if local.get $keys i32.const 0 array.get $I32Array local.get $key_offset i32.eq if i32.const 0 br $found_slot end end
                         local.get $size i32.const 1 i32.gt_u if local.get $keys i32.const 1 array.get $I32Array local.get $key_offset i32.eq if i32.const 1 br $found_slot end end
                         local.get $size i32.const 2 i32.gt_u if local.get $keys i32.const 2 array.get $I32Array local.get $key_offset i32.eq if i32.const 2 br $found_slot end end
                         local.get $size i32.const 3 i32.gt_u if local.get $keys i32.const 3 array.get $I32Array local.get $key_offset i32.eq if i32.const 3 br $found_slot end end
                         i32.const -1 br $found_slot
                       end
                       global.get $fs_lookup_cache_enabled
                       if
                         global.get $fs_property_slots_offset
                         local.get $key_offset local.get $key_offset i32.const 12 i32.shr_s i32.xor
                         local.get $shape struct.get $PropertyShape $id i32.const 131 i32.mul i32.xor
                         i32.const 4095 i32.and i32.const 2 i32.shl i32.add
                         i32.load local.tee $i
                         local.get $size i32.lt_u
                         if
                           local.get $keys local.get $i array.get $I32Array local.get $key_offset i32.eq
                           if local.get $i br $found_slot end
                         end
                       end
                       local.get $shape local.get $size local.get $key_offset call $fs_compact_slot_search)
                     local.tee $i i32.const 0 i32.ge_s
                     if
                       local.get $slot i32.const 63 i32.eq
                       local.get $i i32.const 63 i32.lt_u i32.and
                       local.get $str ref.is_null i32.eqz i32.and
                       local.get $key_offset i32.const 1 i32.sub i32.const 33554431 i32.lt_u i32.and
                       if
                         local.get $str ref.as_non_null
                         local.get $key_offset i32.const 6 i32.shl local.get $i i32.or ref.i31
                         struct.set $String $length_box
                       end
                       local.get $object struct.get $PropertyMap $values local.get $i
                       array.get $PropertyValuesArray local.set $val
                       local.get $shape struct.get $PropertyShape $attributes ref.is_null
                       if
                         local.get $shape_word local.get $key_offset i32.const 0 local.get $i
                         call $fs_megamorphic_populate
                         local.get $val return
                       end
                       (block $dyn_own_acc (result (ref $AccessorMethod))
                         local.get $val br_on_cast $dyn_own_acc anyref (ref $AccessorMethod)
                         drop
                         local.get $shape_word local.get $key_offset i32.const 0 local.get $i
                         call $fs_megamorphic_populate
                         local.get $val return)
                       local.set $acc
                       local.get $shape_word local.get $key_offset i32.const -2 local.get $i
                       call $fs_megamorphic_populate
                       local.get $acc struct.get $AccessorMethod $get
                       (block $dyn_own_get (param (ref null $Function)) (result (ref $Function))
                         br_on_non_null $dyn_own_get
                         ref.null any return)
                       local.get $target {call_getter}
                     end
                   end
                   local.get $object struct.get $Object $own_prototype local.set $proto
                   (block $proto_miss
                     (block $proto_ok
                       (block $proto_plain (result (ref $Object))
                         local.get $proto br_on_null $proto_ok
                         br_on_cast $proto_plain (ref any) (ref $Object) drop br $proto_miss)
                       local.tee $proto_obj struct.get $Object $value ref.is_null
                       if
                         (block $proto_compact_miss
                           local.get $proto_obj struct.get $PropertyMap $shape
                           br_on_null $proto_compact_miss local.tee $proto_shape
                           struct.get $PropertyShape $filter {key_bit_offset} i64.and i64.eqz br_if $proto_compact_miss
                           local.get $proto_obj local.get $key_offset call $fs_compact_slot
                           local.tee $i i32.const 0 i32.lt_s br_if $proto_compact_miss
                           local.get $proto_shape struct.get $PropertyShape $id i32.const 1 i32.add local.set $proto_word
                           local.get $proto_obj struct.get $Object $key_filter i32.eqz
                           if
                             local.get $proto_shape struct.get $PropertyShape $attributes ref.is_null
                             if
                               local.get $proto_obj local.get $proto_word struct.set $Object $key_filter
                             end
                           end
                           local.get $proto_obj struct.get $PropertyMap $values local.get $i
                           array.get $PropertyValuesArray local.set $val
                           (block $dyn_p_acc (result (ref $AccessorMethod))
                             local.get $val br_on_cast $dyn_p_acc anyref (ref $AccessorMethod)
                             drop
                             i32.const 0 local.get $proto_word i32.sub
                             local.get $shape_word
                             local.get $shape_word i32.const 1 i32.eq
                             local.get $object struct.get $PropertyMap $size i32.eqz i32.and
                             select
                             local.get $key_offset local.get $proto_word local.get $i
                             call $fs_megamorphic_populate
                             local.get $val return)
                           local.set $acc
                           i32.const 0 local.get $proto_word i32.sub
                           local.get $shape_word
                           local.get $shape_word i32.const 1 i32.eq
                           local.get $object struct.get $PropertyMap $size i32.eqz i32.and
                           select
                           local.get $key_offset
                           i32.const 0 local.get $proto_word i32.const 2 i32.add i32.sub
                           local.get $i call $fs_megamorphic_populate
                           local.get $acc struct.get $AccessorMethod $get
                           (block $dyn_p_get (param (ref null $Function)) (result (ref $Function))
                             br_on_non_null $dyn_p_get
                             ref.null any return)
                           local.get $target {call_getter})
                       end
                       global.get $fs_terminal_misses br_on_null $proto_miss local.tee $proof
                       local.get $key_offset local.get $key_offset i32.const 7 i32.shr_u i32.xor
                       i32.const 255 i32.and i32.const 3 i32.mul local.tee $i
                       array.get $I32Array local.get $key_offset i32.ne br_if $proto_miss
                       local.get $proof local.get $i i32.const 1 i32.add array.get $I32Array
                       local.get $proto_obj struct.get $Object $identity i32.const 536870911 i32.and i32.ne br_if $proto_miss
                       local.get $proof local.get $i i32.const 2 i32.add array.get $I32Array
                       global.get $fs_watch_epoch i32.ne br_if $proto_miss)
                     ref.null any return)
                   local.get $proto local.get $key_offset call $fs_chain_lacks
                   if ref.null any return end
                   local.get $target local.get $key_offset local.get $proto i32.const 0
                   return_call $fs_get_property_value_walk)
                 local.get $hint
                 local.get $object struct.get $PropertyMap $interner ref.is_null i32.eqz i32.and
                 if
                   local.get $object local.get $str ref.as_non_null
                   call $fs_own_string_entry local.tee $prop
                   ref.is_null i32.eqz
                   if
                     local.get $prop local.get $target return_call $get_value_of_property
                   end
                 end
                 local.get $object local.get $key_offset call $propertymap_get local.tee $prop
                 ref.is_null i32.eqz
                 if
                   local.get $prop local.get $target return_call $get_value_of_property
                 end
                 local.get $object struct.get $Object $own_prototype local.tee $proto
                 local.get $key_offset call $fs_chain_lacks
                 if ref.null any return end
                 local.get $target local.get $key_offset local.get $proto i32.const 0
                 return_call $fs_get_property_value_walk
               end
               (block $check_chain
                 local.get $str ref.is_null i32.eqz br_if $check_chain
                 local.get $object struct.get $PropertyMap $shape ref.is_null i32.eqz br_if $check_chain
                 local.get $object struct.get $PropertyMap $interner ref.is_null i32.eqz br_if $slow)
               {chain_no_interners_check} )
             local.get $target local.get $prop_name
             return_call $fs_get_property_or_array_value_slow"
        ));
        dyn_read.set_body(vec![W::Identifier(body)]);
    }
    Ok(())
}

pub(crate) fn install(
    module: &mut WatModule,
    index: Vec<u8>,
    small_indices: Vec<u8>,
    units: bool,
) -> Result<()> {
    reverse_lookup(module, units)?;
    builtin_names(module)?;
    install_megamorphic_cache(module, units)?;
    if units {
        crate::runtime_entries::install(module)?;
    }
    let size = i32::try_from(index.len() / 8)?;
    let (offset, _) = module.add_data(index);
    constant(module, "$fs_string_index_offset", i32::try_from(offset)?);
    constant(module, "$fs_string_index_size", size);
    constant(module, "$fs_lookup_cache_enabled", 1);
    let (offset, _) = module.add_data(small_indices);
    constant(module, "$fs_small_index_offset", i32::try_from(offset)?);
    // Each instance's defined memory starts zeroed. Reserve fresh mutable
    // storage after all name/metadata segments, outside the scratch area.
    // add_data deduplicates bytes and could alias a NUL-filled user string.
    let cache_start = module
        .data_offset
        .checked_add(3)
        .context("slot cache alignment overflow")?
        & !3;
    // Property slots, own-shape probation words and variable slots, then
    // the global read cache's 256 two-way
    // sets of 16-byte entries, then the prototype chain cache's 4,096
    // entries of 24 bytes (fs_chain_entry), then the holder cache's 1,024
    // keys of 12 bytes (fs_read_inherited_at).
    let property_bytes = (4096 + 256) * 4;
    let slot_bytes = property_bytes + 512 * 4;
    let cache_end = cache_start
        .checked_add(slot_bytes + 256 * 32 + CHAIN_CACHE_BYTES + HOLDER_CACHE_BYTES)
        .context("slot cache size overflow")?;
    ensure!(
        cache_end <= i32::MAX as usize,
        "slot cache exceeds address space"
    );
    module.data_offset = cache_end;
    constant(
        module,
        "$fs_property_slots_offset",
        i32::try_from(cache_start)?,
    );
    constant(
        module,
        "$fs_variable_slots_offset",
        i32::try_from(cache_start + property_bytes)?,
    );
    constant(
        module,
        "$fs_global_reads_offset",
        i32::try_from(cache_start + slot_bytes)?,
    );
    constant(
        module,
        "$fs_chain_cache_offset",
        i32::try_from(cache_start + slot_bytes + 256 * 32)?,
    );
    constant(
        module,
        "$fs_holder_cache_offset",
        i32::try_from(cache_start + slot_bytes + 256 * 32 + CHAIN_CACHE_BYTES)?,
    );
    Ok(())
}

/// The prototype chain cache: 4,096 entries of six words, keyed by
/// receiver shape, first prototype and name (vendor/jawsm/src/wasm.rs,
/// fs_chain_entry).
const CHAIN_CACHE_BYTES: usize = 4096 * 24;

/// Each deep read records the site, watch epoch, first prototype's
/// identity and slot. Its holder lives in the GC array fs_holder_refs.
pub(crate) const HOLDER_RECORD_BYTES: usize = 16;
pub(crate) const HOLDER_CACHE_BYTES: usize = 1024 * HOLDER_RECORD_BYTES;

fn specialize(cursor: &mut InstructionsCursor<'_>, constants: &HashMap<String, i32>) {
    while let Some((value, block)) = cursor.next_with(|instruction| {
        let value = match instruction {
            W::GlobalGet(name) => constants.get(name.as_str()).copied(),
            _ => None,
        };
        (value, instruction.is_block_type())
    }) {
        if let Some(value) = value {
            cursor.replace_current(vec![W::I32Const(value)]);
        }
        if block {
            let mut arms = cursor.enter_block().unwrap();
            while arms.next(cursor) {
                specialize(cursor, constants);
            }
            cursor.exit_block();
        }
    }
}

/// Where a linked script unit's names live.
pub(crate) const UNIT_NAMES: [&str; 4] = [
    "$fs_unit_names",
    "$fs_unit_data_start",
    "$fs_unit_index_offset",
    "$fs_unit_index_size",
];

/// These options are fixed when generating the module. Expose their values to
/// the engine so it can remove disabled paths and fold index-table addresses.
pub(crate) fn specialize_configuration(module: &mut WatModule) -> Result<()> {
    let mut constants = HashMap::new();
    for name in [
        "$fs_lookup_cache_enabled",
        "$fs_string_index_offset",
        "$fs_string_index_size",
        "$fs_small_index_offset",
        "$fs_property_slots_offset",
        "$fs_variable_slots_offset",
        "$fs_global_reads_offset",
        "$fs_chain_cache_offset",
        "$fs_holder_cache_offset",
        "$fs_string_concat_enabled",
        "$fs_compact_properties_enabled",
    ] {
        let global = module
            .globals
            .get(name)
            .context("missing lookup configuration")?;
        ensure!(!global.mutable, "lookup configuration must be immutable");
        let [W::I32Const(value)] = global.init.as_slice() else {
            anyhow::bail!("lookup configuration must be a constant");
        };
        constants.insert(name.to_owned(), *value);
    }
    // A separately compiled runtime registers its script unit's names at run
    // time; a whole module has none. A module that cannot create realms has
    // one realm (src/realms.rs).
    for name in UNIT_NAMES.iter().chain(&crate::realms::SINGLE_REALM_CONSTANTS) {
        let global = module.globals.get(*name).context("missing unit names")?;
        if !global.mutable {
            let [W::I32Const(value)] = global.init.as_slice() else {
                anyhow::bail!("unit names must be a constant");
            };
            constants.insert((*name).to_owned(), *value);
        }
    }
    let keys = module.function_keys();
    let mut cursor = module.cursor();
    for key in keys {
        cursor.set_current_function_by_key(key)?;
        specialize(&mut cursor, &constants);
    }
    Ok(())
}

/// Keep static data and mutable slot caches away from runtime scratch memory.
/// Preserve at least the original 35,536 bytes of available scratch memory.
pub(crate) fn reserve_scratch(module: &mut WatModule) -> Result<()> {
    let start = module.data_offset.max(30_000);
    let end = start
        .checked_add(crate::units::SCRATCH_BYTES)
        .context("scratch overflow")?;
    let pages = i32::try_from(end.div_ceil(65_536))?;
    module
        .globals
        .get_mut("$free_memory_offset")
        .context("missing scratch pointer")?
        .init = vec![W::I32Const(i32::try_from(start)?)];
    // Independently linked scripts can evaluate code before any program
    // unit has set its own scratch reservation. Keep staging inside the
    // runtime image's reservation until a unit replaces both bounds.
    if let Some(limit) = module.globals.get_mut("$fs_scratch_end") {
        limit.init = vec![W::I32Const(i32::try_from(end)?)];
    }
    let (minimum, maximum) = module
        .memories
        .get_mut(tarnik_ast::NameText::new("$memory"))
        .context("missing memory")?;
    ensure!(
        maximum.is_none_or(|max| max >= pages),
        "scratch exceeds memory maximum"
    );
    *minimum = (*minimum).max(pages);
    Ok(())
}

#[cfg(test)]
mod tests {
    /// Wasmtime never inlines a callee over 250 CLIF values, and nothing else
    /// reports one that grows past it. Weigh the leaf's operations by what
    /// they translate to (a cast about 20 values, a checked array read 17, a
    /// field or cell load 5).
    #[test]
    fn tier_read_leaf_stays_inlinable() {
        let weight = |body: &str| body.split([' ', '(', ')', '\n']).map(|op| match op {
            "br_on_cast" | "ref.test" => 20,
            "array.get" => 17,
            "call" | "return_call" | "struct.get" | "i32.load" | "global.get" => 5,
            "br_on_null" | "br_on_non_null" => 2,
            op if op.starts_with("i32.") || op.starts_with("i64.") => 1,
            _ => 0,
        }).sum::<usize>();
        let leaf = weight(super::COMPACT_READ);
        assert!((60..=130).contains(&leaf), "read leaf weighs {leaf}");
        assert!(!super::COMPACT_READ.contains(";;"), "flat_body joins lines");
    }

    #[test]
    fn loop_property_sites_preserve_statement_splitting() {
        use super::{W, inline_loop_list};
        use tarnik_ast::{WatFunction, WatModule};

        let body = || W::r#loop("$loop", vec![
            W::ref_null_any(), W::i32_const(16), W::i32_const(32),
            W::call("$fs_read_named_property_at"), W::drop(),
            W::ref_null_any(), W::i32_const(16), W::ref_null_any(), W::i32_const(48),
            W::call("$set_property_value_at"),
        ]);
        let mut ordinary = vec![body()];
        assert_eq!(inline_loop_list(&mut ordinary, false), (1, 1));

        let mut marked = vec![W::block(jawsm::SPLIT_BLOCK_LABEL, Default::default(), vec![body()])];
        assert_eq!(inline_loop_list(&mut marked, false), (0, 0));
        let mut function = WatFunction::new("large");
        function.set_body(marked);
        let mut module = WatModule::new();
        module.add_function(function);
        let stats = crate::function_splitting::split(&mut module).unwrap();
        assert_eq!((stats.chunks, stats.kept_inline), (1, 0));
    }

    /// Resolve all symbolic calls (including raw WAT) in both encoders.
    /// A custom target can lower checked TS itself or translate its emitted JS.
    #[test]
    fn custom_target_site_helpers_resolve() {
        use crate::{JavascriptOptions, target};
        target::on_compiler_thread("custom-target-property-sites", |compiler| {
            let ts = compiler.check_typescript(
                "class Counter { n: number = 1; step(): number { return ++this.n; } } new Counter().step();",
                target::SCRIPT_DECLARATIONS,
            )?;
            let js = ts.javascript()?;
            let hints = ts.type_hints();
            let sources = [js.as_str()];
            for scripts in [false, true] {
                for install in [false, true] {
                    for text in [false, true] {
                        for lookups in [false, true] {
                            let opt = JavascriptOptions { optimize_lookups: lookups, ..Default::default() };
                            let mut t = if scripts {
                                compiler.translate(target::Scripts::new(&sources).hints(0, &hints).options(opt))?
                            } else {
                                compiler.translate_without_scripts(opt)?
                            };
                            if install {
                                t.install_runtime()?;
                                if text && lookups {
                                    // A target may keep a subset of the installed helpers.
                                    t.module().retain_functions(|f| f.name != "fs_read_prototype_site");
                                }
                            }
                            let result = if text {
                                t.finish_with_text(|wat| {
                                    let end = wat.rfind(')').unwrap();
                                    wat.insert_str(end, "(func (export \"step_count\") (param i32) (result i32) local.get 0)\n");
                                    Ok(())
                                })
                            } else { t.finish() };
                            let artifact = result.unwrap_or_else(|e| panic!(
                                "scripts={scripts}, install_runtime={install}, text={text}, lookups={lookups}: {e:#}"));
                            wasmtime::Module::validate(crate::units::testing::engine(), &artifact.wasm).unwrap();
                        }
                    }
                }
            }
            Ok(())
        }).unwrap();
    }

    #[test]
    fn library_site_helpers_resolve() {
        use crate::{JavascriptOptions, WebLinking};
        let engine = crate::units::testing::engine();
        let validate = |artifact: crate::Artifact| {
            wasmtime::Module::validate(engine, &artifact.wasm).unwrap();
        };
        let js = "function size(a) { return a.slice(1).length; } console.log(size([1, 2]));";
        validate(crate::compile_javascript(js).unwrap());
        for options in [
            JavascriptOptions::UNOPTIMIZED,
            JavascriptOptions { optimize_function_tables: false, web_linking: WebLinking::Conservative, ..Default::default() },
            JavascriptOptions { optimize_call_arguments: false, web_linking: WebLinking::All, ..Default::default() },
        ] {
            validate(crate::compile_javascript_with_options(js, options).unwrap());
        }
        let source = "function count(x: number): number { return x + 1; } console.log(count(3));";
        let comparison = crate::compile(source).unwrap();
        for artifact in [comparison.typed, comparison.scalar, comparison.baseline] { validate(artifact); }
        validate(crate::compile_native(source).unwrap());
        validate(crate::compile_native_linked(source).unwrap());
        let entries = crate::StatefulEntrypoints { setup: "setup", step: "step", inspect: "inspect" };
        let stateful = crate::compile_stateful(
            "type S = { a: Float64Array }; function setup(): S { return { a: new Float64Array(2) }; }
             function step(s: S): number { s.a[0] = 1; return 0; }
             function inspect(s: S, i: number): number { return s.a[0]; }", entries,
        ).unwrap();
        validate(stateful.typed);
        validate(stateful.scalar);
        #[cfg(feature = "http")]
        validate(crate::http::compile_http(js).unwrap());
    }

    #[test]
    fn lazy_name_index_headroom_is_bounded_and_preserves_empty_slots() {
        for count in [0, 1, 32, 128, 255, 256, 4095, 4096, 4097] {
            let names: Vec<_> = (0..count).map(|i| ((i + 1) * 4, (i as u16).to_le_bytes().to_vec())).collect();
            let compact = super::string_index(&names).unwrap();
            let lazy = super::lazy_string_index(&names).unwrap();
            assert_eq!(compact.len(), count.max(1) * 16);
            let room = if count >= super::LAZY_INDEX_MIN_NAMES { count.min(4096) } else { 0 };
            assert_eq!(lazy.len() - compact.len(), room * 16);
            if room == 0 { assert_eq!(lazy, compact, "small/unused layouts remain identical"); }
            assert!(lazy.len() - compact.len() <= 65_536);
            assert_eq!(lazy.chunks_exact(8).filter(|entry| entry[..4] != [0; 4]).count(), count);
        }
        assert!(super::lazy_string_index(&[(4, vec![0])]).is_err());
        assert!(super::string_index_with_room([].iter(), 0, usize::MAX).is_err());
    }

    /// Exercise the engine-owned lexical-name proof used by native scripts.
    /// Annex B's block function `j` shares a global var symbol; top-level
    /// destructuring assignment `z` creates no binding. Neither is a lexical
    /// catalog entry (lazy selection handles block functions separately).
    fn nested(source: &str) -> Option<Vec<String>> {
        let catalog = crate::function_catalog::FunctionCatalog::parse(source).unwrap();
        if catalog.scopes.iter().any(|scope| scope.dynamic) { return None; }
        let mut names: Vec<_> = catalog.non_global_names().map(str::to_owned).collect();
        names.sort();
        names.dedup();
        Some(names)
    }

    #[test]
    fn catalog_non_global_names_count_lexical_bindings() {
        assert_eq!(
            nested(
                "var a = 1; let b = 2; const c = 3; function d(e) { var f; let g; }
                 { let h; var i; function j() {} } for (let k of []) {} for (var l in {}) {}
                 if (a) { const m = 1; } try {} catch (n) {} class O {} var p = function q() {};
                 var r = () => { var s; }; var { t, u: [v] } = {}; label: { let w; }
                 x = 1; y++; [z] = [1]; var o2 = { aa, bb() { var cc; } };"
            )
            .unwrap(),
            ["O", "cc", "e", "f", "g", "h", "k", "m", "n", "q", "s", "w"]
        );
        assert_eq!(nested("with ({}) {}"), None);
        assert_eq!(nested("function f() { eval('1'); }"), None);
        assert_eq!(nested("(0, eval)('1'); var e = eval;"), Some(vec![]));
    }

    #[test]
    fn reverse_table_sorts_offsets_stably_and_rejects_invalid_input() {
        let data = vec![(12, vec![65, 0]), (4, vec![]), (4, vec![66, 0])];
        let bytes = super::ordered_names(&data).unwrap();
        let words: Vec<_> = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| i32::from_le_bytes(*b))
            .collect();
        assert_eq!(words, [3, 4, 0, 4, 1, 12, 1]);
        assert!(super::ordered_names(&[(4, vec![1])]).is_err());
    }

    #[test]
    fn aligned_name_sets_reuse_strings_after_warmup_and_collection() {
        let strides = [4, 8, 16, 20, 28, 32, 40, 64, 128, 512, 1024];
        // End the directive prologue: these must be emitted string expressions.
        let mut source = String::from("0;\n");
        for (group, stride) in strides.iter().enumerate() {
            for i in 0..32 {
                let id = group * 32 + i;
                let name = char::from_u32(0xe000 + id as u32).unwrap();
                source.push_str(&format!("'{name}';\n"));
                if *stride > 4 {
                    let pad = char::from_u32(0xf000 + id as u32).unwrap().to_string().repeat((stride - 4) / 2);
                    source.push_str(&format!("'{pad}';\n"));
                }
            }
        }
        let mut wat = crate::compile_javascript(&source).unwrap().wat;
        wat.insert_str(wat.rfind(')').unwrap(), r#"
            (global $dispersion_keys (mut (ref null $I32Array)) (ref.null $I32Array))
            (global $dispersion_values (mut (ref null $StringArray)) (ref.null $StringArray))
            (func (export "warm_stride") (param $first i32) (param $stride i32)
                (local $i i32) (local $n i32) (local $entry i32) (local $key i32) (local $previous i32)
                i32.const 32 array.new_default $I32Array global.set $dispersion_keys
                ref.null $String i32.const 32 array.new $StringArray global.set $dispersion_values
                block $done loop $next
                    local.get $i global.get $data_offsets_offset i32.load i32.ge_u br_if $done
                    global.get $data_offsets_offset i32.const 4 i32.add local.get $i i32.const 3 i32.shl i32.add local.set $entry
                    local.get $entry i32.load local.set $key
                    local.get $entry i32.load offset=4 i32.const 1 i32.eq
                    if
                        local.get $key i32.load16_u local.get $first i32.sub i32.const 32 i32.lt_u
                        if
                            local.get $n
                            if local.get $key local.get $previous i32.sub local.get $stride i32.ne if unreachable end end
                            local.get $key local.set $previous
                            global.get $dispersion_keys local.get $n local.get $key array.set $I32Array
                            global.get $dispersion_values local.get $n local.get $key call $offset_to_string array.set $StringArray
                            local.get $n i32.const 1 i32.add local.set $n
                        end
                    end
                    local.get $i i32.const 1 i32.add local.set $i br $next
                end end
                local.get $n i32.const 32 i32.ne if unreachable end)
            (func (export "probe_stride") (local $round i32) (local $i i32)
                loop $rounds
                    i32.const 0 local.set $i
                    loop $next
                        global.get $dispersion_keys local.get $i array.get $I32Array call $offset_to_string
                        global.get $dispersion_values local.get $i array.get $StringArray
                        ref.eq i32.eqz if unreachable end
                        local.get $i i32.const 1 i32.add local.tee $i i32.const 32 i32.lt_u br_if $next
                    end
                    local.get $round i32.const 1 i32.add local.tee $round i32.const 64 i32.lt_u br_if $rounds
                end)
        "#);
        let engine = crate::host::engine(false).unwrap();
        let module = wasmtime::Module::new(&engine, wat::parse_str(wat).unwrap()).unwrap();
        let (mut store, instance) = crate::host::initialize(&engine, &module, false).unwrap();
        let warm = instance.get_typed_func::<(i32, i32), ()>(&mut store, "warm_stride").unwrap();
        let probe = instance.get_typed_func::<(), ()>(&mut store, "probe_stride").unwrap();
        for (group, stride) in strides.into_iter().enumerate() {
            warm.call(&mut store, (0xe000 + group as i32 * 32, stride as i32)).unwrap();
            store.gc(None).unwrap();
            let before = store.gc_heap_allocated_bytes();
            probe.call(&mut store, ()).unwrap_or_else(|error| panic!("stride={stride}: {error:#}"));
            assert_eq!(store.gc_heap_allocated_bytes(), before, "stride={stride}");
        }
    }

    #[test]
    fn alternating_colliding_names_do_not_reallocate_after_warmup_or_gc() {
        let source: String = (0..300)
            .map(|i| format!("'cache_collision_{i}';\n"))
            .collect();
        let mut wat = crate::compile_javascript(&source).unwrap().wat;
        wat.insert_str(
            wat.rfind(')').unwrap(),
            r#"
            (global $test_name_a (mut i32) (i32.const 0))
            (global $test_name_b (mut i32) (i32.const 0))
            (global $test_string_a (mut (ref null $String)) (ref.null $String))
            (global $test_string_b (mut (ref null $String)) (ref.null $String))
            ;; Choose two distinct short names that collided in the old cache.
            ;; This exercises actual compiled offsets, including module setup.
            (func $test_old_bucket (param $offset i32) (result i32)
                local.get $offset i32.const 2 i32.shr_u
                local.get $offset i32.const 10 i32.shr_u i32.xor
                i32.const 127 i32.and)
            (func (export "warm") (local $i i32) (local $j i32)
                (local $a i32) (local $b i32) (local $entry i32) (local $count i32)
                global.get $data_offsets_offset i32.load local.set $count
                loop $outer
                    global.get $data_offsets_offset local.get $i i32.const 3 i32.shl
                    i32.add i32.const 4 i32.add local.tee $entry i32.load local.set $a
                    local.get $entry i32.load offset=4 i32.const 64 i32.le_u
                    if
                        local.get $i i32.const 1 i32.add local.set $j
                        block $next loop $inner
                            local.get $j local.get $count i32.ge_u br_if $next
                            global.get $data_offsets_offset local.get $j i32.const 3 i32.shl
                            i32.add i32.const 4 i32.add local.tee $entry i32.load local.set $b
                            local.get $entry i32.load offset=4 i32.const 64 i32.le_u
                            local.get $a local.get $b i32.ne i32.and
                            if
                                local.get $a call $test_old_bucket
                                local.get $b call $test_old_bucket i32.eq
                                if
                                    local.get $a global.set $test_name_a
                                    local.get $b global.set $test_name_b
                                    local.get $a call $offset_to_string global.set $test_string_a
                                    local.get $b call $offset_to_string global.set $test_string_b
                                    return
                                end
                            end
                            local.get $j i32.const 1 i32.add local.set $j br $inner
                        end end
                    end
                    local.get $i i32.const 1 i32.add local.tee $i
                    local.get $count i32.lt_u br_if $outer
                end
                unreachable)
            (func (export "probe") (local $i i32)
                loop $next
                    global.get $test_name_a call $offset_to_string
                    global.get $test_string_a ref.eq i32.eqz if unreachable end
                    global.get $test_name_b call $offset_to_string
                    global.get $test_string_b ref.eq i32.eqz if unreachable end
                    local.get $i i32.const 1 i32.add local.tee $i
                    i32.const 1024 i32.lt_u br_if $next
                end)
        "#,
        );
        let engine = crate::host::engine(false).unwrap();
        let module = wasmtime::Module::new(&engine, wat::parse_str(wat).unwrap()).unwrap();
        let (mut store, instance) = crate::host::initialize(&engine, &module, false).unwrap();
        instance
            .get_typed_func::<(), ()>(&mut store, "warm")
            .unwrap()
            .call(&mut store, ())
            .unwrap();
        let probe = instance
            .get_typed_func::<(), ()>(&mut store, "probe")
            .unwrap();
        for _ in 0..2 {
            store.gc(None).unwrap();
            let before = store.gc_heap_allocated_bytes();
            probe.call(&mut store, ()).unwrap();
            assert_eq!(store.gc_heap_allocated_bytes(), before);
        }
    }

    #[test]
    fn static_string_keys_compare_every_unit_and_return_the_canonical_name() {
        // Two names that share their first half, so a comparison of only
        // the first half confuses them, and a literal's text written
        // elsewhere in memory (not at its canonical offset).
        let source = "var first = 'abcdWXYZ', second = 'abcdQRST'; print(first + second);";
        let probe = |text: &str| -> (i32, i32) {
            let mut results = Vec::new();
            for optimize_lookups in [false, true] {
                let artifact = crate::compile_javascript_with_options(
                    source,
                    crate::JavascriptOptions { optimize_lookups, ..Default::default() },
                )
                .unwrap();
                let units: Vec<u16> = text.encode_utf16().collect();
                let mut stores = String::new();
                for (index, unit) in units.iter().enumerate() {
                    stores.push_str(&format!(
                        "global.get $free_memory_offset i32.const {} i32.add i32.const {unit} i32.store16\n",
                        index * 2
                    ));
                }
                let mut wat = artifact.wat;
                wat.insert_str(wat.rfind(')').unwrap(), &format!(r#"
                    (func (export "probe") (result i32 i32)
                        {stores}
                        global.get $free_memory_offset i32.const {length} call $new_static_string
                        call $get_data_offset_static_str
                        global.get $free_memory_offset i32.const {length} call $fs_memory_utf16_string
                        call $get_data_offset_str
                    )
                "#, length = units.len()));
                let engine = crate::host::engine(false).unwrap();
                let module = wasmtime::Module::new(&engine, wat::parse_str(wat).unwrap()).unwrap();
                let (mut store, instance) = crate::host::initialize(&engine, &module, false).unwrap();
                let run = instance.get_typed_func::<(), (i32, i32)>(&mut store, "probe").unwrap();
                let (from_literal, from_string) = run.call(&mut store, ()).unwrap();
                // A literal finds the same key as a String with its text.
                assert_eq!(from_literal, from_string, "{text}, lookups={optimize_lookups}");
                results.push(from_literal);
            }
            assert_eq!(results[0], results[1], "{text}: both configurations agree");
            (results[0], results[1])
        };
        let (second, _) = probe("abcdQRST");
        assert!(second > 0, "a name's text is found wherever it is stored");
        let (first, _) = probe("abcdWXYZ");
        assert!(first > 0 && first != second, "names that share a first half stay distinct");
        assert_eq!(probe("abcdQRSU").0, 0, "a different second half is not a name");
    }

    #[test]
    fn name_cache_preserves_utf16_and_bounds_retention_across_collection() {
        // More names than slots, including long names that must not be cached.
        // Access the runtime helper directly to check unknown offsets, content,
        // cache hits and post-GC validity independently of JS enumeration.
        let mut source = String::new();
        for i in 0..300 {
            source.push_str(&format!(
                "'key_{i}_é😀{}';\n",
                if i % 3 == 0 {
                    "z".repeat(100)
                } else {
                    String::new()
                }
            ));
        }
        for optimize_lookups in [false, true] {
            let artifact = crate::compile_javascript_with_options(
                &source,
                crate::JavascriptOptions {
                    optimize_lookups,
                    ..Default::default()
                },
            )
            .unwrap();
            let mut wat = artifact.wat;
            wat.insert_str(wat.rfind(')').unwrap(), &format!(r#"
                (func (export "names") (local $i i32) (local $entry i32) (local $offset i32)
                    (local $length i32) (local $j i32) (local $s (ref null $String))
                    i32.const -1 call $offset_to_string ref.is_null i32.eqz if unreachable end
                    loop $next
                        global.get $data_offsets_offset i32.const 4 i32.add
                        local.get $i i32.const 3 i32.shl i32.add local.tee $entry
                        i32.load local.tee $offset call $offset_to_string local.set $s
                        local.get $entry i32.load offset=4 local.set $length
                        local.get $s struct.get $String $length local.get $length i32.ne if unreachable end
                        i32.const 0 local.set $j
                        block $done loop $chars
                            local.get $j local.get $length i32.ge_u br_if $done
                            local.get $s ref.as_non_null local.get $j call $fs_string_code
                            local.get $offset local.get $j i32.const 1 i32.shl i32.add i32.load16_u
                            i32.ne if unreachable end
                            local.get $j i32.const 1 i32.add local.set $j br $chars
                        end end
                        local.get $offset call $offset_to_string local.get $s ref.eq
                        local.get $length i32.const 64 i32.le_u i32.const {enabled} i32.and
                        i32.ne if unreachable end
                        local.get $i i32.const 1 i32.add local.tee $i
                        global.get $data_offsets_offset i32.load i32.lt_u br_if $next
                    end
                )
            "#, enabled=i32::from(optimize_lookups)));
            let engine = crate::host::engine(false).unwrap();
            let module = wasmtime::Module::new(&engine, wat::parse_str(wat).unwrap()).unwrap();
            let (mut store, instance) = crate::host::initialize(&engine, &module, false).unwrap();
            store.gc(None).unwrap();
            let before = store.gc_heap_allocated_bytes();
            let run = instance
                .get_typed_func::<(), ()>(&mut store, "names")
                .unwrap();
            run.call(&mut store, ()).unwrap();
            store.gc(None).unwrap();
            let retained = store.gc_heap_allocated_bytes();
            assert!(retained <= before + 46 * 1024);
            run.call(&mut store, ()).unwrap();
            store.gc(None).unwrap();
            assert_eq!(store.gc_heap_allocated_bytes(), retained);
        }
    }
}
