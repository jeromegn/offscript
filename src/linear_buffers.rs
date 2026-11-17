//! Raw memory operations for large ArrayBuffers held in the runtime's linear
//! memory (`LinearBytes`, docs/memory.md): they replace the stubs that
//! `vendor/jawsm/src/wasm.rs` declares, since the `wasm!` language has no
//! 64-bit, bulk or `memory.grow` memory operations. All act on memory 0, the
//! runtime's `memory`.
use anyhow::{Context, Result};
use tarnik_ast::{Signature, WasmType as T, WatInstruction as W, WatModule};

fn replace(module: &mut WatModule, name: &str, params: &[(&str, T)], result: Option<T>, body: &str) -> Result<()> {
    let mut function = tarnik_ast::WatFunction::new(name);
    for (param, ty) in params {
        function.add_param(*param, ty);
    }
    if let Some(ty) = result {
        function.add_result(ty);
    }
    function.add_instruction(W::Identifier(crate::allocator::flat_body(body)));
    module
        .get_function_mut(name)
        .with_context(|| format!("missing linear buffer stub {name}"))?
        .replace(function);
    Ok(())
}

/// A view's element as an f64 from the i32 in `$word` (4-byte kinds).
const WORD_NUMBER: &str = "local.get $flags i32.const 64 i32.and
     if local.get $word f32.reinterpret_i32 f64.promote_f32 return end
     local.get $flags i32.const 2 i32.and
     if local.get $word f64.convert_i32_s return end
     local.get $word f64.convert_i32_u return";

/// Test the immediate hole sentinel in a boxed Array cell. Cast branches
/// keep the successful i31 reference; heap objects and undefined need no
/// second null/tag check or helper result materialization. The trailing nop
/// keeps a following branch off a new legacy-EH formatter line; it emits no
/// native instruction.
pub(crate) const BOXED_HOLE_TEST: &str = "block $fs_boxed_hole (param anyref) (result i32)
    block $fs_boxed_i31 (param anyref) (result (ref i31))
      br_on_cast $fs_boxed_i31 anyref (ref i31)
      drop i32.const 0 br $fs_boxed_hole
    end
    i31.get_u i32.const 3 i32.eq
  end nop";

