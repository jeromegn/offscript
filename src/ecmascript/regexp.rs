//! RegExp character classes and anchored-prefix filters in Wasm.
//!
//! An exact, capture-free ASCII class fits in a four-word bitmap in the
//! record's vacant `names` slot. The base classifier accepts literals, ranges
//! and selected escapes inside classes. This module also handles single
//! escaped atoms such as `/\d/` using the parser for anchored alternatives.
//! Where a class describes the complete match, search, replace, split,
//! global match and stateful test can use the next ASCII unit directly.
//!
//! Two other shapes use longer arrays and their own scan.
//!
//! - Five words encode a single class including `\s` (such as `/[\s<>]/`), or
//!   any negated one (`/[^"&<]/`, `/[^\s]/`), its ASCII set and, in word 4,
//!   how a unit of 0x80 and above matches: bit 0, it matches when it is white
//!   space (`\s`); bit 1, the class is negated, which inverts that answer.
//!   A first-match scan answers exactly; the replace scan (which wants match
//!   offsets) is left to the engine. A positive class of literals, ranges,
//!   `\d` and `\w` only keeps the runtime's four words.
//! - Six or more words: a filter for patterns whose every top-level arm is
//!   `^` followed by an ASCII character, class or `(?:...)`/`(...)` group of
//!   such arms (`/^(xlink|xmlns|xml)([A-Z])/`, `/^(?:accessK|auto[A-Z]|...)/`),
//!   without the `m` flag. Words 0-3 are the possible first code units; then,
//!   for each of them in order, four words of possible second units (all ones
//!   when unknown). A subject whose first two units cannot start a match has
//!   none (0); otherwise the engine runs as before (-1). Such a record's group
//!   count is set from the pattern, as the engine would describe it, since the
//!   replace path reads it before compiling.
//!
//! With `i` (and not `u`, whose case folding maps U+017F and U+212A to ASCII
//! letters) a class's set holds both cases of each ASCII letter before any
//! negation: without `u`, Canonicalize never maps a unit of 0x80 or above to
//! ASCII, nor ASCII to one. Anchored filters leave `i` to the engine, and
//! `v` is left to the runtime's classifier. A filter is sound for any
//! subject: it only rejects subjects that no arm can match.
use super::raw;
use tarnik_ast::{WasmType as T, WatInstruction as W, WatModule};

const CODE: &str = "call $fs_regex_string_code";

