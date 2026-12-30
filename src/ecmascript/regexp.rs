//! RegExp character classes, deterministic pure-Wasm sequences, and anchored-prefix filters.
//!
//! Capture-free (`groups == 0`) patterns store compact `$I32Array` descriptors in
//! `RegExpRecord.$names` and execute directly over `$StringBytes`, `$StaticString`,
//! and `$StringChars` without copying subjects to linear memory or crossing into the
//! host `regex` engine:
//!
//! - **4 words (`len == 4`)**: Exact 1-unit positive ASCII matcher (`0..=127`),
//!   including single literals, hex escapes (`\xHH`, `\uHHHH` `< 0x80`), positive
//!   ASCII character classes, and single-unit positive ASCII alternations such as
//!   `/&|<|>|"|'/g` or `/(?:a|b|c)/i` (without `u`/`v`).
//! - **5 words (`len == 5`)**: Exact 1-unit matcher with non-ASCII rules in `words[4]`
//!   (`bit 0`: `\s` whitespace; `bit 1`: negated `[^...]` / `\D` / `\W` / `\S`,
//!   admitted only when neither `u` nor `v` is set so UTF-16 code-unit matching is
//!   exact across surrogate pairs and line terminators; 4: all but the line
//!   separators U+2028 and U+2029, as `.`; 5: just these two, as in the
//!   `/[<>\u2028\u2029]/g` that makes JSON safe inside a script).
//! - **Sequence words (`len >= 6`, `words[4] < 0`)**: Exact capture-free deterministic
//!   sequence matcher (`1..=32` steps, optional `^` and `$` when `!multiline`,
//!   greedy `EXACT_1`, `+`, `*`, `?`, and expanded `{1..=16}` quantifiers verified
//!   backtrack-free by pairwise step disjointness, when neither `u` nor `v` is set).
//!   Publishes match bounds directly into `$fs_rx_recent_result[2304..2306]`
//!   (`$fs_regex_captures_recent_base = 2304`) so `.exec()`, `.test()`, `match`,
//!   `replace`, `search`, `split`, and `/d` `indices` run in pure Wasm.
//! - **Filter words (`len >= 6`, `words[4] == 1`)**: Sound 2-unit anchored-prefix
//!   rejection filter for general `^` alternations with captures when `!multiline`
//!   and `!ignoreCase`.
use super::raw;
use tarnik_ast::{WasmType as T, WatInstruction as W, WatModule};

const CODE: &str = "call $fs_regex_string_code";