/// The fixed-length element paths of `fs_typedarray_get_f64_slow` and
/// `fs_typedarray_set_f64_slow` (non-BigInt kinds; callers rule BigInt out),
/// each storage tested once: linear storage of every element size but
/// binary16, one-byte views of byte storage, 4-byte views of 4-byte storage,
/// and the Float64Array cases of `fs_typedarray_get_f64`/`_set_f64` (8-byte
/// storage, and SharedArrayBuffers, whose fixed-length views stay in
/// bounds), so the runtime's unhinted element paths call these directly.
/// ExternalBytes uses the same validated prefix before entering its memory
/// accessor. Other mixed storage, detached, length-tracking and out-of-range
/// accesses keep the general function, unchanged.
fn element_paths(module: &mut WatModule) -> Result<()> {
    let view = T::r#ref("$Uint8ArrayRecord");
    let locals = [
        ("$flags", T::I32),
        ("$i", T::I32),
        ("$offset", T::I32),
        ("$length", T::I32),
        ("$base", T::I32),
        ("$word", T::I32),
        ("$storage", T::Anyref),
        ("$bytes", T::ref_null("$ArrayBufferBytes")),
        ("$bits", T::I64),
        ("$external", T::ref_null("$ExternalBytes")),
    ];
    // Shared prefix: flags, an exact signed-i32 index, an ArrayBufferRecord's
    // storage, and the view's offset and length. Every storage path bounds the
    // index with ge_u against a byte/element length below 2^31. That also rejects
    // negative indices (including i32::MIN) without a separate sign test. The
    // signed saturating conversion avoids unsigned conversion's x86 split at
    // 2^31; its round-trip rejects NaN, fractions and values outside i32 range.
    let prefix = |shared: &str| "local.get $view struct.get $Uint8ArrayRecord $length_tracking local.set $flags
        local.get $flags i32.const 1 i32.and br_if $fs_slow
        local.get $index i32.trunc_sat_f64_s local.tee $i f64.convert_i32_s local.get $index f64.ne br_if $fs_slow
        (block $fs_record (result (ref $ArrayBufferRecord))
          local.get $view struct.get $Uint8ArrayRecord $owner br_on_non_null $fs_record
          local.get $view struct.get $Uint8ArrayRecord $buffer struct.get $Object $value local.set $storage
          local.get $flags i32.const 128 i32.and i32.eqz br_if $fs_slow
          (block $fs_shared (result (ref $SharedArrayBufferRecord))
            local.get $storage br_on_cast $fs_shared anyref (ref $SharedArrayBufferRecord)
            drop br $fs_slow)
          struct.get $SharedArrayBufferRecord $base
          local.get $view struct.get $Uint8ArrayRecord $byte_offset i32.add local.set $base
          local.get $i local.get $view struct.get $Uint8ArrayRecord $byte_length i32.const 3 i32.shr_u i32.ge_u br_if $fs_slow
          {shared})
        struct.get $ArrayBufferRecord $storage local.set $storage
        local.get $view struct.get $Uint8ArrayRecord $byte_offset local.set $offset
        local.get $view struct.get $Uint8ArrayRecord $byte_length local.set $length".replace("{shared}", shared);
    let get_prefix = prefix(
        "local.get $flags i32.const 12 i32.shr_u local.get $base local.get $i i32.const 3 i32.shl i32.add i64.const 0 i64.const 0
         call $fs_shared_op f64.reinterpret_i64 return",
    );
    let set_prefix = prefix(
        "local.get $flags i32.const 12 i32.shr_u i32.const 4 i32.add local.get $base local.get $i i32.const 3 i32.shl i32.add
         local.get $value i64.reinterpret_f64 i64.const 0 call $fs_shared_op drop return",
    );
    // Dispatch GC storage by the view kind before testing its backing type.
    // Byte/quad views avoid failed wide-storage casts; reinterpreted storage
    // still has to match, otherwise the unchanged general path handles it.
    // Float64Array views of 8-byte storage (`new Float64Array(n)`).
    let words = |access: &str| {
        format!(
            "(block $fs_words_other
          local.get $flags i32.const 128 i32.and i32.eqz br_if $fs_words_other
          (block $fs_words (result (ref $I64Array))
            local.get $storage br_on_cast $fs_words anyref (ref $I64Array)
            drop br $fs_external_fallback)
          local.get $i local.get $length i32.const 3 i32.shr_u i32.ge_u br_if $fs_slow
          local.get $offset i32.const 3 i32.shr_u local.get $i i32.add {access})"
        )
    };
    let get_words = words("array.get $I64Array f64.reinterpret_i64 return");
    let set_words = words("local.get $value i64.reinterpret_f64 array.set $I64Array return");
    // Storage over another module's memory (ExternalBytes,
    // docs/typedarray-storage.md), tested after every runtime-owned storage:
    // one call_indirect into the memory's accessor block (load at `base`,
    // store at `base + 1`). Such a buffer is fixed-length and attached while
    // its storage is ExternalBytes (detaching replaces the storage), and the
    // fixed view's extent is checked against the live storage length as well
    // (resizable memory views can become out of bounds). Kinds as in the
    // linear block.
    let external = |byte: &str, word: &str, wide: &str, half: &str| {
        format!(
            "(block $fs_external (result (ref $ExternalBytes))
          local.get $storage br_on_cast $fs_external anyref (ref $ExternalBytes)
          drop br $fs_slow)
        local.tee $external struct.get $ExternalBytes $length
        local.get $offset local.get $length i32.add i32.lt_u br_if $fs_slow
        local.get $external ref.as_non_null struct.get $ExternalBytes $base local.set $base
        local.get $flags i32.const 776 i32.and br_if $fs_slow
        local.get $flags i32.const 2032 i32.and i32.eqz
        if
          local.get $i local.get $length i32.ge_u br_if $fs_slow
          local.get $offset local.get $i i32.add i32.const 1 {byte}
        end
        local.get $flags i32.const 96 i32.and
        if
          local.get $i local.get $length i32.const 2 i32.shr_u i32.ge_u br_if $fs_slow
          local.get $offset local.get $i i32.const 2 i32.shl i32.add i32.const 4 {word}
        end
        local.get $flags i32.const 128 i32.and
        if
          local.get $i local.get $length i32.const 3 i32.shr_u i32.ge_u br_if $fs_slow
          local.get $offset local.get $i i32.const 3 i32.shl i32.add i32.const 8 {wide}
        end
        local.get $i local.get $length i32.const 1 i32.shr_u i32.ge_u br_if $fs_slow
        local.get $offset local.get $i i32.const 1 i32.shl i32.add i32.const 2 {half}"
        )
    };
    let load = "local.get $base call_indirect $fs_external_table (type $ExternalLoad)";
    let get_external = external(
        &format!("{load} i32.wrap_i64 local.set $word
          local.get $flags i32.const 2 i32.and
          if local.get $word i32.const 24 i32.shl i32.const 24 i32.shr_s f64.convert_i32_s return end
          local.get $word f64.convert_i32_u return"),
        &format!("{load} i32.wrap_i64 local.set $word {WORD_NUMBER}"),
        &format!("{load} f64.reinterpret_i64 return"),
        // Two-byte kinds, binary16 included.
        &format!("{load} local.get $flags call $fs_typedarray_bits_number return"),
    );
    let store = "local.get $base i32.const 1 i32.add call_indirect $fs_external_table (type $ExternalStore) return";
    let (integer_bits, byte_bits, word_bits) = store_number_bits();
    let set_external = external(
        &format!("{byte_bits} i64.extend_i32_u {store}"),
        &format!("{word_bits} i64.extend_i32_u {store}"),
        &format!("local.get $value i64.reinterpret_f64 {store}"),
        &format!("local.get $flags i32.const 1024 i32.and
          if (result i64) local.get $value local.get $flags call $fs_typedarray_number_bits
          else {integer_bits} i64.extend_i32_u end {store}"),
    );
    // Multi-byte views of byte storage (a `new ArrayBuffer` below the linear
    // threshold, read through another kind): the element's bytes, little
    // endian. View offsets are element-aligned and the caller checked the
    // view's extent against the bytes. Kinds as in the linear block.
    let byte_at = |k: u32| format!("local.get $bytes local.get $base{} array.get_u $ArrayBufferBytes", if k == 0 { String::new() } else { format!(" i32.const {k} i32.add") });
    let word_at = |first: u32| format!("{} {} i32.const 8 i32.shl i32.or {} i32.const 16 i32.shl i32.or {} i32.const 24 i32.shl i32.or",
        byte_at(first), byte_at(first + 1), byte_at(first + 2), byte_at(first + 3));
    let put_at = |k: u32, value: &str| format!("local.get $bytes local.get $base{} {value} array.set $ArrayBufferBytes",
        if k == 0 { String::new() } else { format!(" i32.const {k} i32.add") });
    let wide_bytes = |four: &str, eight: &str, two: &str| format!(
        "local.get $flags i32.const 776 i32.and br_if $fs_slow
          local.get $flags i32.const 96 i32.and
          if
            local.get $i local.get $length i32.const 2 i32.shr_u i32.ge_u br_if $fs_slow
            local.get $offset local.get $i i32.const 2 i32.shl i32.add local.set $base
            {four}
          end
          local.get $flags i32.const 128 i32.and
          if
            local.get $i local.get $length i32.const 3 i32.shr_u i32.ge_u br_if $fs_slow
            local.get $offset local.get $i i32.const 3 i32.shl i32.add local.set $base
            {eight}
          end
          local.get $i local.get $length i32.const 1 i32.shr_u i32.ge_u br_if $fs_slow
          local.get $offset local.get $i i32.const 1 i32.shl i32.add local.set $base
          {two}");
    let get_bytes_wide = wide_bytes(
        &format!("{} local.set $word {WORD_NUMBER}", word_at(0)),
        &format!("{} i64.extend_i32_u {} i64.extend_i32_u i64.const 32 i64.shl i64.or f64.reinterpret_i64 return", word_at(0), word_at(4)),
        &format!("{} {} i32.const 8 i32.shl i32.or local.set $word
            local.get $flags i32.const 1024 i32.and
            if local.get $word i64.extend_i32_u local.get $flags call $fs_typedarray_bits_number return end
            local.get $flags i32.const 2 i32.and
            if local.get $word i32.const 16 i32.shl i32.const 16 i32.shr_s f64.convert_i32_s return end
            local.get $word f64.convert_i32_u return", byte_at(0), byte_at(1)),
    );
    let word_put = |first: u32| (0..4).map(|k| put_at(first + k, &format!("local.get $word{}", if k == 0 { String::new() } else { format!(" i32.const {} i32.shr_u", 8 * k) }))).collect::<Vec<_>>().join(" ");
    let set_bytes_wide = wide_bytes(
        &format!("{word_bits} local.set $word {} return", word_put(0)),
        &format!("local.get $value i64.reinterpret_f64 local.tee $bits i32.wrap_i64 local.set $word {}
            local.get $bits i64.const 32 i64.shr_u i32.wrap_i64 local.set $word {} return", word_put(0), word_put(4)),
        &format!("local.get $flags i32.const 1024 i32.and
            if (result i32) local.get $value local.get $flags call $fs_typedarray_number_bits i32.wrap_i64
            else {integer_bits} end local.set $word
            {} {} return", put_at(0, "local.get $word"), put_at(1, "local.get $word i32.const 8 i32.shr_u")),
    );
    // Construction bounds offset + byte_length by an i32-sized buffer.
    // That immutable extent cannot wrap, even after a resizable buffer shrinks.
    // Validate the entire fixed view with one unsigned end check; the element
    // bound below still rejects empty views and negative/saturated indices.
    let get = format!(
        "block $fs_slow
        {get_prefix}
        (block $fs_other
          (block $fs_linear (result (ref $LinearBytes))
            local.get $storage br_on_cast $fs_linear anyref (ref $LinearBytes)
            drop br $fs_other)
          struct.get $LinearBytes $address local.get $offset i32.add local.set $base
          local.get $flags i32.const 2032 i32.and i32.eqz
          if
            local.get $i local.get $length i32.ge_u br_if $fs_slow
            local.get $base local.get $i i32.add local.set $base
            local.get $flags i32.const 2 i32.and
            if local.get $base i32.load8_s f64.convert_i32_s return end
            local.get $base i32.load8_u f64.convert_i32_u return
          end
          local.get $flags i32.const 96 i32.and
          if
            local.get $i local.get $length i32.const 2 i32.shr_u i32.ge_u br_if $fs_slow
            local.get $base local.get $i i32.const 2 i32.shl i32.add i32.load local.set $word
            {WORD_NUMBER}
          end
          local.get $flags i32.const 128 i32.and
          if
            local.get $i local.get $length i32.const 3 i32.shr_u i32.ge_u br_if $fs_slow
            local.get $base local.get $i i32.const 3 i32.shl i32.add f64.load return
          end
          local.get $flags i32.const 1040 i32.and i32.const 16 i32.ne br_if $fs_slow
          local.get $i local.get $length i32.const 1 i32.shr_u i32.ge_u br_if $fs_slow
          local.get $base local.get $i i32.const 1 i32.shl i32.add local.set $base
          local.get $flags i32.const 2 i32.and
          if local.get $base i32.load16_s f64.convert_i32_s return end
          local.get $base i32.load16_u f64.convert_i32_u return)
        block $fs_external_fallback
        {get_words}
        (block $fs_bytes_other
          local.get $flags i32.const 96 i32.and i32.eqz br_if $fs_bytes_other
          (block $fs_quads (result (ref $I32Array))
            local.get $storage br_on_cast $fs_quads anyref (ref $I32Array)
            drop br $fs_external_fallback)
          local.get $i local.get $length i32.const 2 i32.shr_u i32.ge_u br_if $fs_slow
          local.get $offset i32.const 2 i32.shr_u local.get $i i32.add array.get $I32Array local.set $word
          {WORD_NUMBER})
        local.get $flags i32.const 2032 i32.and br_if $fs_slow
        (block $fs_bytes (result (ref $ArrayBufferBytes))
          local.get $storage br_on_cast $fs_bytes anyref (ref $ArrayBufferBytes)
          drop br $fs_external_fallback)
        local.tee $bytes array.len local.set $base
        local.get $offset local.get $length i32.add local.get $base i32.gt_u br_if $fs_slow
        local.get $i local.get $length i32.ge_u br_if $fs_slow
        local.get $offset local.get $i i32.add local.set $base
        local.get $flags i32.const 2 i32.and
        if
          local.get $bytes local.get $base array.get_s $ArrayBufferBytes f64.convert_i32_s return
        end
        local.get $bytes local.get $base array.get_u $ArrayBufferBytes f64.convert_i32_u return
        end
        {get_external}
        end
        local.get $view local.get $index return_call $fs_typedarray_get_f64_other"
    );
    // The storage branches already establish the element width. Keep the
    // integer conversion independent of flags so its uncommon fallback cannot
    // inline float/clamped/binary16 handling into every integer store.
    // Below 2^63, truncation preserves the low bits; the general conversion
    // handles NaN, infinities and larger magnitudes with the original modulo.
    let set = format!(
        "block $fs_slow
        {set_prefix}
        (block $fs_other
          (block $fs_linear (result (ref $LinearBytes))
            local.get $storage br_on_cast $fs_linear anyref (ref $LinearBytes)
            drop br $fs_other)
          struct.get $LinearBytes $address local.get $offset i32.add local.set $base
          local.get $flags i32.const 2032 i32.and i32.eqz
          if
            local.get $i local.get $length i32.ge_u br_if $fs_slow
            local.get $base local.get $i i32.add {byte_bits} i32.store8 return
          end
          local.get $flags i32.const 96 i32.and
          if
            local.get $i local.get $length i32.const 2 i32.shr_u i32.ge_u br_if $fs_slow
            local.get $base local.get $i i32.const 2 i32.shl i32.add {word_bits} i32.store return
          end
          local.get $flags i32.const 128 i32.and
          if
            local.get $i local.get $length i32.const 3 i32.shr_u i32.ge_u br_if $fs_slow
            local.get $base local.get $i i32.const 3 i32.shl i32.add local.get $value f64.store return
          end
          local.get $flags i32.const 1040 i32.and i32.const 16 i32.ne br_if $fs_slow
          local.get $i local.get $length i32.const 1 i32.shr_u i32.ge_u br_if $fs_slow
          local.get $base local.get $i i32.const 1 i32.shl i32.add {integer_bits} i32.store16 return)
        block $fs_external_fallback
        {set_words}
        (block $fs_bytes_other
          local.get $flags i32.const 96 i32.and i32.eqz br_if $fs_bytes_other
          (block $fs_quads (result (ref $I32Array))
            local.get $storage br_on_cast $fs_quads anyref (ref $I32Array)
            drop br $fs_external_fallback)
          local.get $i local.get $length i32.const 2 i32.shr_u i32.ge_u br_if $fs_slow
          local.get $offset i32.const 2 i32.shr_u local.get $i i32.add {word_bits} array.set $I32Array return)
        local.get $flags i32.const 2032 i32.and br_if $fs_slow
        (block $fs_bytes (result (ref $ArrayBufferBytes))
          local.get $storage br_on_cast $fs_bytes anyref (ref $ArrayBufferBytes)
          drop br $fs_external_fallback)
        local.tee $bytes array.len local.set $base
        local.get $offset local.get $length i32.add local.get $base i32.gt_u br_if $fs_slow
        local.get $i local.get $length i32.ge_u br_if $fs_slow
        local.get $bytes local.get $offset local.get $i i32.add
        {byte_bits} array.set $ArrayBufferBytes return
        end
        {set_external}
        end
        local.get $view local.get $index local.get $value return_call $fs_typedarray_set_f64_other"
    );
    for (name, store, body) in [("fs_typedarray_get_f64_fast", false, get), ("fs_typedarray_set_f64_fast", true, set)] {
        let mut function = tarnik_ast::WatFunction::new(name);
        function.add_param("$view", &view);
        function.add_param("$index", &T::F64);
        if store {
            function.add_param("$value", &T::F64);
        } else {
            function.add_result(T::F64);
        }
        for (local, ty) in &locals {
            function.add_local_exact(*local, ty.clone());
        }
        function.add_instruction(W::Identifier(crate::allocator::flat_body(&body)));
        let stub = module
            .get_function_mut(name)
            .with_context(|| format!("missing typed-array stub {name}"))?;
        anyhow::ensure!(stub.params.len() == function.params.len(), "typed-array stub {name} changed");
        stub.replace(function);
    }
    // The storages the fast paths test last, out of line: multi-byte views of
    // byte storage, then external storage. Every access the fast path does
    // not complete comes here before the general function, so the fast
    // functions keep their code and their saved registers (in line, or with
    // a separate exit to this function, they saved two or three more
    // registers on every call). Shared and length-tracking views, inexact
    // indices and other storages go on to the general function.
    let other = |body: &str, bytes_wide: &str, external: &str, slow: &str| format!(
        "block $fs_slow
        local.get $index i32.trunc_sat_f64_s local.tee $i f64.convert_i32_s local.get $index f64.ne br_if $fs_slow
        local.get $view struct.get $Uint8ArrayRecord $length_tracking i32.const 1 i32.and br_if $fs_slow
        local.get $view struct.get $Uint8ArrayRecord $owner br_on_null $fs_slow
        struct.get $ArrayBufferRecord $storage local.set $storage
        local.get $view struct.get $Uint8ArrayRecord $length_tracking local.set $flags
        local.get $view struct.get $Uint8ArrayRecord $byte_offset local.set $offset
        local.get $view struct.get $Uint8ArrayRecord $byte_length local.set $length
        (block $fs_bytes_wide
          (block $fs_bytes (result (ref $ArrayBufferBytes))
            local.get $storage br_on_cast $fs_bytes anyref (ref $ArrayBufferBytes)
            drop br $fs_bytes_wide)
          local.tee $bytes array.len local.set $base
          local.get $offset local.get $length i32.add local.get $base i32.gt_u br_if $fs_slow
          local.get $flags i32.const 2032 i32.and i32.eqz br_if $fs_slow
          {bytes_wide})
        {external}
        end
        {body} {slow}");
    let get_other = other("local.get $view local.get $index", &get_bytes_wide, &get_external, "return_call $fs_typedarray_get_f64_slow");
    let set_other = other("local.get $view local.get $index local.get $value", &set_bytes_wide, &set_external, "return_call $fs_typedarray_set_f64_slow");
    for (name, store, body) in [("fs_typedarray_get_f64_other", false, get_other), ("fs_typedarray_set_f64_other", true, set_other)] {
        let mut function = tarnik_ast::WatFunction::new(name);
        function.add_param("$view", &view);
        function.add_param("$index", &T::F64);
        if store {
            function.add_param("$value", &T::F64);
        } else {
            function.add_result(T::F64);
        }
        for (local, ty) in &locals {
            function.add_local_exact(*local, ty.clone());
        }
        function.add_instruction(W::Identifier(crate::allocator::flat_body(&body)));
        match module.get_function_mut(name) {
            Some(existing) => existing.replace(function),
            None => { module.add_function(function); }
        }
    }
    // Ordinary numeric Array stores use the same exact signed index check as
    // split reads. Validate against the live length before the populated-cell
    // fast path; growth, holes and callback/frozen state keep fs_numbers_store.
    let mut store = tarnik_ast::WatFunction::new("fs_set_numeric_number");
    store.add_param("$target", &T::Anyref);
    store.add_param("$index", &T::F64);
    store.add_param("$value", &T::F64);
    for (name, ty) in [
        ("$array", T::r#ref("$Array")),
        ("$numbers", T::r#ref("$F64Array")),
        ("$view", T::r#ref("$Uint8ArrayRecord")),
        ("$i", T::I32),
        ("$flags", T::I32),
        ("$length", T::I32),
        ("$base", T::I32),
    ] {
        store.add_local_exact(name, ty);
    }
    let linear_store = number_store_body("$value");
    let dense_store = dense_number_store("$value");
    store.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
        "block $fallback
           block $not_array
             block $array_case (result (ref $Array))
               local.get $target br_on_cast $array_case anyref (ref $Array)
               drop br $not_array
             end
             local.tee $array struct.get $Array $numbers br_on_null $fallback local.set $numbers
             local.get $index i32.trunc_sat_f64_s local.tee $i
             f64.convert_i32_s local.get $index f64.ne br_if $fallback
             {dense_store}
             local.get $i i32.const 2147483647 i32.ge_u br_if $fallback
             local.get $array local.get $i local.get $value call $fs_numbers_store
             if return end
             br $fallback
           end
           block $object_case (result (ref $Object))
             local.get $target br_on_cast $object_case anyref (ref $Object)
             drop br $fallback
           end
           struct.get $Object $value
           block $view_case (param anyref) (result (ref $Uint8ArrayRecord))
             br_on_cast $view_case anyref (ref $Uint8ArrayRecord)
             drop br $fallback
           end
           local.tee $view struct.get $Uint8ArrayRecord $length_tracking local.tee $flags
           i32.const 776 i32.and br_if $fallback
           {linear_store}
           local.get $view local.get $index local.get $value call $fs_typedarray_set_f64_fast return
         end
         local.get $target local.get $index local.get $value",
    ))));
    // Keep construction visible to constant_numbers::pool. A raw call to
    // new_number adds a wrapper frame in runtimes with inlining disabled.
    store.add_instruction(W::StructNew("$Number".into()));
    store.add_instruction(W::call("$fs_set_numeric_index"));
    module.get_function_mut("fs_set_numeric_number")
        .context("missing numeric element store")?.replace(store);
    Ok(())
}

/// Boxed numeric element reads retain the general property operation, but
/// dense Arrays and arguments validate their index once. Array/Object cases
/// precede the rarer arguments receiver. Cast branches reuse
/// the successful reference; Number construction remains visible to pooling.
fn numeric_index_read(module: &mut WatModule) -> Result<()> {
    let mut read = tarnik_ast::WatFunction::new("fs_get_numeric_index");
    read.add_param("$target", &T::Anyref);
    read.add_param("$index", &T::F64);
    read.add_result(T::Anyref);
    for (name, ty) in [
        ("$args", T::r#ref("$ArgumentsObject")),
        ("$array", T::r#ref("$Array")),
        ("$view", T::r#ref("$Uint8ArrayRecord")),
        ("$i", T::I32),
        ("$flags", T::I32),
        ("$length", T::I32),
        ("$base", T::I32),
        ("$word", T::I32),
        ("$unit", T::I32),
        ("$number", T::F64),
        ("$value", T::Anyref),
    ] {
        read.add_local_exact(name, ty);
    }
    let linear = number_load_body("local.set $number br $number_result", true);
    let mut paths = vec![W::Identifier(crate::allocator::flat_body(&format!(
        "block $miss
           block $not_object
             block $object_case (result (ref $Object))
               local.get $target br_on_cast $object_case anyref (ref $Object)
               drop br $not_object
             end
             struct.get $Object $value
             block $view_case (param anyref) (result (ref $Uint8ArrayRecord))
               br_on_cast $view_case anyref (ref $Uint8ArrayRecord)
               drop br $miss
             end
             local.tee $view struct.get $Uint8ArrayRecord $length_tracking local.set $flags
             local.get $flags i32.const 776 i32.and i32.eqz
             if
               {linear}
               local.get $view local.get $index call $fs_typedarray_get_f64_fast local.tee $number
               local.get $number f64.eq
               if br $number_result end
             end
             local.get $flags i32.const 8 i32.and br_if $miss
             local.get $view local.get $index call $fs_uint8array_get_index return
           end
           block $not_array
             block $array_case (result (ref $Array))
               local.get $target br_on_cast $array_case anyref (ref $Array)
               drop br $not_array
             end
             local.set $array
             local.get $index i32.trunc_sat_f64_s local.tee $i
             f64.convert_i32_s local.get $index f64.ne br_if $miss
             block $hole
               local.get $i local.get $array struct.get $Array $length i32.ge_u br_if $hole
               block $boxed
                 local.get $array struct.get $Array $numbers br_on_null $boxed
                 local.get $i array.get $F64Array local.tee $number
                 i64.reinterpret_f64 i64.const 9219994337134247937 i64.eq br_if $hole
                 br $number_result
               end
               local.get $array struct.get $Array $array local.get $i array.get $AnyrefArray
               local.tee $value {BOXED_HOLE_TEST} br_if $hole
               local.get $value return
             end
             local.get $i i32.const 0 i32.lt_s br_if $miss
             local.get $array call $fs_array_plain_hole_safe
             if ref.null any return end
             local.get $target local.get $i call $fs_apply_get_index return
           end
           block $not_arguments
             block $arguments_case (result (ref $ArgumentsObject))
               local.get $target br_on_cast $arguments_case anyref (ref $ArgumentsObject)
               drop br $not_arguments
             end
             local.tee $args struct.get $ArgumentsObject $properties ref.is_null i32.eqz br_if $miss
             local.get $index i32.trunc_sat_f64_s local.tee $i
             local.get $args struct.get $ArgumentsObject $values array.len i32.ge_u br_if $miss
             local.get $i f64.convert_i32_s local.get $index f64.ne br_if $miss
             local.get $args local.get $i call $fs_arguments_index_value return
           end
           local.get $target ref.test (ref $String)
           local.get $target ref.test (ref $StaticString) i32.or
           if
             local.get $target local.get $index call $fs_string_element_code local.tee $unit
             i32.const 0 i32.ge_s
             if local.get $unit call $fs_char_string return end
           end
         end",
    )))];
    paths.extend([
        W::local_get("$target"),
        W::local_get("$index"),
        W::StructNew("$Number".into()),
        W::call("$get_property_or_array_value"),
        W::Return,
    ]);
    read.add_instruction(W::block(
        "$number_result",
        Signature::default(),
        paths,
    ));
    read.add_instruction(W::local_get("$number"));
    read.add_instruction(W::StructNew("$Number".into()));
    module.get_function_mut("fs_get_numeric_index")
        .context("missing numeric element read")?.replace(read);
    Ok(())
}

// A populated numeric Array cell can be written directly when no frozen or
// callback bookkeeping flags are set. Both boxed and unboxed Number stores use
// this path; growth, holes and descriptors retain fs_numbers_store's fallback.
fn dense_number_store(value: &str) -> String {
    format!(r#"             block $general_array
               local.get $i local.get $array struct.get $Array $length i32.ge_u br_if $general_array
               local.get $array struct.get $Array $length_writable i32.const 26 i32.and br_if $general_array
               local.get $numbers local.get $i array.get $F64Array
               i64.reinterpret_f64 i64.const 9219994337134247937 i64.eq br_if $general_array
               local.get {value} local.get {value} f64.ne
               if local.get {value} call $fs_number_cell local.set {value} end
               local.get $numbers local.get $i local.get {value} array.set $F64Array return
             end
"#)
}

// Keep boxed and unboxed Number stores on the same bounded linear-buffer path.
fn store_number_bits() -> (&'static str, String, String) {
    let integer_bits = "local.get $value f64.abs f64.const 9223372036854775808 f64.lt
        if (result i32) local.get $value i64.trunc_f64_s i32.wrap_i64
        else local.get $value i32.const 0 call $fs_typedarray_number_bits i32.wrap_i64 end";
    // ToUint8Clamp: cap at 255, then nearest ties-to-even. Saturating unsigned
    // conversion maps negative values and NaNs to zero without extra branches.
    let byte_bits = format!(
        "local.get $flags i32.const 4 i32.and
         if (result i32)
           local.get $value f64.const 255 f64.ge
           if (result i32) i32.const 255
           else local.get $value f64.nearest i32.trunc_sat_f64_u end
         else {integer_bits} end"
    );
    let word_bits = format!(
        "local.get $flags i32.const 64 i32.and
         if (result i32) local.get $value f32.demote_f64 i32.reinterpret_f32
         else {integer_bits} end"
    );
    (integer_bits, byte_bits, word_bits)
}

/// Direct store after the caller established a non-BigInt typed view and Number.
/// The threshold keeps small GC views on their existing helper path. Fixed views
/// cannot shrink; detached buffers no longer contain LinearBytes.
fn number_store_body(value: &str) -> String {
    let (integer_bits, byte_bits, word_bits) = store_number_bits();
    format!(r#"           block $general_store
             local.get $view struct.get $Uint8ArrayRecord $byte_length local.tee $length
             global.get $fs_linear_threshold i32.lt_u br_if $general_store
             local.get $flags i32.const 1 i32.and br_if $general_store
             local.get $index i32.trunc_sat_f64_s local.tee $i
             f64.convert_i32_s local.get $index f64.ne br_if $general_store
             block $buffer_case (result (ref $ArrayBufferRecord))
               local.get $view struct.get $Uint8ArrayRecord $owner br_on_null $general_store
             end
             struct.get $ArrayBufferRecord $storage
             block $linear_case (param anyref) (result (ref $LinearBytes))
               br_on_cast $linear_case anyref (ref $LinearBytes)
               drop br $general_store
             end
             struct.get $LinearBytes $address
             local.get $view struct.get $Uint8ArrayRecord $byte_offset i32.add local.set $base
             local.get $flags i32.const 2032 i32.and i32.eqz
             if
               local.get $i local.get $length i32.ge_u if return end
               local.get $base local.get $i i32.add {byte_bits} i32.store8 return
             end
             local.get $flags i32.const 96 i32.and
             if
               local.get $i local.get $length i32.const 2 i32.shr_u i32.ge_u if return end
               local.get $base local.get $i i32.const 2 i32.shl i32.add {word_bits} i32.store return
             end
             local.get $flags i32.const 128 i32.and
             if
               local.get $i local.get $length i32.const 3 i32.shr_u i32.ge_u if return end
               local.get $base local.get $i i32.const 3 i32.shl i32.add local.get $value f64.store return
             end
             local.get $flags i32.const 1040 i32.and i32.const 16 i32.ne br_if $general_store
             local.get $i local.get $length i32.const 1 i32.shr_u i32.ge_u if return end
             local.get $base local.get $i i32.const 1 i32.shl i32.add {integer_bits} i32.store16 return
           end
"#).replace("local.get $value", &format!("local.get {value}"))
}

/// Boxed numeric stores use one exact signed index and retain the successful
/// Array/Object/typed-record casts. Numeric arrays keep fs_numbers_store's
/// callback, growth and frozen handling; boxed cells load their old value once.
/// Frozen own numeric cells reject before materializing boxed backing storage.
fn numeric_index_store(module: &mut WatModule) -> Result<()> {
    let mut store = tarnik_ast::WatFunction::new("fs_set_numeric_index");
    store.add_param("$target", &T::Anyref);
    store.add_param("$index", &T::F64);
    store.add_param("$value", &T::Anyref);
    for (name, ty) in [
        ("$array", T::r#ref("$Array")),
        ("$numbers", T::r#ref("$F64Array")),
        ("$data", T::r#ref("$AnyrefArray")),
        ("$view", T::r#ref("$Uint8ArrayRecord")),
        ("$i", T::I32),
        ("$flags", T::I32),
        ("$number", T::F64),
        ("$length", T::I32),
        ("$base", T::I32),
    ] {
        store.add_local_exact(name, ty);
    }
    let linear_store = number_store_body("$number");
    let dense_store = dense_number_store("$number");
    store.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
        "block $miss
           block $not_object
             block $object_case (result (ref $Object))
               local.get $target br_on_cast $object_case anyref (ref $Object)
               drop br $not_object
             end
             struct.get $Object $value
             block $view_case (param anyref) (result (ref $Uint8ArrayRecord))
               br_on_cast $view_case anyref (ref $Uint8ArrayRecord)
               drop br $miss
             end
             local.tee $view struct.get $Uint8ArrayRecord $length_tracking local.set $flags
             block $general_typed
               local.get $flags i32.const 776 i32.and br_if $general_typed
               block $value_case (result (ref $Number))
                 local.get $value br_on_cast $value_case anyref (ref $Number)
                 drop br $general_typed
               end
               struct.get $Number $value local.set $number
               {linear_store}
               local.get $view local.get $index local.get $number call $fs_typedarray_set_f64_fast return
             end
             local.get $flags i32.const 8 i32.and br_if $miss
             local.get $view local.get $index local.get $value call $fs_uint8array_set_index return
           end
           block $array_case (result (ref $Array))
             local.get $target br_on_cast $array_case anyref (ref $Array)
             drop br $miss
           end
           local.set $array
           local.get $index i32.trunc_sat_f64_s local.tee $i
           i32.const 2147483647 i32.ge_u br_if $miss
           local.get $i f64.convert_i32_s local.get $index f64.ne br_if $miss
           block $boxed
             local.get $array struct.get $Array $numbers br_on_null $boxed local.set $numbers
             block $not_number
               block $number_case (result (ref $Number))
                 local.get $value br_on_cast $number_case anyref (ref $Number)
                 drop br $not_number
               end
               struct.get $Number $value local.set $number
               {dense_store}
               local.get $array local.get $i local.get $number call $fs_numbers_store
               if return end
             end
             local.get $array struct.get $Array $length_writable i32.const 2 i32.and
             if
               local.get $i local.get $array struct.get $Array $length i32.lt_u
               if
                 local.get $array struct.get $Array $numbers ref.as_non_null
                 local.get $i array.get $F64Array i64.reinterpret_f64
                 i64.const 9219994337134247937 i64.ne
                 if call $fs_assignment_rejected return end
               end
             end
             local.get $array call $fs_array_box_numbers
           end
           local.get $i local.get $array struct.get $Array $length i32.ge_u br_if $miss
           local.get $array struct.get $Array $array local.tee $data
           local.get $i array.get $AnyrefArray {BOXED_HOLE_TEST}
           if
             local.get $array call $fs_array_plain_hole_safe i32.eqz br_if $miss
           else
             local.get $array struct.get $Array $length_writable i32.const 2 i32.and
             if call $fs_assignment_rejected return end
           end
           local.get $data local.get $i local.get $value array.set $AnyrefArray return
         end
         local.get $target local.get $index",
    ))));
    // Preserve visible Number construction for constant pooling.
    store.add_instruction(W::StructNew("$Number".into()));
    store.add_instruction(W::local_get("$value"));
    store.add_instruction(W::call("$set_property_or_array_value"));
    module.get_function_mut("fs_set_numeric_index")
        .context("missing boxed numeric element store")?.replace(store);
    Ok(())
}

/// The large fixed linear Number load shared by split and boxed reads.
/// `finish` consumes the loaded f64 and leaves the enclosing producer.
/// Small GC views, tracking/shared/detached buffers and binary16 use the caller's
/// existing general typed read; no backing storage or wrapper is allocated.
pub(crate) fn number_load_body(finish: &str, cached_owner: bool) -> String {
    // Keep split reads' old register allocation: caching here adds a saved
    // register to every ordinary Array read (Navier-Stokes +1%). The boxed
    // reader can use the cached record without increasing its saved set.
    let buffer_record = if cached_owner {
        "local.get $view struct.get $Uint8ArrayRecord $owner br_on_null $general_load"
    } else {
        "local.get $view struct.get $Uint8ArrayRecord $buffer struct.get $Object $value
         br_on_cast $buffer_case anyref (ref $ArrayBufferRecord)
         drop br $general_load"
    };
    format!("block $general_load
             local.get $view struct.get $Uint8ArrayRecord $byte_length local.tee $length
             global.get $fs_linear_threshold i32.lt_u br_if $general_load
             local.get $flags i32.const 1 i32.and br_if $general_load
             local.get $index i32.trunc_sat_f64_s local.tee $i
             f64.convert_i32_s local.get $index f64.ne br_if $general_load
             block $buffer_case (result (ref $ArrayBufferRecord))
               {buffer_record}
             end
             struct.get $ArrayBufferRecord $storage
             block $linear_case (param anyref) (result (ref $LinearBytes))
               br_on_cast $linear_case anyref (ref $LinearBytes)
               drop br $general_load
             end
             struct.get $LinearBytes $address
             local.get $view struct.get $Uint8ArrayRecord $byte_offset i32.add local.set $base
             local.get $flags i32.const 2032 i32.and i32.eqz
             if
               local.get $i local.get $length i32.ge_u br_if $general_load
               local.get $base local.get $i i32.add local.set $base
               local.get $flags i32.const 2 i32.and
               if local.get $base i32.load8_s f64.convert_i32_s {finish} end
               local.get $base i32.load8_u f64.convert_i32_u {finish}
             end
             local.get $flags i32.const 96 i32.and
             if
               local.get $i local.get $length i32.const 2 i32.shr_u i32.ge_u br_if $general_load
               local.get $base local.get $i i32.const 2 i32.shl i32.add i32.load local.set $word
               local.get $flags i32.const 64 i32.and
               if local.get $word f32.reinterpret_i32 f64.promote_f32 {finish} end
               local.get $flags i32.const 2 i32.and
               if local.get $word f64.convert_i32_s {finish} end
               local.get $word f64.convert_i32_u {finish}
             end
             local.get $flags i32.const 128 i32.and
             if
               local.get $i local.get $length i32.const 3 i32.shr_u i32.ge_u br_if $general_load
               local.get $base local.get $i i32.const 3 i32.shl i32.add f64.load {finish}
             end
             local.get $flags i32.const 1040 i32.and i32.const 16 i32.ne br_if $general_load
             local.get $i local.get $length i32.const 1 i32.shr_u i32.ge_u br_if $general_load
             local.get $base local.get $i i32.const 1 i32.shl i32.add local.set $base
             local.get $flags i32.const 2 i32.and
             if local.get $base i32.load16_s f64.convert_i32_s {finish} end
             local.get $base i32.load16_u f64.convert_i32_u {finish}
           end
    ")
}

/// The linear-storage fast path inside a fused `element | 0` helper. It
/// returns f64 from that helper, or falls through to its general typed read.
/// Requires `$view`, `$index` and i32 locals `$flags`, `$i`, `$length`, `$base`.
pub(crate) fn int32_body() -> &'static str {
    // Number typed-array elements immediately coerced with | 0 need their low 32 bits,
    // including for Uint32Array. Avoid a round trip through f64 and the
    // general Number-to-int32 guard. Fixed linear buffers cannot shrink;
    // detachment removes their LinearBytes storage. Other representations,
    // floating kinds, tracking views and unusual indices keep the f64 path.
    // The combined mask also excludes DataView and BigInt records. The
    // caller checks those kinds again only after this direct load declines.
    // Every width bounds with ge_u, rejecting negative signed indices too.
    // Signed conversion avoids the unsigned x86 conversion sequence and the
    // separate sign test; the round trip still rejects fractions and NaN.
    "block $fs_slow
          local.get $flags i32.const 1993 i32.and br_if $fs_slow
          local.get $index i32.trunc_sat_f64_s local.tee $i f64.convert_i32_s local.get $index f64.ne br_if $fs_slow
          (block $fs_record (result (ref $ArrayBufferRecord))
            local.get $view struct.get $Uint8ArrayRecord $owner br_on_null $fs_slow)
          struct.get $ArrayBufferRecord $storage
          (block $fs_linear (param anyref) (result (ref $LinearBytes))
            br_on_cast $fs_linear anyref (ref $LinearBytes)
            drop br $fs_slow)
          struct.get $LinearBytes $address
          local.get $view struct.get $Uint8ArrayRecord $byte_offset i32.add local.set $base
          local.get $view struct.get $Uint8ArrayRecord $byte_length local.set $length
          local.get $flags i32.const 32 i32.and
          if
            local.get $i local.get $length i32.const 2 i32.shr_u i32.ge_u br_if $fs_slow
            local.get $base local.get $i i32.const 2 i32.shl i32.add i32.load f64.convert_i32_s return
          end
          local.get $flags i32.const 16 i32.and
          if
            local.get $i local.get $length i32.const 1 i32.shr_u i32.ge_u br_if $fs_slow
            local.get $base local.get $i i32.const 1 i32.shl i32.add local.set $base
            local.get $flags i32.const 2 i32.and
            if local.get $base i32.load16_s f64.convert_i32_s return end
            local.get $base i32.load16_u f64.convert_i32_s return
          end
          local.get $i local.get $length i32.ge_u br_if $fs_slow
          local.get $base local.get $i i32.add local.set $base
          local.get $flags i32.const 2 i32.and
          if local.get $base i32.load8_s f64.convert_i32_s return end
          local.get $base i32.load8_u f64.convert_i32_s return
        end"
}

pub(crate) fn install(module: &mut WatModule) -> Result<()> {
    if module.get_function("fs_linear_load").is_none() {
        return Ok(());
    }
    // The view's ordinary owner is immutable; shared views retain the same
    // fs_arraybuffer_record fallback. Shared records already report -1 to
    // ordinary length-for code; skip constructing that sentinel path. Branch
    // with the typed reference on the
    // stack so this adds no local or second length-for body.
    replace(module, "fs_uint8array_length", &[("$view", T::r#ref("$Uint8ArrayRecord"))], Some(T::I32),
        "local.get $view
         block $owner (result (ref $ArrayBufferRecord))
           local.get $view struct.get $Uint8ArrayRecord $owner br_on_non_null $owner
           local.get $view struct.get $Uint8ArrayRecord $buffer struct.get $Object $value
           ref.test (ref $SharedArrayBufferRecord)
           if i32.const -1 return end
           local.get $view struct.get $Uint8ArrayRecord $buffer call $fs_arraybuffer_record
         end
         call $fs_uint8array_length_for")?;
    element_paths(module)?;
    numeric_index_read(module)?;
    numeric_index_store(module)?;
    replace(module, "fs_linear_grow", &[("$pages", T::I32)], Some(T::I32), "local.get $pages memory.grow")?;
    replace(
        module,
        "fs_linear_load",
        &[("$address", T::I32), ("$size", T::I32)],
        Some(T::I64),
        "local.get $size i32.const 8 i32.eq if local.get $address i64.load return end
         local.get $size i32.const 4 i32.eq if local.get $address i64.load32_u return end
         local.get $size i32.const 2 i32.eq if local.get $address i64.load16_u return end
         local.get $address i64.load8_u",
    )?;
    replace(
        module,
        "fs_linear_store",
        &[("$address", T::I32), ("$size", T::I32), ("$bits", T::I64)],
        None,
        "local.get $size i32.const 8 i32.eq if local.get $address local.get $bits i64.store return end
         local.get $size i32.const 4 i32.eq if local.get $address local.get $bits i64.store32 return end
         local.get $size i32.const 2 i32.eq if local.get $address local.get $bits i64.store16 return end
         local.get $address local.get $bits i64.store8",
    )?;
    replace(
        module,
        "fs_linear_copy",
        &[("$destination", T::I32), ("$source", T::I32), ("$length", T::I32)],
        None,
        "local.get $destination local.get $source local.get $length memory.copy",
    )?;
    replace(
        module,
        "fs_linear_fill",
        &[("$address", T::I32), ("$value", T::I32), ("$length", T::I32)],
        None,
        "local.get $address local.get $value local.get $length memory.fill",
    )?;
    for (name, params, result, body) in [
        ("fs_linear_f64", &[("$address", T::I32)][..], Some(T::F64), "local.get $address f64.load"),
        ("fs_linear_set_f64", &[("$address", T::I32), ("$value", T::F64)][..], None, "local.get $address local.get $value f64.store"),
        ("fs_linear_i32", &[("$address", T::I32)][..], Some(T::I32), "local.get $address i32.load"),
        ("fs_linear_set_i32", &[("$address", T::I32), ("$value", T::I32)][..], None, "local.get $address local.get $value i32.store"),
        ("fs_linear_u8", &[("$address", T::I32)][..], Some(T::I32), "local.get $address i32.load8_u"),
        ("fs_linear_set_u8", &[("$address", T::I32), ("$value", T::I32)][..], None, "local.get $address local.get $value i32.store8"),
    ] {
        replace(module, name, params, result, body)?;
    }
    Ok(())
}