pub(crate) fn install(module: &mut WatModule) {
    if module.get_function("fs_regexp_ascii_class").is_none()
        || module.get_function("fs_regex_ascii_scan").is_none()
    {
        return;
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
    // The unit an escape at `pos` (after the backslash) denotes, or -2, -3
    // and -4 for \d, \w and \s, or -1 for one this module does not take.
    raw(
        module,
        "fs_rx_escape",
        &[("$src", T::Anyref), ("$pos", T::I32), ("$end", T::I32), ("$in_class", T::I32)],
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
             local.get $e i32.const 98 i32.eq if
               local.get $in_class if i32.const 8 return end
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
               local.get $in_class i32.const 1 i32.gt_u if i32.const -1 return end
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
           local.get $out local.get $k i32.const 2 i32.add i64.const 1 array.set $I64Array
           local.get $out local.get $k
           local.get $out local.get $k array.get $I64Array i64.const 0x100003E00 i64.or
           array.set $I64Array
           return
         end
         local.get $out local.get $k
         local.get $out local.get $k array.get $I64Array i64.const 0x03FF000000000000 i64.or
         array.set $I64Array
         local.get $e i32.const -3 i32.eq if
           local.get $out local.get $k i32.const 1 i32.add local.tee $j
           local.get $out local.get $j array.get $I64Array i64.const 0x07FFFFFE87FFFFFE i64.or
           array.set $I64Array
         end",
    );
    // A positive class contributes to out[0..2] (\s also sets out[2]).
    // The class mode includes the ignoreCase bit. Leave hex escapes in
    // such classes to the engine, which also handles exec and split and
    // can fold non-ASCII input differently from the bitmap matcher.
    raw(
        module,
        "fs_rx_class",
        &[("$src", T::Anyref), ("$pos", T::I32), ("$end", T::I32), ("$out", out.clone()), ("$class_mode", T::I32)],
        Some(T::I32),
        &[("$i", T::I32), ("$ch", T::I32), ("$prev", T::I32), ("$nx", T::I32), ("$e", T::I32)],
        &format!(
            "local.get $pos i32.const 1 i32.add local.tee $i local.get $end i32.ge_s if i32.const -1 return end
             local.get $src local.get $i {CODE} local.tee $ch
             i32.const 94 i32.eq if i32.const -1 return end
             local.get $ch i32.const 93 i32.eq if i32.const -1 return end
             i32.const -1 local.set $prev
             loop $members
               local.get $i local.get $end i32.ge_s if i32.const -1 return end
               local.get $src local.get $i {CODE} local.tee $ch
               i32.const 93 i32.eq if local.get $i i32.const 1 i32.add return end
               local.get $ch i32.const 128 i32.ge_u if i32.const -1 return end
               local.get $ch i32.const 92 i32.eq if
                 local.get $src local.get $i i32.const 1 i32.add local.get $end local.get $class_mode call $fs_rx_escape local.tee $e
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
                       local.get $src local.get $i i32.const 1 i32.add local.get $end local.get $class_mode call $fs_rx_escape local.tee $nx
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
    // One character, escape or class at `pos`, into out[0], out[1]: the
    // position after it, or -1.
    raw(
        module,
        "fs_rx_atom",
        &[("$src", T::Anyref), ("$pos", T::I32), ("$end", T::I32), ("$out", out.clone())],
        Some(T::I32),
        &[("$c", T::I32), ("$e", T::I32)],
        &format!(
            "local.get $pos local.get $end i32.ge_s if i32.const -1 return end
             local.get $src local.get $pos {CODE} local.tee $c
             i32.const 91 i32.eq if
               local.get $src local.get $pos local.get $end local.get $out i32.const 1 call $fs_rx_class return
             end
             local.get $c i32.const 92 i32.eq if
               local.get $src local.get $pos i32.const 1 i32.add local.get $end i32.const 0 call $fs_rx_escape local.tee $e
               i32.const -1 i32.eq if i32.const -1 return end
               local.get $out i32.const 0 local.get $e call $fs_rx_escape_set
               local.get $src local.get $pos i32.const 1 i32.add call $fs_rx_escape_end return
             end
             local.get $c i32.const 128 i32.ge_u if i32.const -1 return end
             local.get $c i32.const 36 i32.eq
             local.get $c i32.const 40 i32.sub i32.const 4 i32.lt_u i32.or
             local.get $c i32.const 46 i32.eq i32.or
             local.get $c i32.const 63 i32.eq i32.or
             local.get $c i32.const 93 i32.eq i32.or
             local.get $c i32.const 94 i32.eq i32.or
             local.get $c i32.const 123 i32.sub i32.const 3 i32.lt_u i32.or
             if i32.const -1 return end
             local.get $out i32.const 0 local.get $c call $fs_rx_set
             local.get $pos i32.const 1 i32.add"
        ),
    );
    // The quantifier at `pos`: (position after it << 2) | kind, where kind
    // is 0 (none), 1 (`+`, at least once) or 2 (possibly none, or unknown).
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
                 local.get $out i32.const 0 i64.const 0 array.set $I64Array
                 local.get $out i32.const 1 i64.const 0 array.set $I64Array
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
                       local.get $out i32.const 0 i64.const 0 array.set $I64Array
                       local.get $out i32.const 1 i64.const 0 array.set $I64Array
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
    // The number of capturing groups, or -1 for a named one (whose names the
    // record would also need).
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
    // An exact class needs two bitmap words and the non-ASCII flags.
    // Only anchored alternatives need a second-unit map for every ASCII
    // lead. A plain escape can share the class path via fs_rx_atom, which
    // distinguishes a word boundary outside a class from a backspace in it.
    raw(
        module,
        "fs_regexp_fast_class",
        &[("$record", T::r#ref("$RegExpRecord"))],
        Some(T::Anyref),
        &[
            ("$bits", T::I32),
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
        ],
        &format!(
            "local.get $record struct.get $RegExpRecord $bits local.tee $bits
             i32.const 64 i32.and if ref.null any return end
             local.get $bits i32.const 36 i32.and i32.const 36 i32.eq if ref.null any return end
             local.get $record struct.get $RegExpRecord $source local.tee $src
             call $fs_regex_string_length local.tee $len
             i32.const 2 i32.lt_s if ref.null any return end
             local.get $src i32.const 0 {CODE} local.tee $c i32.const 91 i32.eq
             local.get $c i32.const 92 i32.eq local.get $len i32.const 2 i32.eq i32.and i32.or if
               i32.const 3 array.new_default $I64Array local.set $out
               local.get $c i32.const 91 i32.eq if
                 local.get $src i32.const 1 {CODE} i32.const 94 i32.eq local.set $k
                 local.get $src local.get $k local.get $len local.get $out ref.as_non_null
                 local.get $bits i32.const 4 i32.and i32.const 1 i32.or call $fs_rx_class
                 local.get $len i32.ne if ref.null any return end
               else
                 local.get $src i32.const 0 local.get $len local.get $out ref.as_non_null call $fs_rx_atom
                 local.get $len i32.ne if ref.null any return end
               end
               local.get $out i32.const 0 array.get $I64Array local.set $lo
               local.get $out i32.const 1 array.get $I64Array local.set $hi
               local.get $bits i32.const 4 i32.and if
                 local.get $hi
                 local.get $hi i64.const 0x7FFFFFE i64.and i64.const 32 i64.shl i64.or
                 local.get $hi i64.const 0x7FFFFFE00000000 i64.and i64.const 32 i64.shr_u i64.or
                 local.set $hi
               end
               local.get $out i32.const 2 array.get $I64Array i32.wrap_i64 local.set $g
               local.get $k if
                 local.get $lo i64.const -1 i64.xor local.set $lo
                 local.get $hi i64.const -1 i64.xor local.set $hi
                 local.get $g i32.const 2 i32.or local.set $g
               end
               local.get $g i32.eqz if
                 local.get $lo i32.wrap_i64 local.get $lo i64.const 32 i64.shr_u i32.wrap_i64
                 local.get $hi i32.wrap_i64 local.get $hi i64.const 32 i64.shr_u i32.wrap_i64
                 array.new_fixed $I32Array 4 return
               end
               local.get $lo i32.wrap_i64 local.get $lo i64.const 32 i64.shr_u i32.wrap_i64
               local.get $hi i32.wrap_i64 local.get $hi i64.const 32 i64.shr_u i32.wrap_i64
               local.get $g array.new_fixed $I32Array 5 return
             end
             local.get $c i32.const 94 i32.ne if ref.null any return end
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
    let check = "local.get $c i32.const 128 i32.lt_u if
           local.get $c i32.const 64 i32.lt_u if (result i64) local.get $lo else local.get $hi end
           local.get $c i64.extend_i32_u i64.shr_u i64.const 1 i64.and i64.eqz i32.eqz if i32.const 1 return end
         else
           local.get $ws i32.const 1 i32.and if (result i32) local.get $c call $fs_regexp_space_unit else i32.const 0 end
           local.get $ws i32.const 1 i32.shr_u i32.xor if i32.const 1 return end
         end";
    let bit = "local.get $c i32.const 64 i32.lt_u if (result i64) local.get $lo else local.get $hi end
         local.get $c i64.extend_i32_u i64.shr_u i64.const 1 i64.and i64.eqz";
    let load = |k: &str, target: &str| {
        format!(
            "local.get $words {k} array.get $I32Array i64.extend_i32_u
             local.get $words {k} i32.const 1 i32.add array.get $I32Array i64.extend_i32_u i64.const 32 i64.shl i64.or
             local.set ${target}"
        )
    };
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
            "{lo0} {hi0}
             local.get $words array.len i32.const 6 i32.ge_u if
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
    // The runtime's classifier and scan take the new shapes first. A frozen
    // runtime function already has its prelude.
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
}