pub(crate) fn install(module: &mut WatModule) {
    if module.get_function("fs_regexp_ascii_class").is_none()
        || module.get_function("fs_regex_ascii_scan").is_none()
        || module.is_frozen("fs_regexp_ascii_class")
    {
        return;
    }
    if !module.globals.contains_key("$fs_rx_empty_string") {
        module.globals.insert(
            "$fs_rx_empty_string".into(),
            tarnik_ast::Global {
                name: "$fs_rx_empty_string".into(),
                ty: T::r#ref("$String"),
                mutable: false,
                init: vec![
                    W::ArrayNewFixed("$StringBytes".into(), 0),
                    W::I32Const(536870912),
                    W::I32Const(0),
                    W::StructNew("$String".into()),
                ],
            },
        );
    }
    let out = T::r#ref("$I64Array");
    raw(
        module,
        "fs_rx_set",
        &[("$out", out.clone()), ("$k", T::I32), ("$c", T::I32)],
        None,
        &[("$j", T::I32)],
        "local.get $out
         local.get $k local.get $c i32.const 6 i32.shr_u i32.add local.tee $j
         local.get $out local.get $j array.get $I64Array
         i64.const 1 local.get $c i64.extend_i32_u i64.shl i64.or
         array.set $I64Array",
    );
    raw(
        module,
        "fs_rx_fold_icase",
        &[("$hi", T::I64)],
        Some(T::I64),
        &[],
        "local.get $hi
         local.get $hi i64.const 0x7FFFFFE i64.and i64.const 32 i64.shl i64.or
         local.get $hi i64.const 0x7FFFFFE00000000 i64.and i64.const 32 i64.shr_u i64.or",
    );
    // The ASCII unit of the \xHH or \uHHHH whose letter is at `pos`, or -1
    // when it is malformed (an identity escape), braced, or 0x80 and above.
    raw(
        module,
        "fs_rx_hex",
        &[("$src", T::Anyref), ("$pos", T::I32), ("$end", T::I32)],
        Some(T::I32),
        &[("$stop", T::I32), ("$c", T::I32), ("$v", T::I32)],
        &format!(
            "local.get $src local.get $pos call $fs_rx_escape_end local.tee $stop
             local.get $end i32.gt_s if i32.const -1 return end
             loop $digits
               local.get $pos i32.const 1 i32.add local.tee $pos local.get $stop i32.lt_s if
                 local.get $src local.get $pos {CODE} local.tee $c
                 i32.const 48 i32.sub i32.const 10 i32.lt_u if
                   local.get $c i32.const 48 i32.sub local.set $c
                 else
                   local.get $c i32.const 32 i32.or i32.const 97 i32.sub local.tee $c
                   i32.const 6 i32.ge_u if i32.const -1 return end
                   local.get $c i32.const 10 i32.add local.set $c
                 end
                 local.get $v i32.const 4 i32.shl local.get $c i32.or local.set $v
                 br $digits
               end
             end
             local.get $v i32.const 128 i32.lt_u if (result i32) local.get $v else i32.const -1 end"
        ),
    );
    // The position after the escape whose letter is at `pos`.
    raw(
        module,
        "fs_rx_escape_end",
        &[("$src", T::Anyref), ("$pos", T::I32)],
        Some(T::I32),
        &[("$c", T::I32)],
        &format!(
            "local.get $src local.get $pos {CODE} local.set $c
             local.get $pos i32.const 1 i32.add
             local.get $c i32.const 120 i32.eq i32.const 1 i32.shl i32.add
             local.get $c i32.const 117 i32.eq i32.const 2 i32.shl i32.add"
        ),
    );
    // The unit an escape at `pos` (after the backslash) denotes, or:
    //   -2 = \d, -3 = \w, -4 = \s, -5 = \D, -6 = \W, -7 = \S (last three only when !(mode & 2)),
    //   -1 = unsupported.
    // `mode`: bit 0 = in_class, bit 1 = unicode (u|v), bit 2 = ignoreCase.
    raw(
        module,
        "fs_rx_escape",
        &[("$src", T::Anyref), ("$pos", T::I32), ("$end", T::I32), ("$mode", T::I32)],
        Some(T::I32),
        &[("$e", T::I32)],
        &format!(
            "local.get $pos local.get $end i32.ge_s if i32.const -1 return end
             local.get $src local.get $pos {CODE} local.set $e
             local.get $e i32.const 110 i32.eq if i32.const 10 return end
             local.get $e i32.const 114 i32.eq if i32.const 13 return end
             local.get $e i32.const 116 i32.eq if i32.const 9 return end
             local.get $e i32.const 102 i32.eq if i32.const 12 return end
             local.get $e i32.const 118 i32.eq if i32.const 11 return end
             local.get $e i32.const 100 i32.eq if i32.const -2 return end
             local.get $e i32.const 119 i32.eq if i32.const -3 return end
             local.get $e i32.const 115 i32.eq if i32.const -4 return end
             local.get $mode i32.const 2 i32.and i32.eqz if
               local.get $e i32.const 68 i32.eq if i32.const -5 return end
               local.get $e i32.const 87 i32.eq if i32.const -6 return end
               local.get $e i32.const 83 i32.eq if i32.const -7 return end
             end
             local.get $e i32.const 98 i32.eq if
               local.get $mode i32.const 1 i32.and if i32.const 8 return end
               i32.const -1 return
             end
             local.get $e i32.const 48 i32.eq if
               local.get $pos i32.const 1 i32.add local.get $end i32.lt_s if
                 local.get $src local.get $pos i32.const 1 i32.add {CODE}
                 i32.const 48 i32.sub i32.const 10 i32.lt_u if i32.const -1 return end
               end
               i32.const 0 return
             end
             local.get $e i32.const 120 i32.eq local.get $e i32.const 117 i32.eq i32.or if
               local.get $mode i32.const 5 i32.and i32.const 5 i32.eq if i32.const -1 return end
               local.get $src local.get $pos local.get $end call $fs_rx_hex return
             end
             local.get $e i32.const 128 i32.ge_u if i32.const -1 return end
             local.get $e i32.const 33 i32.lt_u if i32.const -1 return end
             local.get $e i32.const 48 i32.sub i32.const 10 i32.lt_u if i32.const -1 return end
             local.get $e i32.const 32 i32.or i32.const 97 i32.sub i32.const 26 i32.lt_u if i32.const -1 return end
             local.get $e i32.const 95 i32.eq if i32.const -1 return end
             local.get $e"
        ),
    );
    // Contribute escape `$e` into `$out[$k..$k+3]`, where `$out[$k+2]` holds
    // the 3-bit non-ASCII mask `na`:
    //   bit 0 (1): matches non-space units >= 128
    //   bit 1 (2): matches non-line-terminator space units >= 128
    //   bit 2 (4): matches line terminators >= 128 (U+2028, U+2029)
    raw(
        module,
        "fs_rx_escape_set",
        &[("$out", out.clone()), ("$k", T::I32), ("$e", T::I32)],
        None,
        &[("$j", T::I32)],
        "local.get $e i32.const 0 i32.ge_s if
           local.get $out local.get $k local.get $e call $fs_rx_set return
         end
         local.get $e i32.const -4 i32.eq if
           local.get $out local.get $k i32.const 2 i32.add local.tee $j
           local.get $out local.get $j array.get $I64Array i64.const 6 i64.or array.set $I64Array
           local.get $out local.get $k
           local.get $out local.get $k array.get $I64Array i64.const 0x100003E00 i64.or
           array.set $I64Array
           return
         end
         local.get $e i32.const -2 i32.eq local.get $e i32.const -3 i32.eq i32.or if
           local.get $out local.get $k
           local.get $out local.get $k array.get $I64Array i64.const 0x03FF000000000000 i64.or
           array.set $I64Array
           local.get $e i32.const -3 i32.eq if
             local.get $out local.get $k i32.const 1 i32.add local.tee $j
             local.get $out local.get $j array.get $I64Array i64.const 0x07FFFFFE87FFFFFE i64.or
             array.set $I64Array
           end
           return
         end
         local.get $e i32.const -5 i32.eq if
           local.get $out local.get $k
           local.get $out local.get $k array.get $I64Array i64.const 0x03FF000000000000 i64.const -1 i64.xor i64.or
           array.set $I64Array
           local.get $out local.get $k i32.const 1 i32.add i64.const -1 array.set $I64Array
           local.get $out local.get $k i32.const 2 i32.add i64.const 7 array.set $I64Array
           return
         end
         local.get $e i32.const -6 i32.eq if
           local.get $out local.get $k
           local.get $out local.get $k array.get $I64Array i64.const 0x03FF000000000000 i64.const -1 i64.xor i64.or
           array.set $I64Array
           local.get $out local.get $k i32.const 1 i32.add local.tee $j
           local.get $out local.get $j array.get $I64Array i64.const 0x07FFFFFE87FFFFFE i64.const -1 i64.xor i64.or
           array.set $I64Array
           local.get $out local.get $k i32.const 2 i32.add i64.const 7 array.set $I64Array
           return
         end
         local.get $out local.get $k
         local.get $out local.get $k array.get $I64Array i64.const 0x100003E00 i64.const -1 i64.xor i64.or
         array.set $I64Array
         local.get $out local.get $k i32.const 1 i32.add i64.const -1 array.set $I64Array
         local.get $out local.get $k i32.const 2 i32.add local.tee $j
         local.get $out local.get $j array.get $I64Array i64.const 1 i64.or array.set $I64Array",
    );
    // A line separator at `pos` of a class, as itself or as an escape: its
    // length << 2, plus 1 for U+2028 or 2 for U+2029. Otherwise 0.
    raw(
        module,
        "fs_rx_separator",
        &[("$src", T::Anyref), ("$pos", T::I32), ("$end", T::I32)],
        Some(T::I32),
        &[("$c", T::I32), ("$i", T::I32)],
        &format!(
            "local.get $src local.get $pos {CODE} i32.const 8232 i32.sub local.tee $c
             i32.const 2 i32.lt_u if local.get $c i32.const 5 i32.add return end
             local.get $pos i32.const 6 i32.add local.get $end i32.gt_s if i32.const 0 return end
             loop $prefix
               local.get $src local.get $pos local.get $i i32.add {CODE}
               i64.const {prefix} local.get $i i32.const 3 i32.shl i64.extend_i32_u i64.shr_u
               i32.wrap_i64 i32.const 255 i32.and i32.ne if i32.const 0 return end
               local.get $i i32.const 1 i32.add local.tee $i i32.const 5 i32.lt_u br_if $prefix
             end
             local.get $src local.get $pos i32.const 5 i32.add {CODE} i32.const 56 i32.sub local.tee $c
             i32.const 2 i32.ge_u if i32.const 0 return end
             local.get $c i32.const 25 i32.add",
            prefix = u64::from_le_bytes(*b"\\u202\0\0\0"),
        ),
    );
    // Character class `[...]` or negated `[^...]` at `pos` (`src[pos] == '['`).
    // Writes `(lo, hi, na)` into `out[0..3]` (with ignoreCase folding applied
    // BEFORE negation) and returns the position after `']'`, or -1.
    raw(
        module,
        "fs_rx_class",
        &[("$src", T::Anyref), ("$pos", T::I32), ("$end", T::I32), ("$out", out.clone()), ("$mode", T::I32)],
        Some(T::I32),
        &[
            ("$i", T::I32),
            ("$ch", T::I32),
            ("$prev", T::I32),
            ("$nx", T::I32),
            ("$e", T::I32),
            ("$neg", T::I32),
            ("$cmode", T::I32),
            ("$separators", T::I32),
        ],
        &format!(
            "local.get $out i32.const 0 i64.const 0 array.set $I64Array
             local.get $out i32.const 1 i64.const 0 array.set $I64Array
             local.get $out i32.const 2 i64.const 0 array.set $I64Array
             local.get $pos i32.const 1 i32.add local.tee $i local.get $end i32.ge_s if i32.const -1 return end
             local.get $src local.get $i {CODE} local.tee $ch
             i32.const 94 i32.eq if
               local.get $mode i32.const 2 i32.and if i32.const -1 return end
               i32.const 1 local.set $neg
               local.get $i i32.const 1 i32.add local.tee $i local.get $end i32.ge_s if i32.const -1 return end
               local.get $src local.get $i {CODE} local.set $ch
             end
             local.get $ch i32.const 93 i32.eq if i32.const -1 return end
             local.get $mode i32.const 1 i32.or local.set $cmode
             i32.const -1 local.set $prev
             loop $members
               local.get $i local.get $end i32.ge_s if i32.const -1 return end
               local.get $src local.get $i {CODE} local.tee $ch
               i32.const 93 i32.eq if
                 local.get $separators if
                   local.get $separators i32.const 3 i32.ne if i32.const -1 return end
                   local.get $out i32.const 2 local.get $out i32.const 2 array.get $I64Array i64.const 4 i64.or array.set $I64Array
                 end
                 local.get $mode i32.const 4 i32.and if
                   local.get $out i32.const 1
                   local.get $out i32.const 1 array.get $I64Array call $fs_rx_fold_icase
                   array.set $I64Array
                 end
                 local.get $neg if
                   local.get $out i32.const 0 local.get $out i32.const 0 array.get $I64Array i64.const -1 i64.xor array.set $I64Array
                   local.get $out i32.const 1 local.get $out i32.const 1 array.get $I64Array i64.const -1 i64.xor array.set $I64Array
                   local.get $out i32.const 2 local.get $out i32.const 2 array.get $I64Array i64.const 7 i64.xor array.set $I64Array
                 end
                 local.get $out i32.const 2 array.get $I64Array call $fs_rx_na_ok i32.eqz if i32.const -1 return end
                 local.get $i i32.const 1 i32.add return
               end
               local.get $ch i32.const 92 i32.eq local.get $ch i32.const 128 i32.ge_u i32.or if
                 local.get $src local.get $i local.get $end call $fs_rx_separator local.tee $e if
                   local.get $separators local.get $e i32.const 3 i32.and i32.or local.set $separators
                   local.get $i local.get $e i32.const 2 i32.shr_u i32.add local.tee $i
                   i32.const 1 i32.add local.get $end i32.lt_s if
                     local.get $src local.get $i {CODE} i32.const 45 i32.eq if
                       local.get $src local.get $i i32.const 1 i32.add {CODE} i32.const 93 i32.ne if i32.const -1 return end
                     end
                   end
                   i32.const -1 local.set $prev
                   br $members
                 end
               end
               local.get $ch i32.const 128 i32.ge_u if i32.const -1 return end
               local.get $ch i32.const 92 i32.eq if
                 local.get $src local.get $i i32.const 1 i32.add local.get $end local.get $cmode call $fs_rx_escape local.tee $e
                 i32.const -1 i32.eq if i32.const -1 return end
                 local.get $src local.get $i i32.const 1 i32.add call $fs_rx_escape_end local.set $i
                 local.get $e i32.const 0 i32.lt_s if
                   local.get $i i32.const 1 i32.add local.get $end i32.lt_s if
                     local.get $src local.get $i {CODE} i32.const 45 i32.eq if
                       local.get $src local.get $i i32.const 1 i32.add {CODE} i32.const 93 i32.ne if i32.const -1 return end
                     end
                   end
                   local.get $out i32.const 0 local.get $e call $fs_rx_escape_set
                   i32.const -1 local.set $prev
                   br $members
                 end
                 local.get $out i32.const 0 local.get $e call $fs_rx_set
                 local.get $e local.set $prev
                 br $members
               end
               local.get $i i32.const 1 i32.add local.set $i
               local.get $ch i32.const 45 i32.eq local.get $prev i32.const 0 i32.ge_s i32.and if
                 local.get $i local.get $end i32.lt_s if
                   local.get $src local.get $i {CODE} local.tee $nx
                   i32.const 93 i32.ne if
                     local.get $nx i32.const 92 i32.eq if
                       local.get $src local.get $i i32.const 1 i32.add local.get $end local.get $cmode call $fs_rx_escape local.tee $nx
                       i32.const 0 i32.lt_s if i32.const -1 return end
                       local.get $src local.get $i i32.const 1 i32.add call $fs_rx_escape_end local.set $i
                     else
                       local.get $nx i32.const 128 i32.ge_u if i32.const -1 return end
                       local.get $i i32.const 1 i32.add local.set $i
                     end
                     local.get $nx local.get $prev i32.lt_s if i32.const -1 return end
                     loop $range
                       local.get $out i32.const 0 local.get $prev call $fs_rx_set
                       local.get $prev i32.const 1 i32.add local.tee $prev
                       local.get $nx i32.le_s br_if $range
                     end
                     i32.const -1 local.set $prev
                     br $members
                   end
                 end
               end
               local.get $out i32.const 0 local.get $ch call $fs_rx_set
               local.get $ch local.set $prev
               br $members
             end
             unreachable"
        ),
    );
    // One single-unit atom at `pos` (literal, escape, `[...]`/`[^...]`, or
    // non-capturing `(?:a|b)` single-unit union) into `out[0..3]`.
    raw(
        module,
        "fs_rx_atom_mode",
        &[("$src", T::Anyref), ("$pos", T::I32), ("$end", T::I32), ("$out", out.clone()), ("$mode", T::I32)],
        Some(T::I32),
        &[("$c", T::I32), ("$e", T::I32)],
        &format!(
            "local.get $out i32.const 0 i64.const 0 array.set $I64Array
             local.get $out i32.const 1 i64.const 0 array.set $I64Array
             local.get $out i32.const 2 i64.const 0 array.set $I64Array
             local.get $pos local.get $end i32.ge_s if i32.const -1 return end
             local.get $src local.get $pos {CODE} local.tee $c
             i32.const 91 i32.eq if
               local.get $src local.get $pos local.get $end local.get $out local.get $mode call $fs_rx_class return
             end
             local.get $c i32.const 92 i32.eq if
               local.get $src local.get $pos i32.const 1 i32.add local.get $end local.get $mode i32.const -2 i32.and call $fs_rx_escape local.tee $e
               i32.const -1 i32.eq if i32.const -1 return end
               local.get $out i32.const 0 local.get $e call $fs_rx_escape_set
               local.get $mode i32.const 4 i32.and if
                 local.get $out i32.const 1
                 local.get $out i32.const 1 array.get $I64Array call $fs_rx_fold_icase
                 array.set $I64Array
               end
               local.get $src local.get $pos i32.const 1 i32.add call $fs_rx_escape_end return
             end
             local.get $c i32.const 40 i32.eq if
               local.get $pos i32.const 3 i32.add local.get $end i32.ge_s if i32.const -1 return end
               local.get $src local.get $pos i32.const 1 i32.add {CODE} i32.const 63 i32.ne if i32.const -1 return end
               local.get $src local.get $pos i32.const 2 i32.add {CODE} i32.const 58 i32.ne if i32.const -1 return end
               local.get $src local.get $pos i32.const 3 i32.add local.get $end i32.const 0 local.get $out local.get $mode
               call $fs_rx_unit_union local.tee $e
               i32.const 0 i32.lt_s if i32.const -1 return end
               local.get $e i32.const 1 i32.add return
             end
             local.get $c i32.const 46 i32.eq if
               local.get $mode i32.const 8 i32.and i32.eqz if i32.const -1 return end
               local.get $mode i32.const 16 i32.and if
                 local.get $out i32.const 0 i64.const -1 array.set $I64Array
                 local.get $out i32.const 1 i64.const -1 array.set $I64Array
                 local.get $out i32.const 2 i64.const 7 array.set $I64Array
               else
                 local.get $out i32.const 0 i64.const -9217 array.set $I64Array
                 local.get $out i32.const 1 i64.const -1 array.set $I64Array
                 local.get $out i32.const 2 i64.const 3 array.set $I64Array
               end
               local.get $pos i32.const 1 i32.add return
             end
             local.get $c i32.const 128 i32.ge_u if i32.const -1 return end
             local.get $c i32.const 36 i32.eq
             local.get $c i32.const 40 i32.sub i32.const 4 i32.lt_u i32.or
             local.get $c i32.const 63 i32.eq i32.or
             local.get $c i32.const 93 i32.eq i32.or
             local.get $c i32.const 94 i32.eq i32.or
             local.get $c i32.const 123 i32.sub i32.const 3 i32.lt_u i32.or
             if i32.const -1 return end
             local.get $out i32.const 0 local.get $c call $fs_rx_set
             local.get $mode i32.const 4 i32.and if
               local.get $out i32.const 1
               local.get $out i32.const 1 array.get $I64Array call $fs_rx_fold_icase
               array.set $I64Array
             end
             local.get $pos i32.const 1 i32.add"
        ),
    );
    // Single-unit alternation `arm (| arm)*`, returning `end` when `top != 0`
    // or the closing `')'` index when `top == 0`, with union in `out[0..3]`.
    raw(
        module,
        "fs_rx_unit_union",
        &[
            ("$src", T::Anyref),
            ("$pos", T::I32),
            ("$end", T::I32),
            ("$top", T::I32),
            ("$out", out.clone()),
            ("$mode", T::I32),
        ],
        Some(T::I32),
        &[
            ("$next", T::I32),
            ("$ch", T::I32),
            ("$ulo", T::I64),
            ("$uhi", T::I64),
            ("$una", T::I64),
        ],
        &format!(
            "loop $arms
               local.get $src local.get $pos local.get $end local.get $out local.get $mode
               call $fs_rx_atom_mode local.tee $next
               i32.const 0 i32.lt_s if i32.const -1 return end
               local.get $ulo local.get $out i32.const 0 array.get $I64Array i64.or local.set $ulo
               local.get $uhi local.get $out i32.const 1 array.get $I64Array i64.or local.set $uhi
               local.get $una local.get $out i32.const 2 array.get $I64Array i64.or local.tee $una
               call $fs_rx_na_ok i32.eqz if i32.const -1 return end
               local.get $next local.get $end i32.ge_s if
                 local.get $top if
                   local.get $out i32.const 0 local.get $ulo array.set $I64Array
                   local.get $out i32.const 1 local.get $uhi array.set $I64Array
                   local.get $out i32.const 2 local.get $una array.set $I64Array
                   local.get $end return
                 end
                 i32.const -1 return
               end
               local.get $src local.get $next {CODE} local.tee $ch
               i32.const 41 i32.eq if
                 local.get $top if i32.const -1 return end
                 local.get $out i32.const 0 local.get $ulo array.set $I64Array
                 local.get $out i32.const 1 local.get $uhi array.set $I64Array
                 local.get $out i32.const 2 local.get $una array.set $I64Array
                 local.get $next return
               end
               local.get $ch i32.const 124 i32.ne if i32.const -1 return end
               local.get $next i32.const 1 i32.add local.set $pos
               br $arms
             end
             unreachable"
        ),
    );
    raw(
        module,
        "fs_rx_atom",
        &[("$src", T::Anyref), ("$pos", T::I32), ("$end", T::I32), ("$out", out.clone())],
        Some(T::I32),
        &[],
        "local.get $src local.get $pos local.get $end local.get $out i32.const 0 call $fs_rx_atom_mode",
    );
    // The quantifier at `pos` for anchored filters: (position after it << 2) | kind,
    // where kind is 0 (none), 1 (`+`, at least once) or 2 (possibly none, or unknown).
    raw(
        module,
        "fs_rx_quant",
        &[("$src", T::Anyref), ("$pos", T::I32), ("$end", T::I32)],
        Some(T::I32),
        &[("$c", T::I32)],
        &format!(
            "local.get $pos local.get $end i32.ge_s if local.get $pos i32.const 2 i32.shl return end
             local.get $src local.get $pos {CODE} local.tee $c
             i32.const 43 i32.eq if
               local.get $pos i32.const 1 i32.add local.tee $pos local.get $end i32.lt_s if
                 local.get $src local.get $pos {CODE} i32.const 63 i32.eq if
                   local.get $pos i32.const 1 i32.add local.set $pos
                 end
               end
               local.get $pos i32.const 2 i32.shl i32.const 1 i32.or return
             end
             local.get $c i32.const 42 i32.eq local.get $c i32.const 63 i32.eq i32.or local.get $c i32.const 123 i32.eq i32.or
             if local.get $pos i32.const 2 i32.shl i32.const 2 i32.or return end
             local.get $pos i32.const 2 i32.shl"
        ),
    );
    raw(
        module,
        "fs_rx_skip_class",
        &[("$src", T::Anyref), ("$pos", T::I32), ("$end", T::I32)],
        Some(T::I32),
        &[("$c", T::I32)],
        &format!(
            "local.get $pos i32.const 1 i32.add local.tee $pos local.get $end i32.lt_s if
               local.get $src local.get $pos {CODE} i32.const 94 i32.eq if
                 local.get $pos i32.const 1 i32.add local.set $pos
               end
             end
             loop $scan
               local.get $pos local.get $end i32.ge_s if i32.const -1 return end
               local.get $src local.get $pos {CODE} local.tee $c
               i32.const 93 i32.eq if local.get $pos i32.const 1 i32.add return end
               local.get $pos local.get $c i32.const 92 i32.eq i32.const 1 i32.add i32.add local.set $pos
               br $scan
             end
             unreachable"
        ),
    );
    // The end of the alternative from `pos`: the `|` or `)` closing it at
    // depth zero, or `end`.
    raw(
        module,
        "fs_rx_skip_arm",
        &[("$src", T::Anyref), ("$pos", T::I32), ("$end", T::I32)],
        Some(T::I32),
        &[("$c", T::I32), ("$depth", T::I32)],
        &format!(
            "loop $scan
               local.get $pos local.get $end i32.ge_s if local.get $end return end
               local.get $src local.get $pos {CODE} local.set $c
               local.get $c i32.const 92 i32.eq if local.get $pos i32.const 2 i32.add local.set $pos br $scan end
               local.get $c i32.const 91 i32.eq if
                 local.get $src local.get $pos local.get $end call $fs_rx_skip_class local.tee $pos
                 i32.const 0 i32.lt_s if i32.const -1 return end
                 br $scan
               end
               local.get $c i32.const 40 i32.eq if local.get $depth i32.const 1 i32.add local.set $depth end
               local.get $c i32.const 41 i32.eq if
                 local.get $depth i32.eqz if local.get $pos return end
                 local.get $depth i32.const 1 i32.sub local.set $depth
               end
               local.get $c i32.const 124 i32.eq local.get $depth i32.eqz i32.and if local.get $pos return end
               local.get $pos i32.const 1 i32.add local.set $pos
               br $scan
             end
             unreachable"
        ),
    );
    // The alternatives from `pos` (each after a `^` when `top`): their first
    // units join out[4], out[5] and each first unit c's possible second units
    // out[6 + 2c], out[7 + 2c]. The position of the closing `)` (or `end`
    // when `top`), or -1.
    raw(
        module,
        "fs_rx_alt",
        &[("$src", T::Anyref), ("$pos", T::I32), ("$end", T::I32), ("$top", T::I32), ("$out", out.clone())],
        Some(T::I32),
        &[
            ("$c", T::I32),
            ("$n", T::I32),
            ("$q", T::I32),
            ("$b", T::I32),
            ("$inner", T::I32),
            ("$lo", T::I64),
            ("$hi", T::I64),
            ("$slo", T::I64),
            ("$shi", T::I64),
        ],
        &format!(
            "loop $arms
               local.get $top if
                 local.get $pos local.get $end i32.ge_s if i32.const -1 return end
                 local.get $src local.get $pos {CODE} i32.const 94 i32.ne if i32.const -1 return end
                 local.get $pos i32.const 1 i32.add local.set $pos
               end
               local.get $pos local.get $end i32.ge_s if i32.const -1 return end
               local.get $src local.get $pos {CODE} i32.const 40 i32.eq if
                 local.get $pos i32.const 1 i32.add local.tee $inner local.get $end i32.lt_s if
                   local.get $src local.get $inner {CODE} i32.const 63 i32.eq if
                     local.get $inner i32.const 1 i32.add local.get $end i32.ge_s if i32.const -1 return end
                     local.get $src local.get $inner i32.const 1 i32.add {CODE} i32.const 58 i32.ne if i32.const -1 return end
                     local.get $inner i32.const 2 i32.add local.set $inner
                   end
                 end
                 local.get $src local.get $inner local.get $end i32.const 0 local.get $out call $fs_rx_alt local.tee $n
                 i32.const 0 i32.lt_s if i32.const -1 return end
                 local.get $src local.get $n i32.const 1 i32.add local.get $end call $fs_rx_quant local.tee $q
                 i32.const 3 i32.and i32.const 2 i32.eq if i32.const -1 return end
                 local.get $q i32.const 2 i32.shr_u local.set $n
               else
                 local.get $src local.get $pos local.get $end local.get $out call $fs_rx_atom local.tee $n
                 i32.const 0 i32.lt_s if i32.const -1 return end
                 local.get $out i32.const 0 array.get $I64Array local.set $lo
                 local.get $out i32.const 1 array.get $I64Array local.set $hi
                 local.get $src local.get $n local.get $end call $fs_rx_quant local.tee $q
                 i32.const 3 i32.and local.tee $b
                 i32.const 2 i32.eq if i32.const -1 return end
                 local.get $q i32.const 2 i32.shr_u local.set $n
                 i64.const -1 local.set $slo
                 i64.const -1 local.set $shi
                 local.get $b i32.eqz if
                   local.get $n local.get $end i32.lt_s if
                     local.get $src local.get $n {CODE} i32.const 40 i32.ne if
                       local.get $src local.get $n local.get $end local.get $out call $fs_rx_atom local.tee $inner
                       i32.const 0 i32.ge_s if
                         local.get $src local.get $inner local.get $end call $fs_rx_quant
                         i32.const 3 i32.and i32.const 2 i32.ne if
                           local.get $out i32.const 0 array.get $I64Array local.set $slo
                           local.get $out i32.const 1 array.get $I64Array local.set $shi
                         end
                       end
                     end
                   end
                 end
                 i32.const 0 local.set $c
                 loop $units
                   local.get $c i32.const 64 i32.lt_u if (result i64) local.get $lo else local.get $hi end
                   local.get $c i64.extend_i32_u i64.shr_u i64.const 1 i64.and i64.eqz i32.eqz if
                     local.get $out local.get $c i32.const 1 i32.shl i32.const 6 i32.add local.tee $b
                     local.get $out local.get $b array.get $I64Array local.get $slo i64.or array.set $I64Array
                     local.get $out local.get $b i32.const 1 i32.add local.tee $b
                     local.get $out local.get $b array.get $I64Array local.get $shi i64.or array.set $I64Array
                   end
                   local.get $c i32.const 1 i32.add local.tee $c i32.const 128 i32.lt_u br_if $units
                 end
                 local.get $out i32.const 4 local.get $out i32.const 4 array.get $I64Array local.get $lo i64.or array.set $I64Array
                 local.get $out i32.const 5 local.get $out i32.const 5 array.get $I64Array local.get $hi i64.or array.set $I64Array
               end
               local.get $src local.get $n local.get $end call $fs_rx_skip_arm local.tee $n
               i32.const 0 i32.lt_s if i32.const -1 return end
               local.get $n local.get $end i32.ge_s if
                 local.get $top if local.get $end return end
                 i32.const -1 return
               end
               local.get $src local.get $n {CODE} i32.const 41 i32.eq if
                 local.get $top if i32.const -1 return end
                 local.get $n return
               end
               local.get $n i32.const 1 i32.add local.set $pos
               br $arms
             end
             unreachable"
        ),
    );
    // The number of capturing groups, or -1 for a named one.
    raw(
        module,
        "fs_rx_groups",
        &[("$src", T::Anyref), ("$end", T::I32)],
        Some(T::I32),
        &[("$i", T::I32), ("$c", T::I32), ("$n", T::I32)],
        &format!(
            "loop $scan
               local.get $i local.get $end i32.ge_s if local.get $n return end
               local.get $src local.get $i {CODE} local.tee $c
               i32.const 92 i32.eq if local.get $i i32.const 2 i32.add local.set $i br $scan end
               local.get $c i32.const 91 i32.eq if
                 local.get $src local.get $i local.get $end call $fs_rx_skip_class local.tee $i
                 i32.const 0 i32.lt_s if i32.const -1 return end
                 br $scan
               end
               local.get $c i32.const 40 i32.eq if
                 local.get $i i32.const 1 i32.add local.get $end i32.lt_s if
                   local.get $src local.get $i i32.const 1 i32.add {CODE} i32.const 63 i32.eq if
                     local.get $i i32.const 3 i32.add local.get $end i32.lt_s if
                       local.get $src local.get $i i32.const 2 i32.add {CODE} i32.const 60 i32.eq if
                         local.get $src local.get $i i32.const 3 i32.add {CODE} local.tee $c
                         i32.const 61 i32.ne local.get $c i32.const 33 i32.ne i32.and if i32.const -1 return end
                       end
                     end
                   else
                     local.get $n i32.const 1 i32.add local.set $n
                   end
                 else
                   local.get $n i32.const 1 i32.add local.set $n
                 end
               end
               local.get $i i32.const 1 i32.add local.set $i
               br $scan
             end
             unreachable"
        ),
    );
    // Whether `fs_rx_na_to_ws` can express this mask: not the spaces without
    // the separators, nor the separators with everything but the spaces.
    raw(
        module,
        "fs_rx_na_ok",
        &[("$na", T::I64)],
        Some(T::I32),
        &[],
        "local.get $na i64.const 2 i64.ne local.get $na i64.const 5 i64.ne i32.and",
    );
    // Convert 3-bit `na` mask (bit 0 = non-space >=128, bit 1 = non-LT space >=128,
    // bit 2 = U+2028/U+2029) to 5-word/step `ws` encoding:
    //   0 = none, 1 = space, 2 = all, 3 = non-space, 4 = dot (all except U+2028/U+2029),
    //   5 = U+2028/U+2029.
    raw(
        module,
        "fs_rx_na_to_ws",
        &[("$na", T::I32)],
        Some(T::I32),
        &[],
        "local.get $na i32.eqz if i32.const 0 return end
         local.get $na i32.const 6 i32.eq if i32.const 1 return end
         local.get $na i32.const 7 i32.eq if i32.const 2 return end
         local.get $na i32.const 3 i32.eq if i32.const 4 return end
         local.get $na i32.const 4 i32.eq if i32.const 5 return end
         i32.const 3",
    );
    // Compile a deterministic capture-free sequence (`1..=32` steps) into a
    // negative-tagged (`words[4] < 0`) `$I32Array` of length `6 + 5 * n`.
    raw(
        module,
        "fs_rx_parse_seq",
        &[
            ("$record", T::r#ref("$RegExpRecord")),
            ("$src", T::Anyref),
            ("$len", T::I32),
            ("$bits", T::I32),
            ("$mode", T::I32),
        ],
        Some(T::Anyref),
        &[
            ("$buf", T::ref_null("$I64Array")),
            ("$words", T::ref_null("$I32Array")),
            ("$pos", T::I32),
            ("$next", T::I32),
            ("$anchor_start", T::I32),
            ("$anchor_end", T::I32),
            ("$n", T::I32),
            ("$min_len", T::I32),
            ("$all_exact", T::I32),
            ("$qc", T::I32),
            ("$q", T::I32),
            ("$rep", T::I32),
            ("$p2", T::I32),
            ("$digits", T::I32),
            ("$i", T::I32),
            ("$k", T::I32),
            ("$base", T::I32),
            ("$wbase", T::I32),
            ("$lead", T::I32),
            ("$lo", T::I64),
            ("$hi", T::I64),
            ("$na", T::I64),
        ],
        &format!(
            "local.get $bits i32.const 96 i32.and if ref.null any return end
             local.get $src i32.const 0 local.get $len call $fs_rx_skip_arm
             local.get $len i32.ne if ref.null any return end
             i32.const 1 local.set $all_exact
             local.get $src i32.const 0 {CODE} i32.const 94 i32.eq if
               local.get $bits i32.const 8 i32.and if ref.null any return end
               i32.const 1 local.set $anchor_start
               i32.const 1 local.set $pos
             end
             i32.const 132 array.new_default $I64Array local.set $buf
             block $steps_done
               loop $steps
                 local.get $pos local.get $len i32.ge_s br_if $steps_done
                 local.get $pos i32.const 1 i32.add local.get $len i32.eq if
                   local.get $src local.get $pos {CODE} i32.const 36 i32.eq if
                     local.get $bits i32.const 8 i32.and if ref.null any return end
                     i32.const 1 local.set $anchor_end
                     local.get $len local.set $pos
                     br $steps_done
                   end
                 end
                 local.get $n i32.const 32 i32.ge_s if ref.null any return end
                 local.get $src local.get $pos local.get $len local.get $buf ref.as_non_null local.get $mode
                 call $fs_rx_atom_mode local.tee $next
                 i32.const 0 i32.lt_s if ref.null any return end
                 local.get $buf i32.const 0 array.get $I64Array local.set $lo
                 local.get $buf i32.const 1 array.get $I64Array local.set $hi
                 local.get $buf i32.const 2 array.get $I64Array local.set $na
                 local.get $lo local.get $hi i64.or local.get $na i64.or i64.eqz if ref.null any return end
                 i32.const 1 local.set $rep
                 i32.const 0 local.set $q
                 local.get $next local.set $pos
                 local.get $next local.get $len i32.lt_s if
                   local.get $src local.get $next {CODE} local.tee $qc
                   i32.const 43 i32.eq if
                     local.get $next i32.const 1 i32.add local.tee $pos local.get $len i32.lt_s if
                       local.get $src local.get $pos {CODE} i32.const 63 i32.eq if ref.null any return end
                     end
                     i32.const 1 local.set $q
                     i32.const 0 local.set $all_exact
                   else
                     local.get $qc i32.const 42 i32.eq if
                       local.get $next i32.const 1 i32.add local.tee $pos local.get $len i32.lt_s if
                         local.get $src local.get $pos {CODE} i32.const 63 i32.eq if ref.null any return end
                       end
                       i32.const 2 local.set $q
                       i32.const 0 local.set $all_exact
                     else
                       local.get $qc i32.const 63 i32.eq if
                         local.get $next i32.const 1 i32.add local.tee $pos local.get $len i32.lt_s if
                           local.get $src local.get $pos {CODE} i32.const 63 i32.eq if ref.null any return end
                         end
                         i32.const 3 local.set $q
                         i32.const 0 local.set $all_exact
                       else
                         local.get $qc i32.const 123 i32.eq if
                           local.get $next i32.const 1 i32.add local.set $p2
                           i32.const 0 local.set $rep
                           i32.const 0 local.set $digits
                           block $end_num
                             loop $num
                               local.get $p2 local.get $len i32.ge_s br_if $end_num
                               local.get $src local.get $p2 {CODE} i32.const 48 i32.sub local.tee $qc
                               i32.const 10 i32.ge_u br_if $end_num
                               local.get $rep i32.const 10 i32.mul local.get $qc i32.add local.tee $rep
                               i32.const 16 i32.gt_s if ref.null any return end
                               local.get $digits i32.const 1 i32.add local.set $digits
                               local.get $p2 i32.const 1 i32.add local.set $p2
                               br $num
                             end
                           end
                           local.get $digits i32.eqz local.get $rep i32.eqz i32.or
                           local.get $p2 local.get $len i32.ge_s i32.or if ref.null any return end
                           local.get $src local.get $p2 {CODE} i32.const 125 i32.ne if ref.null any return end
                           local.get $p2 i32.const 1 i32.add local.tee $pos local.get $len i32.lt_s if
                             local.get $src local.get $pos {CODE} i32.const 63 i32.eq if ref.null any return end
                           end
                           local.get $n local.get $rep i32.add i32.const 32 i32.gt_s if ref.null any return end
                         end
                       end
                     end
                   end
                 end
                 loop $emit
                   local.get $n i32.const 2 i32.shl i32.const 4 i32.add local.set $base
                   local.get $buf local.get $base local.get $lo array.set $I64Array
                   local.get $buf local.get $base i32.const 1 i32.add local.get $hi array.set $I64Array
                   local.get $buf local.get $base i32.const 2 i32.add local.get $na array.set $I64Array
                   local.get $buf local.get $base i32.const 3 i32.add local.get $q i64.extend_i32_u array.set $I64Array
                   local.get $n i32.const 1 i32.add local.set $n
                   local.get $q i32.const 1 i32.le_u if
                     local.get $min_len i32.const 1 i32.add local.set $min_len
                   end
                   local.get $rep i32.const 1 i32.sub local.tee $rep i32.const 0 i32.gt_s br_if $emit
                 end
                 br $steps
               end
             end
             local.get $n i32.eqz local.get $pos local.get $len i32.ne i32.or if ref.null any return end
             i32.const 0 local.set $i
             block $checked
               loop $check
                 local.get $i local.get $n i32.ge_s br_if $checked
                 local.get $i i32.const 2 i32.shl i32.const 4 i32.add local.set $base
                 local.get $buf local.get $base i32.const 3 i32.add array.get $I64Array i32.wrap_i64 local.set $q
                 local.get $q i32.eqz i32.eqz local.get $i i32.const 1 i32.add local.get $n i32.lt_s i32.and if
                   local.get $anchor_start i32.eqz if
                     local.get $q i32.const 1 i32.eq local.get $q i32.const 2 i32.eq i32.or if
                       ref.null any return
                     end
                   end
                   local.get $buf local.get $base array.get $I64Array local.set $lo
                   local.get $buf local.get $base i32.const 1 i32.add array.get $I64Array local.set $hi
                   local.get $buf local.get $base i32.const 2 i32.add array.get $I64Array local.set $na
                   local.get $i i32.const 1 i32.add local.set $k
                   block $next_i
                     loop $disjoint
                       local.get $k local.get $n i32.ge_s br_if $next_i
                       local.get $k i32.const 2 i32.shl i32.const 4 i32.add local.set $wbase
                       local.get $buf local.get $wbase array.get $I64Array local.get $lo i64.and
                       local.get $buf local.get $wbase i32.const 1 i32.add array.get $I64Array local.get $hi i64.and i64.or
                       local.get $buf local.get $wbase i32.const 2 i32.add array.get $I64Array local.get $na i64.and i64.or
                       i64.eqz i32.eqz if ref.null any return end
                       local.get $buf local.get $wbase i32.const 3 i32.add array.get $I64Array i32.wrap_i64
                       i32.const 1 i32.le_u br_if $next_i
                       local.get $k i32.const 1 i32.add local.set $k
                       br $disjoint
                     end
                   end
                 end
                 local.get $i i32.const 1 i32.add local.set $i
                 br $check
               end
             end
             i32.const -1 local.set $lead
             local.get $buf i32.const 7 array.get $I64Array i32.wrap_i64 i32.const 1 i32.le_u
             local.get $buf i32.const 6 array.get $I64Array i64.eqz i32.and if
               local.get $buf i32.const 4 array.get $I64Array local.tee $lo i64.popcnt
               local.get $buf i32.const 5 array.get $I64Array local.tee $hi i64.popcnt
               i64.add i64.const 1 i64.eq if
                 local.get $lo i64.eqz i32.eqz if (result i32)
                   local.get $lo i64.ctz i32.wrap_i64
                 else
                   local.get $hi i64.ctz i32.wrap_i64 i32.const 64 i32.add
                 end
                 local.set $lead
               else
                 i32.const -2 local.set $lead
               end
             end
             local.get $n i32.const 5 i32.mul i32.const 6 i32.add array.new_default $I32Array local.set $words
             local.get $words i32.const 4
             i32.const -2147483648
             local.get $anchor_start i32.or
             local.get $anchor_end i32.const 1 i32.shl i32.or
             local.get $n i32.const 2 i32.shl i32.or
             local.get $min_len i32.const 8 i32.shl i32.or
             local.get $anchor_start i32.eqz local.get $anchor_end i32.and local.get $all_exact i32.and
             i32.const 16 i32.shl i32.or
             array.set $I32Array
             local.get $words i32.const 5 local.get $lead array.set $I32Array
             i32.const 0 local.set $i
             loop $copy
               local.get $i i32.const 2 i32.shl i32.const 4 i32.add local.set $base
               local.get $i i32.const 5 i32.mul i32.const 6 i32.add local.set $wbase
               local.get $buf local.get $base array.get $I64Array local.set $lo
               local.get $buf local.get $base i32.const 1 i32.add array.get $I64Array local.set $hi
               local.get $words local.get $wbase local.get $lo i32.wrap_i64 array.set $I32Array
               local.get $words local.get $wbase i32.const 1 i32.add local.get $lo i64.const 32 i64.shr_u i32.wrap_i64 array.set $I32Array
               local.get $words local.get $wbase i32.const 2 i32.add local.get $hi i32.wrap_i64 array.set $I32Array
               local.get $words local.get $wbase i32.const 3 i32.add local.get $hi i64.const 32 i64.shr_u i32.wrap_i64 array.set $I32Array
               local.get $words local.get $wbase i32.const 4 i32.add
               local.get $buf local.get $base i32.const 3 i32.add array.get $I64Array i32.wrap_i64
               local.get $buf local.get $base i32.const 2 i32.add array.get $I64Array i32.wrap_i64 call $fs_rx_na_to_ws
               i32.const 2 i32.shl i32.or
               array.set $I32Array
               local.get $i i32.const 1 i32.add local.tee $i local.get $n i32.lt_s br_if $copy
             end
             local.get $record i32.const 0 struct.set $RegExpRecord $groups
             local.get $words"
        ),
    );
    // Compile a deterministic `^`-anchored capture sequence (`1..=6` unnamed groups,
    // `1..=16` steps, optional `( ... )?` / `(?: ... )?` blocks, optional `$`)
    // when `!multiline && !(u|v)` (`(bits & 104) == 0`) into a `(words[4] & 7) == 2`
    // `$I32Array` of length `6 + 5 * n`.
    raw(
        module,
        "fs_rx_parse_cap",
        &[
            ("$record", T::r#ref("$RegExpRecord")),
            ("$src", T::Anyref),
            ("$len", T::I32),
            ("$bits", T::I32),
            ("$mode", T::I32),
        ],
        Some(T::Anyref),
        &[
            ("$buf", T::ref_null("$I64Array")),
            ("$words", T::ref_null("$I32Array")),
            ("$pos", T::I32),
            ("$next", T::I32),
            ("$anchor_end", T::I32),
            ("$n", T::I32),
            ("$groups", T::I32),
            ("$cur_cap", T::I32),
            ("$pending_open", T::I32),
            ("$g_depth", T::I32),
            ("$g0_start", T::I32),
            ("$g0_cap", T::I32),
            ("$g1_start", T::I32),
            ("$g1_cap", T::I32),
            ("$g_start", T::I32),
            ("$g_cap", T::I32),
            ("$opt_id", T::I32),
            ("$opt_gid", T::I32),
            ("$min_len", T::I32),
            ("$limit", T::I32),
            ("$ch", T::I32),
            ("$qc", T::I32),
            ("$q", T::I32),
            ("$rep", T::I32),
            ("$p2", T::I32),
            ("$digits", T::I32),
            ("$i", T::I32),
            ("$k", T::I32),
            ("$base", T::I32),
            ("$wbase", T::I32),
            ("$info", T::I32),
            ("$opt_i", T::I32),
            ("$kinfo", T::I32),
            ("$opt_k", T::I32),
            ("$lead", T::I32),
            ("$lo", T::I64),
            ("$hi", T::I64),
            ("$na", T::I64),
        ],
        &format!(
            "local.get $bits i32.const 104 i32.and if ref.null any return end
             local.get $len i32.const 4 i32.lt_s if ref.null any return end
             local.get $src i32.const 0 {CODE} i32.const 94 i32.ne if ref.null any return end
             local.get $src i32.const 0 local.get $len call $fs_rx_skip_arm
             local.get $len i32.ne if ref.null any return end
             i32.const 1 local.set $pos
             i32.const 100 array.new_default $I64Array local.set $buf
             block $tokens_done
               loop $tokens
                 local.get $pos local.get $len i32.ge_s br_if $tokens_done
                 local.get $g_depth i32.eqz local.get $pos i32.const 1 i32.add local.get $len i32.eq i32.and if
                   local.get $src local.get $pos {CODE} i32.const 36 i32.eq if
                     i32.const 1 local.set $anchor_end
                     local.get $len local.set $pos
                     br $tokens_done
                   end
                 end
                 local.get $src local.get $pos {CODE} local.tee $ch
                 i32.const 41 i32.eq if
                   local.get $g_depth i32.eqz if ref.null any return end
                   local.get $g_depth i32.const 1 i32.sub local.tee $g_depth
                   i32.eqz if
                     local.get $g0_start local.set $g_start
                     local.get $g0_cap local.set $g_cap
                   else
                     local.get $g1_start local.set $g_start
                     local.get $g1_cap local.set $g_cap
                   end
                   local.get $n local.get $g_start i32.le_s if ref.null any return end
                   local.get $g_cap if
                     i32.const 0 local.set $cur_cap
                     local.get $n i32.const 1 i32.sub i32.const 5 i32.mul i32.const 7 i32.add local.set $base
                     local.get $buf local.get $base
                     local.get $buf local.get $base array.get $I64Array
                     local.get $g_cap i32.const 8 i32.shl i64.extend_i32_u i64.or
                     array.set $I64Array
                   end
                   local.get $pos i32.const 1 i32.add local.tee $pos local.get $len i32.lt_s if
                     local.get $src local.get $pos {CODE} local.tee $qc
                     i32.const 63 i32.eq if
                       local.get $pos i32.const 1 i32.add local.tee $pos local.get $len i32.lt_s if
                         local.get $src local.get $pos {CODE} i32.const 63 i32.eq if ref.null any return end
                       end
                       local.get $g_start i32.const 5 i32.mul i32.const 4 i32.add local.set $base
                       local.get $buf local.get $base i32.const 3 i32.add array.get $I64Array i32.wrap_i64
                       i32.const 3 i32.and i32.const 1 i32.gt_u if ref.null any return end
                       i32.const 0 local.set $opt_gid
                       local.get $g_start local.set $k
                       loop $scan_opt
                         local.get $k i32.const 5 i32.mul i32.const 4 i32.add local.set $wbase
                         local.get $buf local.get $wbase i32.const 4 i32.add array.get $I64Array i64.eqz i32.eqz
                         if ref.null any return end
                         local.get $buf local.get $wbase i32.const 3 i32.add array.get $I64Array i32.wrap_i64
                         i32.const 5 i32.shr_u i32.const 7 i32.and local.tee $i
                         if
                           local.get $opt_gid local.get $opt_gid local.get $i i32.ne i32.and
                           if ref.null any return end
                           local.get $i local.set $opt_gid
                         end
                         local.get $k i32.const 1 i32.add local.tee $k local.get $n i32.lt_s br_if $scan_opt
                       end
                       local.get $opt_id i32.const 1 i32.add local.set $opt_id
                       local.get $g_start local.set $k
                       loop $mark_opt
                         local.get $buf local.get $k i32.const 5 i32.mul i32.const 8 i32.add
                         local.get $opt_id i64.extend_i32_u array.set $I64Array
                         local.get $k i32.const 1 i32.add local.tee $k local.get $n i32.lt_s br_if $mark_opt
                       end
                       local.get $buf local.get $base i32.const 3 i32.add
                       local.get $buf local.get $base i32.const 3 i32.add array.get $I64Array
                       i32.const 2048 local.get $n i32.const 12 i32.shl i32.or
                       local.get $opt_gid i32.const 17 i32.shl i32.or i64.extend_i32_u i64.or
                       array.set $I64Array
                     else
                       local.get $qc i32.const 42 i32.eq
                       local.get $qc i32.const 43 i32.eq i32.or
                       local.get $qc i32.const 123 i32.eq i32.or
                       if ref.null any return end
                     end
                   end
                   br $tokens
                 end
                 i32.const -1 local.set $next
                 local.get $ch i32.const 40 i32.eq if
                   local.get $src local.get $pos local.get $len local.get $buf ref.as_non_null local.get $mode
                   call $fs_rx_atom_mode local.tee $next
                   i32.const 0 i32.lt_s if
                     local.get $g_depth i32.const 2 i32.ge_s if ref.null any return end
                     local.get $pos i32.const 1 i32.add local.get $len i32.ge_s if ref.null any return end
                     local.get $src local.get $pos i32.const 1 i32.add {CODE} i32.const 63 i32.eq if
                       local.get $pos i32.const 3 i32.add local.get $len i32.gt_s if ref.null any return end
                       local.get $src local.get $pos i32.const 2 i32.add {CODE} i32.const 58 i32.ne if ref.null any return end
                       local.get $src local.get $pos i32.const 3 i32.add local.get $len call $fs_rx_skip_arm local.tee $i
                       local.get $len i32.ge_s if ref.null any return end
                       local.get $src local.get $i {CODE} i32.const 41 i32.ne if ref.null any return end
                       i32.const 0 local.set $g_cap
                       local.get $pos i32.const 3 i32.add local.set $pos
                     else
                       local.get $cur_cap if ref.null any return end
                       local.get $src local.get $pos i32.const 1 i32.add local.get $len call $fs_rx_skip_arm local.tee $i
                       local.get $len i32.ge_s if ref.null any return end
                       local.get $src local.get $i {CODE} i32.const 41 i32.ne if ref.null any return end
                       local.get $groups i32.const 1 i32.add local.tee $groups
                       i32.const 6 i32.gt_s if ref.null any return end
                       local.get $groups local.tee $g_cap local.tee $cur_cap local.set $pending_open
                       local.get $pos i32.const 1 i32.add local.set $pos
                     end
                     local.get $g_depth i32.eqz if
                       local.get $n local.set $g0_start
                       local.get $g_cap local.set $g0_cap
                     else
                       local.get $n local.set $g1_start
                       local.get $g_cap local.set $g1_cap
                     end
                     local.get $g_depth i32.const 1 i32.add local.set $g_depth
                     br $tokens
                   end
                 else
                   local.get $src local.get $pos local.get $len local.get $buf ref.as_non_null local.get $mode
                   call $fs_rx_atom_mode local.set $next
                 end
                 local.get $next i32.const 0 i32.lt_s
                 local.get $n i32.const 16 i32.ge_s i32.or if ref.null any return end
                 local.get $buf i32.const 0 array.get $I64Array local.set $lo
                 local.get $buf i32.const 1 array.get $I64Array local.set $hi
                 local.get $buf i32.const 2 array.get $I64Array local.set $na
                 local.get $lo local.get $hi i64.or local.get $na i64.or i64.eqz if ref.null any return end
                 i32.const 1 local.set $rep
                 i32.const 0 local.set $q
                 local.get $next local.set $pos
                 local.get $next local.get $len i32.lt_s if
                   local.get $src local.get $next {CODE} local.tee $qc
                   i32.const 43 i32.eq if
                     local.get $next i32.const 1 i32.add local.tee $pos local.get $len i32.lt_s if
                       local.get $src local.get $pos {CODE} i32.const 63 i32.eq if ref.null any return end
                     end
                     i32.const 1 local.set $q
                   else
                     local.get $qc i32.const 42 i32.eq if
                       local.get $next i32.const 1 i32.add local.tee $pos local.get $len i32.lt_s if
                         local.get $src local.get $pos {CODE} i32.const 63 i32.eq if ref.null any return end
                       end
                       i32.const 2 local.set $q
                     else
                       local.get $qc i32.const 63 i32.eq if
                         local.get $next i32.const 1 i32.add local.tee $pos local.get $len i32.lt_s if
                           local.get $src local.get $pos {CODE} i32.const 63 i32.eq if ref.null any return end
                         end
                         i32.const 3 local.set $q
                       else
                         local.get $qc i32.const 123 i32.eq if
                           local.get $next i32.const 1 i32.add local.set $p2
                           i32.const 0 local.set $rep
                           i32.const 0 local.set $digits
                           block $end_num
                             loop $num
                               local.get $p2 local.get $len i32.ge_s br_if $end_num
                               local.get $src local.get $p2 {CODE} i32.const 48 i32.sub local.tee $qc
                               i32.const 10 i32.ge_u br_if $end_num
                               local.get $rep i32.const 10 i32.mul local.get $qc i32.add local.tee $rep
                               i32.const 8 i32.gt_s if ref.null any return end
                               local.get $digits i32.const 1 i32.add local.set $digits
                               local.get $p2 i32.const 1 i32.add local.set $p2
                               br $num
                             end
                           end
                           local.get $digits i32.eqz local.get $rep i32.eqz i32.or
                           local.get $p2 local.get $len i32.ge_s i32.or if ref.null any return end
                           local.get $src local.get $p2 {CODE} i32.const 125 i32.ne if ref.null any return end
                           local.get $p2 i32.const 1 i32.add local.tee $pos local.get $len i32.lt_s if
                             local.get $src local.get $pos {CODE} i32.const 63 i32.eq if ref.null any return end
                           end
                           local.get $n local.get $rep i32.add i32.const 16 i32.gt_s if ref.null any return end
                         end
                       end
                     end
                   end
                 end
                 loop $emit
                   local.get $n i32.const 5 i32.mul i32.const 4 i32.add local.set $base
                   local.get $buf local.get $base local.get $lo array.set $I64Array
                   local.get $buf local.get $base i32.const 1 i32.add local.get $hi array.set $I64Array
                   local.get $buf local.get $base i32.const 2 i32.add local.get $na array.set $I64Array
                   local.get $buf local.get $base i32.const 3 i32.add
                   local.get $q local.get $pending_open i32.const 5 i32.shl i32.or i64.extend_i32_u
                   array.set $I64Array
                   local.get $buf local.get $base i32.const 4 i32.add i64.const 0 array.set $I64Array
                   i32.const 0 local.set $pending_open
                   local.get $n i32.const 1 i32.add local.set $n
                   local.get $rep i32.const 1 i32.sub local.tee $rep i32.const 0 i32.gt_s br_if $emit
                 end
                 br $tokens
               end
             end
             local.get $g_depth local.get $n i32.eqz i32.or
             local.get $groups i32.eqz i32.or
             local.get $pos local.get $len i32.ne i32.or
             if ref.null any return end
             i32.const 0 local.set $i
             loop $count_min
               local.get $i i32.const 5 i32.mul i32.const 4 i32.add local.set $base
               local.get $buf local.get $base i32.const 4 i32.add array.get $I64Array i64.eqz if
                 local.get $buf local.get $base i32.const 3 i32.add array.get $I64Array i32.wrap_i64
                 i32.const 3 i32.and i32.const 1 i32.le_u if
                   local.get $min_len i32.const 1 i32.add local.set $min_len
                 end
               end
               local.get $i i32.const 1 i32.add local.tee $i local.get $n i32.lt_s br_if $count_min
             end
             local.get $n local.set $limit
             local.get $anchor_end if
               local.get $n i32.const 1 i32.sub i32.const 5 i32.mul i32.const 4 i32.add local.set $base
               local.get $buf local.get $base i32.const 4 i32.add array.get $I64Array i64.eqz if
                 local.get $buf local.get $base i32.const 3 i32.add array.get $I64Array i32.wrap_i64
                 i32.const 3 i32.and i32.const 2 i32.eq if
                   local.get $n i32.const 1 i32.sub local.set $limit
                 end
               end
             end
             i32.const 0 local.set $i
             block $checked
               loop $check
                 local.get $i local.get $limit i32.ge_s br_if $checked
                 local.get $i i32.const 5 i32.mul i32.const 4 i32.add local.set $base
                 local.get $buf local.get $base array.get $I64Array local.set $lo
                 local.get $buf local.get $base i32.const 1 i32.add array.get $I64Array local.set $hi
                 local.get $buf local.get $base i32.const 2 i32.add array.get $I64Array local.set $na
                 local.get $buf local.get $base i32.const 3 i32.add array.get $I64Array i32.wrap_i64 local.set $info
                 local.get $buf local.get $base i32.const 4 i32.add array.get $I64Array i32.wrap_i64 local.set $opt_i
                 local.get $info i32.const 3 i32.and if
                   local.get $i i32.const 1 i32.add local.set $k
                   block $done_q
                     loop $disjoint_q
                       local.get $k local.get $limit i32.ge_s br_if $done_q
                       local.get $k i32.const 5 i32.mul i32.const 4 i32.add local.set $wbase
                       local.get $buf local.get $wbase array.get $I64Array local.get $lo i64.and
                       local.get $buf local.get $wbase i32.const 1 i32.add array.get $I64Array local.get $hi i64.and i64.or
                       local.get $buf local.get $wbase i32.const 2 i32.add array.get $I64Array local.get $na i64.and i64.or
                       i64.eqz i32.eqz if ref.null any return end
                       local.get $buf local.get $wbase i32.const 3 i32.add array.get $I64Array i32.wrap_i64 local.set $kinfo
                       local.get $buf local.get $wbase i32.const 4 i32.add array.get $I64Array i32.wrap_i64 local.tee $opt_k
                       local.get $opt_k local.get $opt_i i32.ne i32.and if
                         local.get $kinfo i32.const 12 i32.shr_u i32.const 31 i32.and local.set $k
                       else
                         local.get $kinfo i32.const 3 i32.and i32.const 1 i32.le_u br_if $done_q
                         local.get $k i32.const 1 i32.add local.set $k
                       end
                       br $disjoint_q
                     end
                   end
                 end
                 local.get $info i32.const 2048 i32.and if
                   local.get $info i32.const 12 i32.shr_u i32.const 31 i32.and local.set $k
                   block $done_opt
                     loop $disjoint_opt
                       local.get $k local.get $limit i32.ge_s br_if $done_opt
                       local.get $k i32.const 5 i32.mul i32.const 4 i32.add local.set $wbase
                       local.get $buf local.get $wbase array.get $I64Array local.get $lo i64.and
                       local.get $buf local.get $wbase i32.const 1 i32.add array.get $I64Array local.get $hi i64.and i64.or
                       local.get $buf local.get $wbase i32.const 2 i32.add array.get $I64Array local.get $na i64.and i64.or
                       i64.eqz i32.eqz if ref.null any return end
                       local.get $buf local.get $wbase i32.const 3 i32.add array.get $I64Array i32.wrap_i64 local.set $kinfo
                       local.get $buf local.get $wbase i32.const 4 i32.add array.get $I64Array i32.wrap_i64 if
                         local.get $kinfo i32.const 12 i32.shr_u i32.const 31 i32.and local.set $k
                       else
                         local.get $kinfo i32.const 3 i32.and i32.const 1 i32.le_u br_if $done_opt
                         local.get $k i32.const 1 i32.add local.set $k
                       end
                       br $disjoint_opt
                     end
                   end
                 end
                 local.get $i i32.const 1 i32.add local.set $i
                 br $check
               end
             end
             i32.const -1 local.set $lead
             local.get $buf i32.const 8 array.get $I64Array i64.eqz
             local.get $buf i32.const 7 array.get $I64Array i32.wrap_i64 i32.const 3 i32.and i32.const 1 i32.le_u i32.and
             local.get $buf i32.const 6 array.get $I64Array i64.eqz i32.and if
               local.get $buf i32.const 4 array.get $I64Array local.tee $lo i64.popcnt
               local.get $buf i32.const 5 array.get $I64Array local.tee $hi i64.popcnt
               i64.add i64.const 1 i64.eq if
                 local.get $lo i64.eqz i32.eqz if (result i32)
                   local.get $lo i64.ctz i32.wrap_i64
                 else
                   local.get $hi i64.ctz i32.wrap_i64 i32.const 64 i32.add
                 end
                 local.set $lead
               else
                 i32.const -2 local.set $lead
               end
             end
             local.get $n i32.const 5 i32.mul i32.const 6 i32.add array.new_default $I32Array local.set $words
             local.get $words i32.const 4
             i32.const 2
             local.get $anchor_end i32.const 3 i32.shl i32.or
             local.get $groups i32.const 4 i32.shl i32.or
             local.get $n i32.const 8 i32.shl i32.or
             local.get $min_len i32.const 14 i32.shl i32.or
             array.set $I32Array
             local.get $words i32.const 5 local.get $lead array.set $I32Array
             i32.const 0 local.set $i
             loop $copy
               local.get $i i32.const 5 i32.mul i32.const 4 i32.add local.set $base
               local.get $i i32.const 5 i32.mul i32.const 6 i32.add local.set $wbase
               local.get $buf local.get $base array.get $I64Array local.set $lo
               local.get $buf local.get $base i32.const 1 i32.add array.get $I64Array local.set $hi
               local.get $words local.get $wbase local.get $lo i32.wrap_i64 array.set $I32Array
               local.get $words local.get $wbase i32.const 1 i32.add local.get $lo i64.const 32 i64.shr_u i32.wrap_i64 array.set $I32Array
               local.get $words local.get $wbase i32.const 2 i32.add local.get $hi i32.wrap_i64 array.set $I32Array
               local.get $words local.get $wbase i32.const 3 i32.add local.get $hi i64.const 32 i64.shr_u i32.wrap_i64 array.set $I32Array
               local.get $words local.get $wbase i32.const 4 i32.add
               local.get $buf local.get $base i32.const 3 i32.add array.get $I64Array i32.wrap_i64
               local.get $buf local.get $base i32.const 2 i32.add array.get $I64Array i32.wrap_i64 call $fs_rx_na_to_ws
               i32.const 2 i32.shl i32.or
               array.set $I32Array
               local.get $i i32.const 1 i32.add local.tee $i local.get $n i32.lt_s br_if $copy
             end
             local.get $record local.get $groups struct.set $RegExpRecord $groups
             local.get $words"
        ),
    );
    // Classifier entry:
    //   1. Single-unit classes, escapes, `.`, and single-unit `|` alternations -> 4- or 5-word `$I32Array`.
    //   2. Deterministic capture-free sequences (`^`, `$`, greedy `+`/`*`/`?`/`{n}`) -> `words[4] < 0`.
    //   3. Deterministic `^`-anchored capture sequences (`1..=6` groups) -> `(words[4] & 7) == 2`.
    //   4. General `^` anchored-prefix filter with captures -> `words[4] == 1`.
    raw(
        module,
        "fs_regexp_fast_class",
        &[("$record", T::r#ref("$RegExpRecord"))],
        Some(T::Anyref),
        &[
            ("$bits", T::I32),
            ("$mode", T::I32),
            ("$src", T::Anyref),
            ("$len", T::I32),
            ("$c", T::I32),
            ("$j", T::I32),
            ("$g", T::I32),
            ("$k", T::I32),
            ("$lo", T::I64),
            ("$hi", T::I64),
            ("$s", T::I64),
            ("$out", T::ref_null("$I64Array")),
            ("$words", T::ref_null("$I32Array")),
            ("$seq", T::Anyref),
        ],
        &format!(
            "local.get $record struct.get $RegExpRecord $bits local.tee $bits
             i32.const 64 i32.and if ref.null any return end
             local.get $bits i32.const 36 i32.and i32.const 36 i32.eq if ref.null any return end
             local.get $record struct.get $RegExpRecord $source local.tee $src
             call $fs_regex_string_length local.tee $len
             i32.const 1 i32.lt_s local.get $len i32.const 256 i32.gt_s i32.or if ref.null any return end
             local.get $bits i32.const 96 i32.and i32.eqz i32.eqz i32.const 1 i32.shl
             local.get $bits i32.const 4 i32.and i32.or
             local.get $bits i32.const 96 i32.and i32.eqz i32.const 3 i32.shl i32.or
             local.get $bits i32.const 16 i32.and i32.or local.set $mode
             i32.const 3 array.new_default $I64Array local.set $out
             local.get $src i32.const 0 local.get $len i32.const 1 local.get $out ref.as_non_null local.get $mode
             call $fs_rx_unit_union local.get $len i32.eq if
               local.get $out i32.const 0 array.get $I64Array local.set $lo
               local.get $out i32.const 1 array.get $I64Array local.set $hi
               local.get $out i32.const 2 array.get $I64Array i32.wrap_i64 local.set $g
               local.get $lo local.get $hi i64.or i64.eqz local.get $g i32.eqz i32.and if ref.null any return end
               local.get $record i32.const 0 struct.set $RegExpRecord $groups
               local.get $g i32.eqz if
                 local.get $lo i32.wrap_i64 local.get $lo i64.const 32 i64.shr_u i32.wrap_i64
                 local.get $hi i32.wrap_i64 local.get $hi i64.const 32 i64.shr_u i32.wrap_i64
                 array.new_fixed $I32Array 4 return
               end
               local.get $lo i32.wrap_i64 local.get $lo i64.const 32 i64.shr_u i32.wrap_i64
               local.get $hi i32.wrap_i64 local.get $hi i64.const 32 i64.shr_u i32.wrap_i64
               local.get $g call $fs_rx_na_to_ws
               array.new_fixed $I32Array 5 return
             end
             local.get $len i32.const 2 i32.lt_s if ref.null any return end
             local.get $record local.get $src local.get $len local.get $bits local.get $mode
             call $fs_rx_parse_seq local.tee $seq
             ref.is_null i32.eqz if local.get $seq return end
             local.get $record local.get $src local.get $len local.get $bits local.get $mode
             call $fs_rx_parse_cap local.tee $seq
             ref.is_null i32.eqz if local.get $seq return end
             local.get $src i32.const 0 {CODE} i32.const 94 i32.ne if ref.null any return end
             local.get $bits i32.const 12 i32.and if ref.null any return end
             i32.const 262 array.new_default $I64Array local.set $out
             local.get $src i32.const 0 local.get $len i32.const 1 local.get $out ref.as_non_null call $fs_rx_alt
             local.get $len i32.ne if ref.null any return end
             local.get $src local.get $len call $fs_rx_groups local.tee $g
             i32.const 0 i32.lt_s if ref.null any return end
             local.get $out i32.const 4 array.get $I64Array local.tee $lo i64.popcnt
             local.get $out i32.const 5 array.get $I64Array local.tee $hi i64.popcnt
             i64.add i32.wrap_i64 local.tee $j
             i32.eqz if ref.null any return end
             i32.const 0 local.get $j i32.const 2 i32.shl i32.const 6 i32.add array.new $I32Array local.set $words
             local.get $words i32.const 0 local.get $lo i32.wrap_i64 array.set $I32Array
             local.get $words i32.const 1 local.get $lo i64.const 32 i64.shr_u i32.wrap_i64 array.set $I32Array
             local.get $words i32.const 2 local.get $hi i32.wrap_i64 array.set $I32Array
             local.get $words i32.const 3 local.get $hi i64.const 32 i64.shr_u i32.wrap_i64 array.set $I32Array
             local.get $words i32.const 4 i32.const 1 array.set $I32Array
             i32.const 6 local.set $j
             i32.const 0 local.set $c
             loop $units
               local.get $c i32.const 64 i32.lt_u if (result i64) local.get $lo else local.get $hi end
               local.get $c i64.extend_i32_u i64.shr_u i64.const 1 i64.and i64.eqz i32.eqz if
                 local.get $c i32.const 1 i32.shl i32.const 6 i32.add local.set $k
                 local.get $out local.get $k array.get $I64Array local.set $s
                 local.get $words local.get $j local.get $s i32.wrap_i64 array.set $I32Array
                 local.get $words local.get $j i32.const 1 i32.add local.get $s i64.const 32 i64.shr_u i32.wrap_i64 array.set $I32Array
                 local.get $out local.get $k i32.const 1 i32.add array.get $I64Array local.set $s
                 local.get $words local.get $j i32.const 2 i32.add local.get $s i32.wrap_i64 array.set $I32Array
                 local.get $words local.get $j i32.const 3 i32.add local.get $s i64.const 32 i64.shr_u i32.wrap_i64 array.set $I32Array
                 local.get $j i32.const 4 i32.add local.set $j
               end
               local.get $c i32.const 1 i32.add local.tee $c i32.const 128 i32.lt_u br_if $units
             end
             local.get $record local.get $g struct.set $RegExpRecord $groups
             local.get $words"
        ),
    );
    // ECMAScript white space and line terminators of 0x80 and above.
    raw(
        module,
        "fs_regexp_space_unit",
        &[("$c", T::I32)],
        Some(T::I32),
        &[],
        "local.get $c i32.const 160 i32.eq
         local.get $c i32.const 5760 i32.eq i32.or
         local.get $c i32.const 8192 i32.sub i32.const 11 i32.lt_u i32.or
         local.get $c i32.const 8232 i32.sub i32.const 2 i32.lt_u i32.or
         local.get $c i32.const 8239 i32.eq i32.or
         local.get $c i32.const 8287 i32.eq i32.or
         local.get $c i32.const 12288 i32.eq i32.or
         local.get $c i32.const 65279 i32.eq i32.or",
    );
    raw(
        module,
        "fs_rx_unit_match",
        &[("$c", T::I32), ("$lo", T::I64), ("$hi", T::I64), ("$ws", T::I32)],
        Some(T::I32),
        &[],
        "local.get $c i32.const 128 i32.lt_u if
           local.get $c i32.const 64 i32.lt_u if (result i64) local.get $lo else local.get $hi end
           local.get $c i64.extend_i32_u i64.shr_u i64.const 1 i64.and i64.eqz i32.eqz return
         end
         local.get $ws i32.const 4 i32.ge_u if
           local.get $c i32.const 8232 i32.sub i32.const 2 i32.lt_u
           local.get $ws i32.const 4 i32.eq i32.xor return
         end
         local.get $ws i32.const 1 i32.and if (result i32) local.get $c call $fs_regexp_space_unit else i32.const 0 end
         local.get $ws i32.const 1 i32.shr_u i32.xor",
    );
    let load = |k: &str, target: &str| {
        format!(
            "local.get $words {k} array.get $I32Array i64.extend_i32_u
             local.get $words {k} i32.const 1 i32.add array.get $I32Array i64.extend_i32_u i64.const 32 i64.shl i64.or
             local.set ${target}"
        )
    };
    let byte_match = "local.get $hi local.get $lo local.get $c i32.const 64 i32.ge_u select
           local.get $c i64.extend_i32_u i64.shr_u i32.wrap_i64 i32.const 1 i32.and
           local.get $ws i32.const 1 i32.and local.get $c i32.const 160 i32.eq i32.and
           local.get $ws i32.const 2 i32.ge_u i32.xor
           local.get $c i32.const 128 i32.lt_u select";
    // Next match index `>= start` and `< stop` for a 5-word 1-unit class, or -1.
    raw(
        module,
        "fs_rx_class5_next",
        &[
            ("$text", T::Anyref),
            ("$words", T::r#ref("$I32Array")),
            ("$start", T::I32),
            ("$stop", T::I32),
        ],
        Some(T::I32),
        &[
            ("$lo", T::I64),
            ("$hi", T::I64),
            ("$ws", T::I32),
            ("$i", T::I32),
            ("$base", T::I32),
            ("$c", T::I32),
            ("$str", T::ref_null("$String")),
            ("$data", T::Anyref),
            ("$bytes", T::ref_null("$StringBytes")),
            ("$chars", T::ref_null("$StringChars")),
        ],
        &format!(
            "local.get $start local.get $stop i32.ge_s if i32.const -1 return end
             {lo0} {hi0}
             local.get $words i32.const 4 array.get $I32Array local.set $ws
             local.get $start local.set $i
             local.get $text ref.test (ref $StaticString) if
               local.get $text ref.cast (ref $StaticString) struct.get $StaticString $offset local.set $base
               block $done
                 loop $scan
                   local.get $i local.get $stop i32.ge_s br_if $done
                   local.get $base local.get $i i32.const 1 i32.shl i32.add i32.load16_u $memory
                   local.get $lo local.get $hi local.get $ws call $fs_rx_unit_match
                   if local.get $i return end
                   local.get $i i32.const 1 i32.add local.set $i
                   br $scan
                 end
               end
               i32.const -1 return
             end
             local.get $text ref.cast (ref $String) local.tee $str struct.get $String $data local.tee $data
             ref.test (ref $StringRope) if
               local.get $str ref.as_non_null call $fs_string_flat local.set $data
             end
             local.get $str struct.get $String $info i32.const 536870911 i32.and local.set $base
             local.get $data ref.test (ref $StringBytes) if
               local.get $data ref.cast (ref $StringBytes) local.set $bytes
               local.get $ws i32.const 5 i32.eq if
                 local.get $bytes ref.as_non_null local.get $lo local.get $hi
                 local.get $base local.get $start i32.add local.get $base local.get $stop i32.add
                 call $fs_bytes_index_of_set local.tee $i
                 i32.const 0 i32.lt_s if i32.const -1 return end
                 local.get $i local.get $base i32.sub return
               end
               block $done
                 loop $scan
                   local.get $i local.get $stop i32.ge_s br_if $done
                   local.get $bytes local.get $base local.get $i i32.add array.get_u $StringBytes local.set $c
                   {byte_match} if local.get $i return end
                   local.get $i i32.const 1 i32.add local.set $i
                   br $scan
                 end
               end
               i32.const -1 return
             end
             local.get $data ref.cast (ref $StringChars) local.set $chars
             block $done
               loop $scan
                 local.get $i local.get $stop i32.ge_s br_if $done
                 local.get $chars local.get $base local.get $i i32.add array.get_u $StringChars
                 local.get $lo local.get $hi local.get $ws call $fs_rx_unit_match
                 if local.get $i return end
                 local.get $i i32.const 1 i32.add local.set $i
                 br $scan
               end
             end
             i32.const -1",
            lo0 = load("i32.const 0", "lo"),
            hi0 = load("i32.const 2", "hi"),
        ),
    );
    let read_unit = "local.get $kind i32.eqz if (result i32)
           local.get $bytes local.get $base local.get $cur i32.add array.get_u $StringBytes
         else
           local.get $kind i32.const 1 i32.eq if (result i32)
             local.get $base local.get $cur i32.const 1 i32.shl i32.add i32.load16_u $memory
           else
             local.get $chars local.get $base local.get $cur i32.add array.get_u $StringChars
           end
         end";
    // Execute a deterministic sequence (`words[4] < 0`) from `start` within
    // `text[0..size]`. Returns `(match_start as i64) | ((match_end as i64) << 32)`
    // on match, or `i64.const -1` on no match.
    raw(
        module,
        "fs_rx_seq_exec",
        &[
            ("$text", T::Anyref),
            ("$words", T::r#ref("$I32Array")),
            ("$start", T::I32),
            ("$size", T::I32),
            ("$sticky", T::I32),
        ],
        Some(T::I64),
        &[
            ("$hdr", T::I32),
            ("$anchor_start", T::I32),
            ("$anchor_end", T::I32),
            ("$n", T::I32),
            ("$min_len", T::I32),
            ("$fixed_end", T::I32),
            ("$lead", T::I32),
            ("$pos", T::I32),
            ("$max_pos", T::I32),
            ("$cur", T::I32),
            ("$s", T::I32),
            ("$wbase", T::I32),
            ("$info", T::I32),
            ("$q", T::I32),
            ("$ws", T::I32),
            ("$kind", T::I32),
            ("$base", T::I32),
            ("$c", T::I32),
            ("$hit", T::I32),
            ("$lo", T::I64),
            ("$hi", T::I64),
            ("$lo0", T::I64),
            ("$hi0", T::I64),
            ("$str", T::ref_null("$String")),
            ("$data", T::Anyref),
            ("$bytes", T::ref_null("$StringBytes")),
            ("$chars", T::ref_null("$StringChars")),
        ],
        &format!(
            "local.get $words i32.const 4 array.get $I32Array local.tee $hdr
             i32.const 1 i32.and local.set $anchor_start
             local.get $hdr i32.const 1 i32.shr_u i32.const 1 i32.and local.set $anchor_end
             local.get $hdr i32.const 2 i32.shr_u i32.const 63 i32.and local.set $n
             local.get $hdr i32.const 8 i32.shr_u i32.const 63 i32.and local.set $min_len
             local.get $hdr i32.const 16 i32.shr_u i32.const 1 i32.and local.set $fixed_end
             local.get $start local.get $size i32.gt_s if i64.const -1 return end
             local.get $size local.get $min_len i32.sub local.tee $max_pos
             local.get $start i32.lt_s if i64.const -1 return end
             local.get $anchor_start local.get $start i32.const 0 i32.gt_s i32.and if i64.const -1 return end
             local.get $anchor_start local.get $sticky i32.or if
               local.get $fixed_end if
                 local.get $start local.get $size local.get $n i32.sub i32.ne if i64.const -1 return end
               end
               local.get $start local.set $pos
               local.get $start local.set $max_pos
             else
               local.get $fixed_end if
                 local.get $size local.get $n i32.sub local.tee $pos local.set $max_pos
               else
                 local.get $start local.set $pos
               end
             end
             local.get $text ref.test (ref $StaticString) if
               i32.const 1 local.set $kind
               local.get $text ref.cast (ref $StaticString) struct.get $StaticString $offset local.set $base
             else
               local.get $text ref.cast (ref $String) local.tee $str struct.get $String $data local.tee $data
               ref.test (ref $StringRope) if
                 local.get $str ref.as_non_null call $fs_string_flat local.set $data
               end
               local.get $str struct.get $String $info i32.const 536870911 i32.and local.set $base
               local.get $data ref.test (ref $StringBytes) if
                 i32.const 0 local.set $kind
                 local.get $data ref.cast (ref $StringBytes) local.set $bytes
               else
                 i32.const 2 local.set $kind
                 local.get $data ref.cast (ref $StringChars) local.set $chars
               end
             end
             local.get $words i32.const 5 array.get $I32Array local.tee $lead
             i32.const 0 i32.ge_s local.get $pos local.get $max_pos i32.eq i32.and if
               local.get $pos local.set $cur
               {read_unit} local.get $lead i32.ne if i64.const -1 return end
             end
             {lo_step0} {hi_step0}
             local.get $lo local.set $lo0
             local.get $hi local.set $hi0
             local.get $n i32.const 1 i32.eq if
               local.get $words i32.const 10 array.get $I32Array local.tee $info
               i32.const 3 i32.and local.set $q
               local.get $info i32.const 2 i32.shr_u local.set $ws
               local.get $anchor_end local.get $anchor_start i32.eqz i32.and local.get $sticky i32.eqz i32.and if
                 local.get $q i32.eqz if
                   local.get $size i32.const 1 i32.sub local.set $cur
                   {read_unit} local.get $lo local.get $hi local.get $ws call $fs_rx_unit_match i32.eqz
                   if i64.const -1 return end
                   local.get $cur i64.extend_i32_u
                   local.get $size i64.extend_i32_u i64.const 32 i64.shl i64.or return
                 end
                 local.get $q i32.const 1 i32.eq if
                   local.get $size i32.const 1 i32.sub local.set $cur
                   {read_unit} local.get $lo local.get $hi local.get $ws call $fs_rx_unit_match i32.eqz
                   if i64.const -1 return end
                   block $suffix_done
                     loop $suffix
                       local.get $cur local.get $start i32.le_s br_if $suffix_done
                       local.get $cur i32.const 1 i32.sub local.set $cur
                       {read_unit} local.get $lo local.get $hi local.get $ws call $fs_rx_unit_match
                       if br $suffix end
                       local.get $cur i32.const 1 i32.add local.set $cur
                       br $suffix_done
                     end
                   end
                   local.get $cur i64.extend_i32_u
                   local.get $size i64.extend_i32_u i64.const 32 i64.shl i64.or return
                 end
                 local.get $q i32.const 2 i32.eq if
                   local.get $size local.set $cur
                   block $suffix_done
                     loop $suffix
                       local.get $cur local.get $start i32.le_s br_if $suffix_done
                       local.get $cur i32.const 1 i32.sub local.set $cur
                       {read_unit} local.get $lo local.get $hi local.get $ws call $fs_rx_unit_match
                       if br $suffix end
                       local.get $cur i32.const 1 i32.add local.set $cur
                       br $suffix_done
                     end
                   end
                   local.get $cur i64.extend_i32_u
                   local.get $size i64.extend_i32_u i64.const 32 i64.shl i64.or return
                 end
               end
               local.get $anchor_end i32.eqz local.get $kind i32.eqz i32.and if
                 local.get $q i32.const 1 i32.le_u if
                   local.get $pos local.get $max_pos i32.lt_s local.get $lead i32.const 0 i32.ge_s i32.and if
                     local.get $bytes ref.as_non_null local.get $lead
                     local.get $base local.get $pos i32.add
                     local.get $base local.get $max_pos i32.add i32.const 1 i32.add
                     call $fs_units_index_of_u8 local.tee $hit
                     i32.const 0 i32.lt_s if i64.const -1 return end
                     local.get $hit local.get $base i32.sub local.set $pos
                   end
                   block $found1
                     loop $find1
                       local.get $pos local.get $max_pos i32.gt_s if i64.const -1 return end
                       local.get $bytes local.get $base local.get $pos i32.add array.get_u $StringBytes local.set $c
                       {byte_match} br_if $found1
                       local.get $pos i32.const 1 i32.add local.set $pos
                       br $find1
                     end
                   end
                   local.get $pos i32.const 1 i32.add local.set $cur
                   local.get $q i32.const 1 i32.eq if
                     block $run_end
                       loop $run1
                         local.get $cur local.get $size i32.ge_s br_if $run_end
                         local.get $bytes local.get $base local.get $cur i32.add array.get_u $StringBytes local.set $c
                         {byte_match} i32.eqz br_if $run_end
                         local.get $cur i32.const 1 i32.add local.set $cur
                         br $run1
                       end
                     end
                   end
                   local.get $pos i64.extend_i32_u
                   local.get $cur i64.extend_i32_u i64.const 32 i64.shl i64.or return
                 end
                 local.get $anchor_start local.get $sticky i32.or if
                   local.get $pos local.set $cur
                   local.get $q i32.const 2 i32.eq if
                     block $star1_end
                       loop $star1
                         local.get $cur local.get $size i32.ge_s br_if $star1_end
                         local.get $bytes local.get $base local.get $cur i32.add array.get_u $StringBytes local.set $c
                         {byte_match} i32.eqz br_if $star1_end
                         local.get $cur i32.const 1 i32.add local.set $cur
                         br $star1
                       end
                     end
                   else
                     local.get $cur local.get $size i32.lt_s if
                       local.get $bytes local.get $base local.get $cur i32.add array.get_u $StringBytes local.set $c
                       {byte_match} if local.get $cur i32.const 1 i32.add local.set $cur end
                     end
                   end
                   local.get $pos i64.extend_i32_u
                   local.get $cur i64.extend_i32_u i64.const 32 i64.shl i64.or return
                 end
               end
             end
             loop $try_pos
               local.get $pos local.get $max_pos i32.gt_s if i64.const -1 return end
               local.get $pos local.get $max_pos i32.lt_s if
                 local.get $lead i32.const 0 i32.ge_s if
                   local.get $kind i32.eqz if
                     local.get $bytes ref.as_non_null local.get $lead
                     local.get $base local.get $pos i32.add
                     local.get $base local.get $max_pos i32.add i32.const 1 i32.add
                     call $fs_units_index_of_u8 local.tee $hit
                     i32.const 0 i32.lt_s if i64.const -1 return end
                     local.get $hit local.get $base i32.sub local.set $pos
                   else
                     local.get $kind i32.const 1 i32.eq if
                       block $simd_done
                         loop $simd
                           local.get $max_pos local.get $pos i32.sub i32.const 7 i32.lt_s br_if $simd_done
                           local.get $base local.get $pos i32.const 1 i32.shl i32.add v128.load align=1
                           local.get $lead i16x8.splat i16x8.eq i16x8.bitmask local.tee $hit
                           if
                             local.get $pos local.get $hit i32.ctz i32.add local.set $pos
                             br $simd_done
                           end
                           local.get $pos i32.const 8 i32.add local.set $pos
                           br $simd
                         end
                       end
                       local.get $pos local.get $max_pos i32.gt_s if i64.const -1 return end
                       local.get $base local.get $pos i32.const 1 i32.shl i32.add i32.load16_u $memory
                       local.get $lead i32.ne if
                         local.get $pos i32.const 1 i32.add local.set $pos
                         br $try_pos
                       end
                     else
                       local.get $chars local.get $base local.get $pos i32.add array.get_u $StringChars
                       local.get $lead i32.ne if
                         local.get $pos i32.const 1 i32.add local.set $pos
                         br $try_pos
                       end
                     end
                   end
                 else
                   local.get $lead i32.const -2 i32.eq if
                     local.get $pos local.set $cur
                     {read_unit} local.tee $c i32.const 128 i32.ge_u if
                       local.get $pos i32.const 1 i32.add local.set $pos
                       br $try_pos
                     end
                     local.get $hi0 local.get $lo0 local.get $c i32.const 64 i32.ge_u select
                     local.get $c i64.extend_i32_u i64.shr_u i64.const 1 i64.and i64.eqz if
                       local.get $pos i32.const 1 i32.add local.set $pos
                       br $try_pos
                     end
                   end
                 end
               end
               local.get $pos local.set $cur
               i32.const 0 local.set $s
               block $fail_pos
                 loop $step_loop
                   local.get $s local.get $n i32.ge_s if
                     local.get $anchor_end if
                       local.get $cur local.get $size i32.ne br_if $fail_pos
                     end
                     local.get $pos i64.extend_i32_u
                     local.get $cur i64.extend_i32_u i64.const 32 i64.shl i64.or return
                   end
                   local.get $s i32.const 5 i32.mul i32.const 6 i32.add local.set $wbase
                   {lo_wbase} {hi_wbase}
                   local.get $words local.get $wbase i32.const 4 i32.add array.get $I32Array local.tee $info
                   i32.const 3 i32.and local.set $q
                   local.get $info i32.const 2 i32.shr_u local.set $ws
                   local.get $q i32.eqz if
                     local.get $cur local.get $size i32.ge_s br_if $fail_pos
                     {read_unit} local.get $lo local.get $hi local.get $ws call $fs_rx_unit_match
                     i32.eqz br_if $fail_pos
                     local.get $cur i32.const 1 i32.add local.set $cur
                   else
                     local.get $q i32.const 1 i32.eq if
                       local.get $cur local.get $size i32.ge_s br_if $fail_pos
                       {read_unit} local.get $lo local.get $hi local.get $ws call $fs_rx_unit_match
                       i32.eqz br_if $fail_pos
                       local.get $cur i32.const 1 i32.add local.set $cur
                       block $plus_done
                         loop $plus_more
                           local.get $cur local.get $size i32.ge_s br_if $plus_done
                           {read_unit} local.get $lo local.get $hi local.get $ws call $fs_rx_unit_match
                           i32.eqz br_if $plus_done
                           local.get $cur i32.const 1 i32.add local.set $cur
                           br $plus_more
                         end
                       end
                     else
                       local.get $q i32.const 2 i32.eq if
                         block $star_done
                           loop $star_more
                             local.get $cur local.get $size i32.ge_s br_if $star_done
                             {read_unit} local.get $lo local.get $hi local.get $ws call $fs_rx_unit_match
                             i32.eqz br_if $star_done
                             local.get $cur i32.const 1 i32.add local.set $cur
                             br $star_more
                           end
                         end
                       else
                         local.get $cur local.get $size i32.lt_s if
                           {read_unit} local.get $lo local.get $hi local.get $ws call $fs_rx_unit_match if
                             local.get $cur i32.const 1 i32.add local.set $cur
                           end
                         end
                       end
                     end
                   end
                   local.get $s i32.const 1 i32.add local.set $s
                   br $step_loop
                 end
               end
               local.get $pos i32.const 1 i32.add local.set $pos
               br $try_pos
             end
             unreachable",
            lo_step0 = load("i32.const 6", "lo"),
            hi_step0 = load("i32.const 8", "hi"),
            lo_wbase = load("local.get $wbase", "lo"),
            hi_wbase = load("local.get $wbase i32.const 2 i32.add", "hi"),
        ),
    );
    // Unified pure-Wasm single match for 4-word, 5-word, and negative-tagged
    // sequence descriptors (`words`). Returns `(start as i64) | ((end as i64) << 32)`
    // on match, or `-1` on no match. Caller guarantees `words` is one of those three.
    raw(
        module,
        "fs_rx_words_exec",
        &[
            ("$words", T::r#ref("$I32Array")),
            ("$text", T::Anyref),
            ("$start", T::I32),
            ("$size", T::I32),
            ("$sticky", T::I32),
        ],
        Some(T::I64),
        &[("$wlen", T::I32), ("$stop", T::I32), ("$at", T::I32)],
        "local.get $words array.len local.tee $wlen
         i32.const 6 i32.ge_u if
           local.get $text local.get $words local.get $start local.get $size local.get $sticky
           return_call $fs_rx_seq_exec
         end
         local.get $start local.get $size i32.ge_s if i64.const -1 return end
         local.get $size local.set $stop
         local.get $sticky if
           local.get $start i32.const 1 i32.add local.set $stop
         end
         local.get $wlen i32.const 4 i32.eq if (result i32)
           local.get $text local.get $words local.get $start local.get $stop call $fs_regex_class_next
         else
           local.get $text local.get $words local.get $start local.get $stop call $fs_rx_class5_next
         end
         local.tee $at i32.const 0 i32.lt_s if i64.const -1 return end
         local.get $at i64.extend_i32_u
         local.get $at i32.const 1 i32.add i64.extend_i32_u i64.const 32 i64.shl i64.or",
    );
    // Ensure `$fs_rx_recent_result` has at least 2320 ints (room for 0..=7 capture
    // pairs at scratch base 2304) and return it.
    raw(
        module,
        "fs_rx_scratch_entries",
        &[],
        Some(T::r#ref("$I32Array")),
        &[("$entries", T::ref_null("$I32Array")), ("$grown", T::ref_null("$I32Array"))],
        "global.get $fs_rx_recent_id ref.is_null if
           i32.const 256 array.new_default $AnyrefArray global.set $fs_rx_recent_text
           i32.const 256 array.new_default $I64Array global.set $fs_rx_recent_id
           i32.const 2320 array.new_default $I32Array local.tee $entries global.set $fs_rx_recent_result
         else
           global.get $fs_rx_recent_result ref.cast (ref $I32Array) local.tee $entries
           array.len i32.const 2320 i32.lt_u if
             i32.const 2320 array.new_default $I32Array local.set $grown
             local.get $entries array.len i32.const 0 i32.gt_u if
               local.get $grown i32.const 0 local.get $entries i32.const 0
               local.get $entries array.len array.copy $I32Array $I32Array
             end
             local.get $grown local.tee $entries global.set $fs_rx_recent_result
           end
         end
         local.get $entries ref.as_non_null",
    );
    // Publish a 0-group match `[start, end]` into `$fs_rx_recent_result[2304..2306]`
    // (`$fs_regex_captures_recent_base = 2304`) without touching `$fs_regex_memory`.
    raw(
        module,
        "fs_rx_publish_capture",
        &[("$start", T::I32), ("$end", T::I32)],
        None,
        &[("$entries", T::ref_null("$I32Array"))],
        "call $fs_rx_scratch_entries local.tee $entries
         i32.const 2304 local.get $start array.set $I32Array
         local.get $entries i32.const 2305 local.get $end array.set $I32Array
         i32.const 2304 global.set $fs_regex_captures_recent_base",
    );
    // Execute a `^`-anchored deterministic capture sequence (`(words[4] & 7) == 2`).
    // Returns `match_end >= 0` on match (publishing `(groups + 1) * 2` offsets at
    // `$fs_rx_recent_result[2304..]` when `need_captures != 0`), or `-1` on no match.
    raw(
        module,
        "fs_rx_cap_exec",
        &[
            ("$text", T::Anyref),
            ("$words", T::r#ref("$I32Array")),
            ("$start", T::I32),
            ("$size", T::I32),
            ("$need_captures", T::I32),
        ],
        Some(T::I32),
        &[
            ("$hdr", T::I32),
            ("$anchor_end", T::I32),
            ("$groups", T::I32),
            ("$n", T::I32),
            ("$min_len", T::I32),
            ("$lead", T::I32),
            ("$cur", T::I32),
            ("$s", T::I32),
            ("$wbase", T::I32),
            ("$info", T::I32),
            ("$q", T::I32),
            ("$ws", T::I32),
            ("$gid", T::I32),
            ("$in_opt_end", T::I32),
            ("$saved_cur", T::I32),
            ("$saved_gid", T::I32),
            ("$kind", T::I32),
            ("$base", T::I32),
            ("$c", T::I32),
            ("$lo", T::I64),
            ("$hi", T::I64),
            ("$str", T::ref_null("$String")),
            ("$data", T::Anyref),
            ("$bytes", T::ref_null("$StringBytes")),
            ("$chars", T::ref_null("$StringChars")),
            ("$entries", T::ref_null("$I32Array")),
        ],
        &format!(
            "local.get $start if i32.const -1 return end
             local.get $words i32.const 4 array.get $I32Array local.tee $hdr
             i32.const 3 i32.shr_u i32.const 1 i32.and local.set $anchor_end
             local.get $hdr i32.const 4 i32.shr_u i32.const 15 i32.and local.set $groups
             local.get $hdr i32.const 8 i32.shr_u i32.const 63 i32.and local.set $n
             local.get $hdr i32.const 14 i32.shr_u i32.const 63 i32.and local.tee $min_len
             local.get $size i32.gt_s if i32.const -1 return end
             local.get $text ref.test (ref $StaticString) if
               i32.const 1 local.set $kind
               local.get $text ref.cast (ref $StaticString) struct.get $StaticString $offset local.set $base
             else
               local.get $text ref.cast (ref $String) local.tee $str struct.get $String $data local.tee $data
               ref.test (ref $StringRope) if
                 local.get $str ref.as_non_null call $fs_string_flat local.set $data
               end
               local.get $str struct.get $String $info i32.const 536870911 i32.and local.set $base
               local.get $data ref.test (ref $StringBytes) if
                 i32.const 0 local.set $kind
                 local.get $data ref.cast (ref $StringBytes) local.set $bytes
               else
                 i32.const 2 local.set $kind
                 local.get $data ref.cast (ref $StringChars) local.set $chars
               end
             end
             local.get $words i32.const 5 array.get $I32Array local.tee $lead
             i32.const 0 i32.ge_s if
               {read_unit} local.get $lead i32.ne if i32.const -1 return end
             else
               local.get $lead i32.const -2 i32.eq if
                 {lo_step0} {hi_step0}
                 {read_unit} local.tee $c i32.const 128 i32.ge_u if i32.const -1 return end
                 local.get $hi local.get $lo local.get $c i32.const 64 i32.ge_u select
                 local.get $c i64.extend_i32_u i64.shr_u i64.const 1 i64.and i64.eqz
                 if i32.const -1 return end
               end
             end
             local.get $need_captures if
               call $fs_rx_scratch_entries local.tee $entries
               i32.const 2306 i32.const -1 local.get $groups i32.const 1 i32.shl array.fill $I32Array
             end
             block $steps_done
               loop $step_loop
                 local.get $s local.get $in_opt_end i32.eq if
                   i32.const 0 local.set $in_opt_end
                 end
                 local.get $s local.get $n i32.ge_s br_if $steps_done
                 local.get $s i32.const 5 i32.mul i32.const 6 i32.add local.set $wbase
                 {lo_wbase} {hi_wbase}
                 local.get $words local.get $wbase i32.const 4 i32.add array.get $I32Array local.tee $info
                 i32.const 2048 i32.and if
                   local.get $cur local.set $saved_cur
                   local.get $info i32.const 12 i32.shr_u i32.const 31 i32.and local.set $in_opt_end
                   local.get $info i32.const 17 i32.shr_u i32.const 7 i32.and local.set $saved_gid
                 end
                 local.get $need_captures if
                   local.get $info i32.const 5 i32.shr_u i32.const 7 i32.and local.tee $gid if
                     local.get $entries local.get $gid i32.const 1 i32.shl i32.const 2304 i32.add
                     local.get $cur array.set $I32Array
                   end
                 end
                 local.get $info i32.const 3 i32.and local.set $q
                 local.get $info i32.const 2 i32.shr_u i32.const 7 i32.and local.set $ws
                 block $step_fail
                   local.get $kind i32.eqz if
                     local.get $q i32.eqz if
                       local.get $cur local.get $size i32.ge_s br_if $step_fail
                       local.get $bytes local.get $base local.get $cur i32.add array.get_u $StringBytes local.set $c
                       {byte_match} i32.eqz br_if $step_fail
                       local.get $cur i32.const 1 i32.add local.set $cur
                     else
                       local.get $q i32.const 1 i32.eq if
                         local.get $cur local.get $size i32.ge_s br_if $step_fail
                         local.get $bytes local.get $base local.get $cur i32.add array.get_u $StringBytes local.set $c
                         {byte_match} i32.eqz br_if $step_fail
                         local.get $cur i32.const 1 i32.add local.set $cur
                         block $bplus_done
                           loop $bplus_more
                             local.get $cur local.get $size i32.ge_s br_if $bplus_done
                             local.get $bytes local.get $base local.get $cur i32.add array.get_u $StringBytes local.set $c
                             {byte_match} i32.eqz br_if $bplus_done
                             local.get $cur i32.const 1 i32.add local.set $cur
                             br $bplus_more
                           end
                         end
                       else
                         local.get $q i32.const 2 i32.eq if
                           block $bstar_done
                             loop $bstar_more
                               local.get $cur local.get $size i32.ge_s br_if $bstar_done
                               local.get $bytes local.get $base local.get $cur i32.add array.get_u $StringBytes local.set $c
                               {byte_match} i32.eqz br_if $bstar_done
                               local.get $cur i32.const 1 i32.add local.set $cur
                               br $bstar_more
                             end
                           end
                         else
                           local.get $cur local.get $size i32.lt_s if
                             local.get $bytes local.get $base local.get $cur i32.add array.get_u $StringBytes local.set $c
                             {byte_match} if local.get $cur i32.const 1 i32.add local.set $cur end
                           end
                         end
                       end
                     end
                   else
                     local.get $q i32.eqz if
                       local.get $cur local.get $size i32.ge_s br_if $step_fail
                       {read_unit} local.get $lo local.get $hi local.get $ws call $fs_rx_unit_match
                       i32.eqz br_if $step_fail
                       local.get $cur i32.const 1 i32.add local.set $cur
                     else
                       local.get $q i32.const 1 i32.eq if
                         local.get $cur local.get $size i32.ge_s br_if $step_fail
                         {read_unit} local.get $lo local.get $hi local.get $ws call $fs_rx_unit_match
                         i32.eqz br_if $step_fail
                         local.get $cur i32.const 1 i32.add local.set $cur
                         block $plus_done
                           loop $plus_more
                             local.get $cur local.get $size i32.ge_s br_if $plus_done
                             {read_unit} local.get $lo local.get $hi local.get $ws call $fs_rx_unit_match
                             i32.eqz br_if $plus_done
                             local.get $cur i32.const 1 i32.add local.set $cur
                             br $plus_more
                           end
                         end
                       else
                         local.get $q i32.const 2 i32.eq if
                           block $star_done
                             loop $star_more
                               local.get $cur local.get $size i32.ge_s br_if $star_done
                               {read_unit} local.get $lo local.get $hi local.get $ws call $fs_rx_unit_match
                               i32.eqz br_if $star_done
                               local.get $cur i32.const 1 i32.add local.set $cur
                               br $star_more
                             end
                           end
                         else
                           local.get $cur local.get $size i32.lt_s if
                             {read_unit} local.get $lo local.get $hi local.get $ws call $fs_rx_unit_match if
                               local.get $cur i32.const 1 i32.add local.set $cur
                             end
                           end
                         end
                       end
                     end
                   end
                   local.get $need_captures if
                     local.get $info i32.const 8 i32.shr_u i32.const 7 i32.and local.tee $gid if
                       local.get $entries local.get $gid i32.const 1 i32.shl i32.const 2305 i32.add
                       local.get $cur array.set $I32Array
                     end
                   end
                   local.get $s i32.const 1 i32.add local.set $s
                   br $step_loop
                 end
                 local.get $in_opt_end i32.eqz if i32.const -1 return end
                 local.get $saved_cur local.set $cur
                 local.get $need_captures local.get $saved_gid i32.eqz i32.eqz i32.and if
                   local.get $entries local.get $saved_gid i32.const 1 i32.shl i32.const 2304 i32.add
                   i32.const -1 array.set $I32Array
                   local.get $entries local.get $saved_gid i32.const 1 i32.shl i32.const 2305 i32.add
                   i32.const -1 array.set $I32Array
                 end
                 local.get $in_opt_end local.set $s
                 i32.const 0 local.set $in_opt_end
                 br $step_loop
               end
             end
             local.get $anchor_end if
               local.get $cur local.get $size i32.ne if i32.const -1 return end
             end
             local.get $need_captures if
               local.get $entries i32.const 2304 i32.const 0 array.set $I32Array
               local.get $entries i32.const 2305 local.get $cur array.set $I32Array
               i32.const 2304 global.set $fs_regex_captures_recent_base
             end
             local.get $cur",
            lo_step0 = load("i32.const 6", "lo"),
            hi_step0 = load("i32.const 8", "hi"),
            lo_wbase = load("local.get $wbase", "lo"),
            hi_wbase = load("local.get $wbase i32.const 2 i32.add", "hi"),
        ),
    );
    // Lazily classify `record.names` into an `$I32Array` descriptor (even when
    // `record.handle != 0`, e.g. `new RegExp(...)` with unnamed captures where
    // `fs_regexp_describe` left `names = null`), caching `1 as i31ref` on negative
    // classification and preserving `AnyrefArray` named-group tables untouched.
    raw(
        module,
        "fs_rx_lazy_words",
        &[("$record", T::r#ref("$RegExpRecord"))],
        Some(T::ref_null("$I32Array")),
        &[("$class", T::Anyref)],
        "local.get $record struct.get $RegExpRecord $names local.tee $class
         ref.is_null if
           local.get $record call $fs_regexp_fast_class local.tee $class
           ref.is_null if
             local.get $record i32.const 1 ref.i31 struct.set $RegExpRecord $names
             ref.null $I32Array return
           end
           local.get $record local.get $class struct.set $RegExpRecord $names
         end
         local.get $class ref.test (ref $I32Array) if
           local.get $class ref.cast (ref $I32Array) return
         end
         ref.null $I32Array",
    );
    // Extract exact 0-group pure-Wasm `$I32Array` descriptor (`len == 4`, `len == 5`, or
    // `len >= 6 && words[4] < 0`) when `(record.bits & 96) == 0`, else null.
    raw(
        module,
        "fs_rx_exact_words",
        &[("$record", T::r#ref("$RegExpRecord"))],
        Some(T::ref_null("$I32Array")),
        &[("$words", T::ref_null("$I32Array"))],
        "local.get $record struct.get $RegExpRecord $bits i32.const 96 i32.and
         if ref.null $I32Array return end
         local.get $record call $fs_rx_lazy_words local.tee $words
         ref.is_null if ref.null $I32Array return end
         local.get $words array.len i32.const 6 i32.ge_u if
           local.get $words i32.const 4 array.get $I32Array i32.const 0 i32.ge_s
           if ref.null $I32Array return end
         end
         local.get $words",
    );
    let check = "local.get $c i32.const 128 i32.lt_u if
           local.get $c i32.const 64 i32.lt_u if (result i64) local.get $lo else local.get $hi end
           local.get $c i64.extend_i32_u i64.shr_u i64.const 1 i64.and i64.eqz i32.eqz if i32.const 1 return end
         else
           local.get $ws i32.const 4 i32.ge_u if
             local.get $c i32.const 8232 i32.sub i32.const 2 i32.lt_u
             local.get $ws i32.const 4 i32.eq i32.xor if i32.const 1 return end
           else
             local.get $ws i32.const 1 i32.and if (result i32) local.get $c call $fs_regexp_space_unit else i32.const 0 end
             local.get $ws i32.const 1 i32.shr_u i32.xor if i32.const 1 return end
           end
         end";
    let bit = "local.get $c i32.const 64 i32.lt_u if (result i64) local.get $lo else local.get $hi end
         local.get $c i64.extend_i32_u i64.shr_u i64.const 1 i64.and i64.eqz";
    raw(
        module,
        "fs_regexp_fast_scan",
        &[("$text", T::Anyref), ("$words", T::r#ref("$I32Array")), ("$first_only", T::I32)],
        Some(T::I32),
        &[
            ("$lo", T::I64),
            ("$hi", T::I64),
            ("$c", T::I32),
            ("$len", T::I32),
            ("$k", T::I32),
            ("$ws", T::I32),
            ("$p", T::I32),
            ("$end", T::I32),
            ("$str", T::ref_null("$String")),
            ("$data", T::Anyref),
            ("$bytes", T::ref_null("$StringBytes")),
            ("$chars", T::ref_null("$StringChars")),
        ],
        &format!(
            "local.get $words array.len i32.const 6 i32.ge_u if
               local.get $words i32.const 4 array.get $I32Array local.tee $ws
               i32.const 0 i32.lt_s if
                 local.get $first_only i32.eqz if i32.const -1 return end
                 local.get $text local.get $words i32.const 0
                 local.get $text call $fs_regex_string_length i32.const 0
                 call $fs_rx_seq_exec i64.const 0 i64.ge_s return
               end
               local.get $ws i32.const 7 i32.and i32.const 2 i32.eq if
                 local.get $first_only i32.eqz if i32.const -1 return end
                 local.get $text local.get $words i32.const 0
                 local.get $text call $fs_regex_string_length i32.const 0
                 call $fs_rx_cap_exec i32.const 0 i32.ge_s return
               end
               {lo0} {hi0}
               local.get $text call $fs_regex_string_length local.tee $len
               i32.eqz if i32.const 0 return end
               local.get $text i32.const 0 {CODE} local.tee $c
               i32.const 128 i32.ge_u if i32.const -1 return end
               {bit} if i32.const 0 return end
               local.get $c i32.const 64 i32.lt_u if (result i64)
                 local.get $lo i64.const 1 local.get $c i64.extend_i32_u i64.shl i64.const 1 i64.sub i64.and i64.popcnt
               else
                 local.get $lo i64.popcnt
                 local.get $hi i64.const 1 local.get $c i64.extend_i32_u i64.shl i64.const 1 i64.sub i64.and i64.popcnt
                 i64.add
               end
               i32.wrap_i64 i32.const 2 i32.shl i32.const 6 i32.add local.set $k
               {lok} {hik}
               local.get $len i32.const 2 i32.lt_s if
                 local.get $lo local.get $hi i64.and i64.const -1 i64.eq if i32.const -1 return end
                 i32.const 0 return
               end
               local.get $text i32.const 1 {CODE} local.tee $c
               i32.const 128 i32.ge_u if i32.const -1 return end
               {bit} if i32.const 0 return end
               i32.const -1 return
             end
             local.get $first_only i32.eqz if i32.const -1 return end
             {lo0} {hi0}
             local.get $words i32.const 4 array.get $I32Array local.set $ws
             local.get $text ref.test (ref $StaticString) if
               local.get $text ref.cast (ref $StaticString) struct.get $StaticString $offset local.tee $p
               local.get $text ref.cast (ref $StaticString) struct.get $StaticString $length i32.const 1 i32.shl i32.add local.set $end
               block $none
                 loop $units
                   local.get $p local.get $end i32.ge_u br_if $none
                   local.get $p i32.load16_u $memory local.set $c
                   {check}
                   local.get $p i32.const 2 i32.add local.set $p
                   br $units
                 end
               end
               i32.const 0 return
             end
             local.get $text ref.cast (ref $String) local.tee $str struct.get $String $data local.tee $data
             ref.test (ref $StringRope) if
               local.get $str ref.as_non_null call $fs_string_flat local.set $data
             end
             local.get $str struct.get $String $info i32.const 536870911 i32.and local.tee $p
             local.get $str struct.get $String $length i32.add local.set $end
             local.get $data ref.test (ref $StringBytes) if
               local.get $data ref.cast (ref $StringBytes) local.set $bytes
               local.get $ws i32.const 5 i32.eq if
                 local.get $bytes ref.as_non_null local.get $lo local.get $hi local.get $p local.get $end
                 call $fs_bytes_index_of_set i32.const 0 i32.ge_s return
               end
               block $none
                 loop $units
                   local.get $p local.get $end i32.ge_s br_if $none
                   local.get $bytes local.get $p array.get_u $StringBytes local.set $c
                   {check}
                   local.get $p i32.const 1 i32.add local.set $p
                   br $units
                 end
               end
               i32.const 0 return
             end
             local.get $data ref.cast (ref $StringChars) local.set $chars
             block $none
               loop $units
                 local.get $p local.get $end i32.ge_s br_if $none
                 local.get $chars local.get $p array.get_u $StringChars local.set $c
                 {check}
                 local.get $p i32.const 1 i32.add local.set $p
                 br $units
               end
             end
             i32.const 0",
            lo0 = load("i32.const 0", "lo"),
            hi0 = load("i32.const 2", "hi"),
            lok = load("local.get $k", "lo"),
            hik = load("local.get $k i32.const 2 i32.add", "hi"),
        ),
    );
    // Pure-Wasm fast path for `fs_regex_run`: returns 0/1 when handled, or -1 to fall through.
    raw(
        module,
        "fs_rx_try_run",
        &[
            ("$record", T::r#ref("$RegExpRecord")),
            ("$text", T::Anyref),
            ("$sticky", T::I32),
            ("$need_captures", T::I32),
        ],
        Some(T::I32),
        &[
            ("$words", T::ref_null("$I32Array")),
            ("$tag", T::I32),
            ("$m", T::I64),
        ],
        "local.get $record call $fs_rx_lazy_words local.tee $words
         ref.is_null if i32.const -1 return end
         local.get $words array.len i32.const 6 i32.lt_u if
           local.get $record struct.get $RegExpRecord $bits i32.const 96 i32.and
           if i32.const -1 return end
           local.get $words ref.as_non_null local.get $text i32.const 0
           local.get $text call $fs_regex_string_length local.get $sticky
           call $fs_rx_words_exec local.tee $m
           i64.const 0 i64.lt_s if i32.const 0 return end
           local.get $need_captures if
             local.get $m i32.wrap_i64
             local.get $m i64.const 32 i64.shr_u i32.wrap_i64
             call $fs_rx_publish_capture
           end
           i32.const 1 return
         end
         local.get $words i32.const 4 array.get $I32Array local.tee $tag
         i32.const 0 i32.lt_s if
           local.get $record struct.get $RegExpRecord $bits i32.const 96 i32.and
           if i32.const -1 return end
           local.get $words ref.as_non_null local.get $text i32.const 0
           local.get $text call $fs_regex_string_length local.get $sticky
           call $fs_rx_words_exec local.tee $m
           i64.const 0 i64.lt_s if i32.const 0 return end
           local.get $need_captures if
             local.get $m i32.wrap_i64
             local.get $m i64.const 32 i64.shr_u i32.wrap_i64
             call $fs_rx_publish_capture
           end
           i32.const 1 return
         end
         local.get $tag i32.const 7 i32.and i32.const 2 i32.eq if
           local.get $text local.get $words ref.as_non_null i32.const 0
           local.get $text call $fs_regex_string_length local.get $need_captures
           call $fs_rx_cap_exec i32.const 0 i32.ge_s return
         end
         local.get $tag i32.const 1 i32.eq if
           local.get $text local.get $words ref.as_non_null i32.const 1 call $fs_regexp_fast_scan
           i32.eqz if i32.const 0 return end
         end
         i32.const -1",
    );
    // Pure-Wasm fast path for `fs_regexp_builtin_run_record` when `g` or `y` is set
    // (the non-g/non-y branch already calls `fs_regex_run` after `ToLength(lastIndex)`):
    // returns 1 on match, 0 on no-match, or -1 to fall through.
    raw(
        module,
        "fs_rx_try_builtin_run",
        &[
            ("$obj", T::r#ref("$Object")),
            ("$record", T::r#ref("$RegExpRecord")),
            ("$text", T::Anyref),
            ("$need_captures", T::I32),
        ],
        Some(T::I32),
        &[
            ("$bits", T::I32),
            ("$last_val", T::Anyref),
            ("$words", T::ref_null("$I32Array")),
            ("$is_cap", T::I32),
            ("$num", T::F64),
            ("$last_idx", T::F64),
            ("$size", T::I32),
            ("$m", T::I64),
            ("$end", T::I32),
        ],
        "local.get $record struct.get $RegExpRecord $bits local.tee $bits
         i32.const 130 i32.and i32.eqz if i32.const -1 return end
         local.get $bits i32.const 96 i32.and if i32.const -1 return end
         local.get $obj call $fs_regexp_last_index local.tee $last_val
         ref.test (ref $Number) i32.eqz if i32.const -1 return end
         local.get $record call $fs_rx_lazy_words local.tee $words
         ref.is_null if i32.const -1 return end
         local.get $words array.len i32.const 6 i32.ge_u if
           local.get $words i32.const 4 array.get $I32Array local.tee $end
           i32.const 0 i32.ge_s if
             local.get $end i32.const 7 i32.and i32.const 2 i32.ne if i32.const -1 return end
             i32.const 1 local.set $is_cap
           end
         end
         local.get $last_val ref.cast (ref $Number) struct.get $Number $value local.tee $num
         f64.const 0 f64.gt if
           local.get $num f64.const 9007199254740991 f64.ge if
             f64.const 9007199254740991 local.set $last_idx
           else
             local.get $num f64.trunc local.set $last_idx
           end
         end
         local.get $text call $fs_regex_string_length local.set $size
         local.get $last_idx local.get $size f64.convert_i32_s f64.gt if
           local.get $obj ref.null $Property f64.const 0 call $fs_regexp_set_last_index_cell
           i32.const 0 return
         end
         local.get $is_cap if
           local.get $text local.get $words ref.as_non_null
           local.get $last_idx i32.trunc_f64_s local.get $size local.get $need_captures
           call $fs_rx_cap_exec local.tee $end
           i32.const 0 i32.lt_s if
             local.get $obj ref.null $Property f64.const 0 call $fs_regexp_set_last_index_cell
             i32.const 0 return
           end
           local.get $obj ref.null $Property local.get $end f64.convert_i32_s call $fs_regexp_set_last_index_cell
           i32.const 1 return
         end
         local.get $words ref.as_non_null local.get $text
         local.get $last_idx i32.trunc_f64_s local.get $size
         local.get $bits i32.const 128 i32.and i32.eqz i32.eqz
         call $fs_rx_words_exec local.tee $m
         i64.const 0 i64.lt_s if
           local.get $obj ref.null $Property f64.const 0 call $fs_regexp_set_last_index_cell
           i32.const 0 return
         end
         local.get $m i64.const 32 i64.shr_u i32.wrap_i64 local.set $end
         local.get $need_captures if
           local.get $m i32.wrap_i64 local.get $end call $fs_rx_publish_capture
         end
         local.get $obj ref.null $Property local.get $end f64.convert_i32_s call $fs_regexp_set_last_index_cell
         i32.const 1",
    );
    // Pure-Wasm fast path for `fs_regexp_replace_global`: returns replaced string or null to fall through.
    raw(
        module,
        "fs_rx_try_replace_global",
        &[
            ("$record", T::r#ref("$RegExpRecord")),
            ("$text", T::Anyref),
            ("$template", T::Anyref),
            ("$unicode", T::I32),
        ],
        Some(T::Anyref),
        &[
            ("$words", T::ref_null("$I32Array")),
            ("$size", T::I32),
            ("$sticky", T::I32),
            ("$has_dollar", T::I32),
            ("$tlen", T::I32),
            ("$s0", T::I32),
            ("$e0", T::I32),
            ("$next", T::I32),
            ("$cursor", T::I32),
            ("$s", T::I32),
            ("$e", T::I32),
            ("$m", T::I64),
            ("$m1", T::I64),
            ("$builder", T::ref_null("$RegexBuilder")),
        ],
        "local.get $unicode if ref.null any return end
         local.get $record call $fs_rx_exact_words local.tee $words
         ref.is_null if ref.null any return end
         local.get $text call $fs_regex_string_length local.set $size
         local.get $record struct.get $RegExpRecord $bits i32.const 128 i32.and i32.eqz i32.eqz local.set $sticky
         local.get $words ref.as_non_null local.get $text i32.const 0 local.get $size local.get $sticky
         call $fs_rx_words_exec local.tee $m
         i64.const 0 i64.lt_s if local.get $text return end
         local.get $m i32.wrap_i64 local.set $s0
         local.get $m i64.const 32 i64.shr_u i32.wrap_i64 local.tee $e0
         local.get $e0 i32.const 1 i32.add local.get $e0 local.get $e0 local.get $s0 i32.eq select
         local.tee $next
         local.get $size i32.le_s if (result i64)
           local.get $words ref.as_non_null local.get $text local.get $next local.get $size local.get $sticky
           call $fs_rx_words_exec
         else
           i64.const -1
         end
         local.set $m1
         local.get $template i32.const 36 call $fs_regex_has_code local.set $has_dollar
         local.get $m1 i64.const 0 i64.lt_s local.get $has_dollar i32.eqz i32.and if
           local.get $text local.get $size local.get $s0 local.get $e0 local.get $template
           return_call $fs_regexp_splice
         end
         local.get $template call $fs_regex_string_length local.set $tlen
         local.get $size i32.const 16 i32.add call $fs_regex_builder local.set $builder
         local.get $builder ref.as_non_null local.get $text i32.const 0 local.get $s0 call $fs_regex_builder_append
         local.get $has_dollar if
           local.get $builder ref.as_non_null local.get $record local.get $text local.get $size
           local.get $template local.get $s0 local.get $e0 call $fs_regex_substitute
         else
           local.get $builder ref.as_non_null local.get $template i32.const 0 local.get $tlen call $fs_regex_builder_append
         end
         local.get $e0 local.set $cursor
         local.get $m1 local.set $m
         block $done
           loop $more
             local.get $m i64.const 0 i64.lt_s br_if $done
             local.get $m i32.wrap_i64 local.set $s
             local.get $m i64.const 32 i64.shr_u i32.wrap_i64 local.set $e
             local.get $builder ref.as_non_null local.get $text local.get $cursor local.get $s call $fs_regex_builder_append
             local.get $has_dollar if
               local.get $builder ref.as_non_null local.get $record local.get $text local.get $size
               local.get $template local.get $s local.get $e call $fs_regex_substitute
             else
               local.get $builder ref.as_non_null local.get $template i32.const 0 local.get $tlen call $fs_regex_builder_append
             end
             local.get $e local.set $cursor
             local.get $e i32.const 1 i32.add local.get $e local.get $e local.get $s i32.eq select
             local.tee $next
             local.get $size i32.gt_s br_if $done
             local.get $words ref.as_non_null local.get $text local.get $next local.get $size local.get $sticky
             call $fs_rx_words_exec local.set $m
             br $more
           end
         end
         local.get $builder ref.as_non_null local.get $text local.get $cursor local.get $size call $fs_regex_builder_append
         local.get $builder ref.as_non_null return_call $fs_regex_builder_string",
    );
    // Pure-Wasm fast path for `fs_regexp_replace_global_function`.
    raw(
        module,
        "fs_rx_try_replace_global_fn",
        &[
            ("$regexp", T::Anyref),
            ("$record", T::r#ref("$RegExpRecord")),
            ("$text", T::Anyref),
            ("$replace_value", T::Anyref),
            ("$unicode", T::I32),
        ],
        Some(T::Anyref),
        &[
            ("$words", T::ref_null("$I32Array")),
            ("$size", T::I32),
            ("$sticky", T::I32),
            ("$s0", T::I32),
            ("$e0", T::I32),
            ("$s1", T::I32),
            ("$e1", T::I32),
            ("$s", T::I32),
            ("$e", T::I32),
            ("$next", T::I32),
            ("$cursor", T::I32),
            ("$m", T::I64),
            ("$m2", T::I64),
            ("$piece", T::Anyref),
            ("$builder", T::ref_null("$RegexBuilder")),
        ],
        "local.get $unicode if ref.null any return end
         local.get $record call $fs_rx_exact_words local.tee $words
         ref.is_null if ref.null any return end
         local.get $text call $fs_regex_string_length local.set $size
         local.get $record struct.get $RegExpRecord $bits i32.const 128 i32.and i32.eqz i32.eqz local.set $sticky
         local.get $words ref.as_non_null local.get $text i32.const 0 local.get $size local.get $sticky
         call $fs_rx_words_exec local.tee $m
         i64.const 0 i64.lt_s if
           local.get $regexp f64.const 0 call $fs_regexp_set_last_index
           local.get $text return
         end
         local.get $m i32.wrap_i64 local.set $s0
         local.get $m i64.const 32 i64.shr_u i32.wrap_i64 local.set $e0
         local.get $e0 i32.const 1 i32.add local.get $e0 local.get $e0 local.get $s0 i32.eq select
         local.tee $next
         local.get $size i32.le_s if (result i64)
           local.get $words ref.as_non_null local.get $text local.get $next local.get $size local.get $sticky
           call $fs_rx_words_exec
         else
           i64.const -1
         end
         local.tee $m
         i64.const 0 i64.lt_s if
           local.get $regexp f64.const 0 call $fs_regexp_set_last_index
           local.get $text local.get $size local.get $replace_value
           local.get $s0 local.get $e0 i32.const -1 i32.const -1
           return_call $fs_regexp_replace_small_function
         end
         local.get $m i32.wrap_i64 local.set $s1
         local.get $m i64.const 32 i64.shr_u i32.wrap_i64 local.set $e1
         local.get $e1 i32.const 1 i32.add local.get $e1 local.get $e1 local.get $s1 i32.eq select
         local.tee $next
         local.get $size i32.le_s if (result i64)
           local.get $words ref.as_non_null local.get $text local.get $next local.get $size local.get $sticky
           call $fs_rx_words_exec
         else
           i64.const -1
         end
         local.tee $m2
         i64.const 0 i64.lt_s if
           local.get $regexp f64.const 0 call $fs_regexp_set_last_index
           local.get $text local.get $size local.get $replace_value
           local.get $s0 local.get $e0 local.get $s1 local.get $e1
           return_call $fs_regexp_replace_small_function
         end
         local.get $regexp f64.const 0 call $fs_regexp_set_last_index
         local.get $size i32.const 16 i32.add call $fs_regex_builder local.set $builder
         local.get $replace_value ref.null any
         local.get $text local.get $s0 local.get $e0 local.get $size call $fs_indexed_slice
         local.get $s0 f64.convert_i32_s call $new_number local.get $text
         call $fs_call_callback3 call $fs_regex_to_string local.set $piece
         local.get $builder ref.as_non_null local.get $text i32.const 0 local.get $s0 call $fs_regex_builder_append
         local.get $builder ref.as_non_null local.get $piece i32.const 0
         local.get $piece call $fs_regex_string_length call $fs_regex_builder_append
         local.get $replace_value ref.null any
         local.get $text local.get $s1 local.get $e1 local.get $size call $fs_indexed_slice
         local.get $s1 f64.convert_i32_s call $new_number local.get $text
         call $fs_call_callback3 call $fs_regex_to_string local.set $piece
         local.get $builder ref.as_non_null local.get $text local.get $e0 local.get $s1 call $fs_regex_builder_append
         local.get $builder ref.as_non_null local.get $piece i32.const 0
         local.get $piece call $fs_regex_string_length call $fs_regex_builder_append
         local.get $e1 local.set $cursor
         local.get $m2 local.set $m
         block $done
           loop $more
             local.get $m i64.const 0 i64.lt_s br_if $done
             local.get $m i32.wrap_i64 local.set $s
             local.get $m i64.const 32 i64.shr_u i32.wrap_i64 local.set $e
             local.get $replace_value ref.null any
             local.get $text local.get $s local.get $e local.get $size call $fs_indexed_slice
             local.get $s f64.convert_i32_s call $new_number local.get $text
             call $fs_call_callback3 call $fs_regex_to_string local.set $piece
             local.get $builder ref.as_non_null local.get $text local.get $cursor local.get $s call $fs_regex_builder_append
             local.get $builder ref.as_non_null local.get $piece i32.const 0
             local.get $piece call $fs_regex_string_length call $fs_regex_builder_append
             local.get $e local.set $cursor
             local.get $e i32.const 1 i32.add local.get $e local.get $e local.get $s i32.eq select
             local.tee $next
             local.get $size i32.gt_s br_if $done
             local.get $words ref.as_non_null local.get $text local.get $next local.get $size local.get $sticky
             call $fs_rx_words_exec local.set $m
             br $more
           end
         end
         local.get $builder ref.as_non_null local.get $text local.get $cursor local.get $size call $fs_regex_builder_append
         local.get $builder ref.as_non_null return_call $fs_regex_builder_string",
    );
    // Pure-Wasm fast path for `fs_regexp_match_global`.
    raw(
        module,
        "fs_rx_try_match_global",
        &[("$regexp", T::Anyref), ("$text", T::Anyref), ("$unicode", T::I32)],
        Some(T::Anyref),
        &[
            ("$record", T::ref_null("$RegExpRecord")),
            ("$words", T::ref_null("$I32Array")),
            ("$matches", T::ref_null("$Array")),
            ("$size", T::I32),
            ("$sticky", T::I32),
            ("$k", T::I32),
            ("$s", T::I32),
            ("$e", T::I32),
            ("$next", T::I32),
            ("$m", T::I64),
        ],
        "local.get $unicode if ref.null any return end
         local.get $regexp call $fs_regexp_record_of ref.cast (ref $RegExpRecord) local.tee $record ref.as_non_null
         call $fs_rx_exact_words local.tee $words
         ref.is_null if ref.null any return end
         local.get $text call $fs_regex_string_length local.set $size
         local.get $record struct.get $RegExpRecord $bits i32.const 128 i32.and i32.eqz i32.eqz local.set $sticky
         local.get $words ref.as_non_null local.get $text i32.const 0 local.get $size local.get $sticky
         call $fs_rx_words_exec local.tee $m
         i64.const 0 i64.lt_s if i32.const 2 ref.i31 return end
         i32.const 0 call $create_array local.set $matches
         block $done
           loop $more
             local.get $m i32.wrap_i64 local.set $s
             local.get $m i64.const 32 i64.shr_u i32.wrap_i64 local.set $e
             local.get $matches ref.as_non_null local.get $k
             local.get $text local.get $s local.get $e local.get $size call $fs_indexed_slice
             call $fs_create_array_data_property
             local.get $k i32.const 1 i32.add local.set $k
             local.get $e i32.const 1 i32.add local.get $e local.get $e local.get $s i32.eq select
             local.tee $next
             local.get $size i32.gt_s br_if $done
             local.get $words ref.as_non_null local.get $text local.get $next local.get $size local.get $sticky
             call $fs_rx_words_exec local.tee $m
             i64.const 0 i64.ge_s br_if $more
           end
         end
         local.get $matches",
    );
    // Pure-Wasm fast path for `fs_regexp_split` (`size > 0`): returns 1 if handled, 0 to fall through.
    raw(
        module,
        "fs_rx_try_split",
        &[
            ("$record", T::r#ref("$RegExpRecord")),
            ("$text", T::Anyref),
            ("$limit", T::F64),
            ("$result", T::r#ref("$Array")),
        ],
        Some(T::I32),
        &[
            ("$words", T::ref_null("$I32Array")),
            ("$size", T::I32),
            ("$count", T::I32),
            ("$p", T::I32),
            ("$q", T::I32),
            ("$s", T::I32),
            ("$e", T::I32),
            ("$m", T::I64),
        ],
        "local.get $record call $fs_rx_exact_words local.tee $words
         ref.is_null if i32.const 0 return end
         local.get $text call $fs_regex_string_length local.set $size
         block $done
           loop $more
             local.get $q local.get $size i32.ge_s br_if $done
             local.get $words ref.as_non_null local.get $text local.get $q local.get $size i32.const 0
             call $fs_rx_words_exec local.tee $m
             i64.const 0 i64.lt_s br_if $done
             local.get $m i32.wrap_i64 local.tee $s
             local.get $size i32.ge_s br_if $done
             local.get $m i64.const 32 i64.shr_u i32.wrap_i64 local.tee $e
             local.get $p i32.eq if
               local.get $s i32.const 1 i32.add local.set $q
               br $more
             end
             local.get $result local.get $count
             local.get $text local.get $p local.get $s local.get $size call $fs_indexed_slice
             call $fs_create_array_data_property
             local.get $count i32.const 1 i32.add local.tee $count
             f64.convert_i32_s local.get $limit f64.eq if i32.const 1 return end
             local.get $e local.tee $p local.set $q
             br $more
           end
         end
         local.get $result local.get $count
         local.get $text local.get $p local.get $size local.get $size call $fs_indexed_slice
         call $fs_create_array_data_property
         i32.const 1",
    );
    // Pure-Wasm fast path for non-global, non-sticky `fs_regexp_replace_once` on
    // 5-word classes and negative-tagged sequence descriptors (4-word classes
    // already take `fs_regexp_replace_ascii`). Skips `fs_regexp_builtin_run_record`,
    // `fs_rx_publish_capture`, and `$JSArgs` / `$AnyrefArray` allocations.
    raw(
        module,
        "fs_rx_try_replace_once",
        &[
            ("$regexp", T::Anyref),
            ("$text", T::Anyref),
            ("$replace_value", T::Anyref),
            ("$functional", T::I32),
        ],
        Some(T::Anyref),
        &[
            ("$obj", T::ref_null("$Object")),
            ("$record", T::ref_null("$RegExpRecord")),
            ("$words", T::ref_null("$I32Array")),
            ("$builder", T::ref_null("$RegexBuilder")),
            ("$piece", T::Anyref),
            ("$start_num", T::Anyref),
            ("$size", T::I32),
            ("$start", T::I32),
            ("$end", T::I32),
            ("$m", T::I64),
        ],
        "local.get $regexp ref.cast (ref $Object) local.tee $obj
         struct.get $Object $value ref.cast (ref $RegExpRecord) local.tee $record
         struct.get $RegExpRecord $bits i32.const 130 i32.and if ref.null any return end
         local.get $record ref.as_non_null call $fs_rx_exact_words local.tee $words
         ref.is_null if ref.null any return end
         local.get $words array.len i32.const 4 i32.eq if ref.null any return end
         local.get $obj call $fs_regexp_last_index ref.test (ref $Number) i32.eqz if ref.null any return end
         local.get $text call $fs_regex_string_length local.set $size
         local.get $words ref.as_non_null local.get $text i32.const 0 local.get $size i32.const 0
         call $fs_rx_words_exec local.tee $m
         i64.const 0 i64.lt_s if local.get $text return end
         local.get $m i32.wrap_i64 local.set $start
         local.get $m i64.const 32 i64.shr_u i32.wrap_i64 local.set $end
         local.get $replace_value local.set $piece
         local.get $functional i32.eqz if
           local.get $piece call $fs_regex_string_length if
             local.get $piece i32.const 36 call $fs_regex_has_code if
               local.get $size i32.const 16 i32.add call $fs_regex_builder local.set $builder
               local.get $builder ref.as_non_null local.get $text i32.const 0 local.get $start call $fs_regex_builder_append
               local.get $builder ref.as_non_null local.get $record ref.as_non_null local.get $text local.get $size
               local.get $piece local.get $start local.get $end call $fs_regex_substitute
               local.get $builder ref.as_non_null local.get $text local.get $end local.get $size call $fs_regex_builder_append
               local.get $builder ref.as_non_null return_call $fs_regex_builder_string
             end
           end
         else
           local.get $start i32.eqz if
             global.get $fs_regex_zero ref.is_null if
               f64.const 0 call $new_number global.set $fs_regex_zero
             end
             global.get $fs_regex_zero local.set $start_num
           else
             local.get $start f64.convert_i32_s call $new_number local.set $start_num
           end
           local.get $replace_value ref.null any
           local.get $text local.get $start local.get $end local.get $size call $fs_indexed_slice
           local.get $start_num local.get $text
           call $fs_call_callback3 call $fs_regex_to_string local.set $piece
         end
         local.get $text local.get $size local.get $start local.get $end local.get $piece
         return_call $fs_regexp_splice",
    );
    // Zero-waste match array constructor when `(record.bits & 1) == 0` and
    // `$fs_match_array_shape` is already cached:
    // - allocates exact `groups + 1` elements (default-null = `undefined`, no hole fill),
    // - reuses `text` when `start == 0 && end == length`,
    // - reuses `$fs_rx_empty_string` when `start == end`,
    // - uses `$fs_char_string` directly for 1-byte `$StringBytes` captures,
    // - builds `$PropertyMap` (with `$key_filter = cached.id + 1`) and `$Array` in one step.
    raw(
        module,
        "fs_rx_fast_match_array",
        &[("$record", T::r#ref("$RegExpRecord")), ("$text", T::Anyref)],
        Some(T::ref_null("$Array")),
        &[
            ("$cached", T::ref_null("$PropertyShape")),
            ("$elements", T::ref_null("$AnyrefArray")),
            ("$entries", T::ref_null("$I32Array")),
            ("$str", T::ref_null("$String")),
            ("$bytes", T::ref_null("$StringBytes")),
            ("$data", T::Anyref),
            ("$index_value", T::Anyref),
            ("$groups_value", T::Anyref),
            ("$values", T::ref_null("$PropertyValuesArray")),
            ("$pmap", T::ref_null("$PropertyMap")),
            ("$is_str", T::I32),
            ("$length", T::I32),
            ("$tbase", T::I32),
            ("$groups", T::I32),
            ("$size", T::I32),
            ("$rbase", T::I32),
            ("$caps", T::I32),
            ("$match_start", T::I32),
            ("$idx", T::I32),
            ("$s", T::I32),
            ("$e", T::I32),
            ("$id", T::I32),
        ],
        "local.get $record struct.get $RegExpRecord $bits i32.const 1 i32.and
         if ref.null $Array return end
         global.get $fs_match_array_shape local.tee $cached
         ref.is_null if ref.null $Array return end
         local.get $text ref.test (ref $String) local.tee $is_str if
           local.get $text ref.cast (ref $String) local.tee $str
           struct.get $String $length local.set $length
           local.get $str struct.get $String $data local.tee $data
           ref.test (ref $StringBytes) if
             local.get $data ref.cast (ref $StringBytes) local.set $bytes
             local.get $str struct.get $String $info i32.const 536870911 i32.and local.set $tbase
           end
         else
           local.get $text ref.cast (ref $StaticString) struct.get $StaticString $length local.set $length
         end
         local.get $record struct.get $RegExpRecord $groups local.tee $groups
         i32.const 1 i32.add local.tee $size
         array.new_default $AnyrefArray local.set $elements
         global.get $fs_regex_captures_recent_base local.tee $rbase
         i32.const 0 i32.ge_s if
           global.get $fs_rx_recent_result ref.cast (ref $I32Array) local.tee $entries
           local.get $rbase array.get $I32Array local.set $match_start
         else
           global.get $fs_regex_captures_pointer local.tee $caps
           i32.load $fs_regex_memory local.set $match_start
         end
         loop $fill
           local.get $rbase i32.const 0 i32.ge_s if
             local.get $entries local.get $rbase local.get $idx i32.const 1 i32.shl i32.add
             array.get $I32Array local.tee $s
             i32.const 0 i32.ge_s if
               local.get $entries local.get $rbase local.get $idx i32.const 1 i32.shl i32.add i32.const 1 i32.add
               array.get $I32Array local.set $e
             end
           else
             local.get $caps local.get $idx i32.const 3 i32.shl i32.add
             i32.load $fs_regex_memory local.tee $s
             i32.const 0 i32.ge_s if
               local.get $caps local.get $idx i32.const 3 i32.shl i32.add i32.const 4 i32.add
               i32.load $fs_regex_memory local.set $e
             end
           end
           local.get $s i32.const 0 i32.ge_s if
             local.get $elements local.get $idx
             local.get $s local.get $e i32.eq if (result anyref)
               global.get $fs_rx_empty_string
             else
               local.get $s i32.eqz local.get $e local.get $length i32.eq i32.and if (result anyref)
                 local.get $text
               else
                 local.get $e local.get $s i32.sub i32.const 1 i32.eq
                 local.get $bytes ref.is_null i32.eqz i32.and if (result anyref)
                   local.get $bytes local.get $tbase local.get $s i32.add array.get_u $StringBytes
                   call $fs_char_string
                 else
                   local.get $is_str if (result anyref)
                     local.get $str ref.as_non_null local.get $s local.get $e call $fs_string_substring
                   else
                     local.get $text local.get $s local.get $e local.get $length call $fs_indexed_slice
                   end
                 end
               end
             end
             array.set $AnyrefArray
           end
           local.get $idx i32.const 1 i32.add local.tee $idx
           local.get $groups i32.le_s br_if $fill
         end
         local.get $match_start i32.eqz if
           global.get $fs_regex_zero ref.is_null if
             f64.const 0 call $new_number global.set $fs_regex_zero
           end
           global.get $fs_regex_zero local.set $index_value
         else
           local.get $match_start f64.convert_i32_s call $new_number local.set $index_value
         end
         local.get $record struct.get $RegExpRecord $names ref.test (ref $AnyrefArray) if
           local.get $record local.get $elements ref.as_non_null call $fs_regex_groups_object
           local.set $groups_value
         end
         local.get $index_value local.get $text local.get $groups_value
         array.new_fixed $PropertyValuesArray 3 local.set $values
         local.get $cached struct.get $PropertyShape $id local.tee $id
         i32.const 0 i32.gt_s if (result i32)
           local.get $id i32.const 1 i32.add
         else
           i32.const 0
         end
         global.get $fs_empty_property_entries i32.const 3 ref.null any i32.const 0
         local.get $cached local.get $values ref.as_non_null ref.null any ref.null any
         struct.new $PropertyMap local.set $pmap
         local.get $elements ref.as_non_null local.get $size i32.const 1
         local.get $pmap global.get $global_array_prototype ref.null $F64Array i32.const 0
         struct.new $Array",
    );
    // The runtime's classifier, scan, and matcher entry points take the new shapes first.
    // A frozen runtime function already has its prelude.
    if module.get_function("fs_indexed_slice").is_some()
        && tarnik_ast::keep_body("fs_indexed_slice")
        && !module.is_frozen("fs_indexed_slice")
    {
        let function = module.get_function_mut("fs_indexed_slice").unwrap();
        function.prepend_instructions(vec![W::Identifier(crate::allocator::flat_body(
            "local.get $start local.get $end i32.eq if global.get $fs_rx_empty_string return end",
        ))]);
    }
    if module.get_function("fs_regex_match_array").is_some()
        && tarnik_ast::keep_body("fs_regex_match_array")
        && !module.is_frozen("fs_regex_match_array")
    {
        let function = module.get_function_mut("fs_regex_match_array").unwrap();
        function.add_local_exact("$fs_rx_fast", T::ref_null("$Array"));
        function.prepend_instructions(vec![W::Identifier(crate::allocator::flat_body(
            "local.get $record local.get $text call $fs_rx_fast_match_array local.tee $fs_rx_fast
             ref.is_null i32.eqz if local.get $fs_rx_fast ref.as_non_null return end",
        ))]);
    }
    if tarnik_ast::keep_body("fs_regexp_ascii_class") && !module.is_frozen("fs_regexp_ascii_class") {
        let function = module.get_function_mut("fs_regexp_ascii_class").unwrap();
        function.add_local_exact("$fs_rx_found", T::Anyref);
        function.prepend_instructions(vec![W::Identifier(crate::allocator::flat_body(
            "local.get $record call $fs_regexp_fast_class local.tee $fs_rx_found
             ref.is_null i32.eqz if local.get $fs_rx_found return end",
        ))]);
    }
    if tarnik_ast::keep_body("fs_regex_ascii_scan") && !module.is_frozen("fs_regex_ascii_scan") {
        let function = module.get_function_mut("fs_regex_ascii_scan").unwrap();
        function.prepend_instructions(vec![W::Identifier(crate::allocator::flat_body(
            "local.get $words array.len i32.const 4 i32.ne if
               local.get $text local.get $words local.get $first_only call $fs_regexp_fast_scan return
             end",
        ))]);
    }
    if module.get_function("fs_regex_run").is_some()
        && tarnik_ast::keep_body("fs_regex_run")
        && !module.is_frozen("fs_regex_run")
    {
        let function = module.get_function_mut("fs_regex_run").unwrap();
        function.add_local_exact("$fs_rx_fast", T::I32);
        function.prepend_instructions(vec![W::Identifier(crate::allocator::flat_body(
            "local.get $record local.get $text local.get $sticky local.get $need_captures
             call $fs_rx_try_run local.tee $fs_rx_fast
             i32.const 0 i32.ge_s if local.get $fs_rx_fast return end",
        ))]);
    }
    if module.get_function("fs_regexp_builtin_run_record").is_some()
        && tarnik_ast::keep_body("fs_regexp_builtin_run_record")
        && !module.is_frozen("fs_regexp_builtin_run_record")
    {
        let function = module.get_function_mut("fs_regexp_builtin_run_record").unwrap();
        function.add_local_exact("$fs_rx_fast", T::I32);
        function.prepend_instructions(vec![W::Identifier(crate::allocator::flat_body(
            "local.get $record struct.get $RegExpRecord $bits i32.const 130 i32.and if
               local.get $obj local.get $record local.get $text local.get $need_captures
               call $fs_rx_try_builtin_run local.tee $fs_rx_fast
               i32.const 0 i32.ge_s if
                 local.get $fs_rx_fast if local.get $record return end
                 ref.null $RegExpRecord return
               end
             end",
        ))]);
    }
    if module.get_function("fs_regexp_replace_once").is_some()
        && tarnik_ast::keep_body("fs_regexp_replace_once")
        && !module.is_frozen("fs_regexp_replace_once")
    {
        let function = module.get_function_mut("fs_regexp_replace_once").unwrap();
        function.add_local_exact("$fs_rx_fast", T::Anyref);
        function.prepend_instructions(vec![W::Identifier(crate::allocator::flat_body(
            "local.get $regexp local.get $text local.get $replace_value local.get $functional
             call $fs_rx_try_replace_once local.tee $fs_rx_fast
             ref.is_null i32.eqz if local.get $fs_rx_fast return end",
        ))]);
    }
    if module.get_function("fs_regexp_replace_global").is_some()
        && tarnik_ast::keep_body("fs_regexp_replace_global")
        && !module.is_frozen("fs_regexp_replace_global")
    {
        let function = module.get_function_mut("fs_regexp_replace_global").unwrap();
        function.add_local_exact("$fs_rx_fast", T::Anyref);
        function.prepend_instructions(vec![W::Identifier(crate::allocator::flat_body(
            "local.get $record local.get $text local.get $template local.get $unicode
             call $fs_rx_try_replace_global local.tee $fs_rx_fast
             ref.is_null i32.eqz if local.get $fs_rx_fast return end",
        ))]);
    }
    if module.get_function("fs_regexp_replace_global_function").is_some()
        && tarnik_ast::keep_body("fs_regexp_replace_global_function")
        && !module.is_frozen("fs_regexp_replace_global_function")
    {
        let function = module.get_function_mut("fs_regexp_replace_global_function").unwrap();
        function.add_local_exact("$fs_rx_fast", T::Anyref);
        function.prepend_instructions(vec![W::Identifier(crate::allocator::flat_body(
            "local.get $regexp local.get $record local.get $text local.get $replace_value local.get $unicode
             call $fs_rx_try_replace_global_fn local.tee $fs_rx_fast
             ref.is_null i32.eqz if local.get $fs_rx_fast return end",
        ))]);
    }
    if module.get_function("fs_regexp_match_global").is_some()
        && tarnik_ast::keep_body("fs_regexp_match_global")
        && !module.is_frozen("fs_regexp_match_global")
    {
        let function = module.get_function_mut("fs_regexp_match_global").unwrap();
        function.add_local_exact("$fs_rx_fast", T::Anyref);
        function.prepend_instructions(vec![W::Identifier(crate::allocator::flat_body(
            "local.get $regexp local.get $text local.get $unicode
             call $fs_rx_try_match_global local.tee $fs_rx_fast
             ref.is_null i32.eqz if local.get $fs_rx_fast return end",
        ))]);
    }
    if module.get_function("fs_regexp_split").is_some()
        && tarnik_ast::keep_body("fs_regexp_split")
        && !module.is_frozen("fs_regexp_split")
    {
        let function = module.get_function_mut("fs_regexp_split").unwrap();
        function.prepend_instructions(vec![W::Identifier(crate::allocator::flat_body(
            "local.get $record local.get $text local.get $limit local.get $result
             call $fs_rx_try_split
             if local.get $result return end",
        ))]);
    }
}
