//! Version 2 transport metadata, encoded and decoded entirely inside Wasm.
use super::{
    guest::{FRAME_CAPACITY, raw},
    protocol::{BULK_BODY, BULK_THRESHOLD},
};
use tarnik_ast::{Global, WasmType as T, WatInstruction as W, WatModule};

pub(super) fn install(m: &mut WatModule) {
    m.globals.insert(
        "$fs_packet_cursor".into(),
        Global {
            name: "$fs_packet_cursor".into(),
            ty: T::I32,
            mutable: true,
            init: vec![W::i32_const(0)],
        },
    );
    m.globals.insert(
        "$fs_packet_version".into(),
        Global {
            name: "$fs_packet_version".into(),
            ty: T::I32,
            mutable: false,
            init: vec![W::i32_const(2)],
        },
    );
    m.add_export(
        "ferroscript.http.packet_version",
        "global",
        "$fs_packet_version",
    );
    // This synchronous decoder invokes no user JavaScript; scratch cannot
    // reenter or span await and is reset before every packet.
    raw(
        m,
        "fs_packet_u32",
        &[("$data", T::r#ref("$fs_http_bytes")), ("$end", T::I32)],
        Some(T::I32),
        &[("$at", T::I32)],
        r#"
        global.get $fs_packet_cursor local.set $at
        local.get $at local.get $end i32.gt_u if unreachable end
        local.get $end local.get $at i32.sub i32.const 4 i32.lt_u if unreachable end
        local.get $at i32.const 4 i32.add global.set $fs_packet_cursor
        local.get $data local.get $at call $fs_http_read_u32
    "#,
    );
    raw(
        m,
        "fs_packet_text",
        &[("$data", T::r#ref("$fs_http_bytes")), ("$end", T::I32)],
        Some(T::Anyref),
        &[("$length", T::I32), ("$at", T::I32)],
        r#"
        local.get $data local.get $end call $fs_packet_u32 local.set $length
        global.get $fs_packet_cursor local.set $at
        local.get $length local.get $end local.get $at i32.sub i32.gt_u if unreachable end
        local.get $at local.get $length i32.add global.set $fs_packet_cursor
        local.get $data local.get $at local.get $length i32.const 0 call $fs_http_utf8_decode_impl
    "#,
    );
    let mut read = String::from(
        r#"
        local.get $data array.len i32.const 24 i32.lt_u if unreachable end
        local.get $data i32.const 0 call $fs_http_read_u32 i32.const -2147483648 i32.and i32.eqz if unreachable end
        local.get $data i32.const 12 call $fs_http_read_u32 local.set $ml
        local.get $ml i32.const 65536 i32.gt_u local.get $ml i32.const 4 i32.lt_u i32.or if unreachable end
        local.get $ml local.get $data array.len i32.const 20 i32.sub i32.gt_u if unreachable end
        local.get $ml i32.const 20 i32.add local.set $end
        i32.const 20 global.set $fs_packet_cursor
        local.get $data local.get $end call $fs_packet_u32 local.set $flags
        local.get $flags i32.const -128 i32.and if unreachable end
        local.get $flags i32.const 16 i32.and i32.eqz i32.eqz local.get $flags i32.const 8 i32.and i32.eqz i32.and if unreachable end
        local.get $flags i32.eqz if
            global.get $fs_packet_cursor local.get $end i32.ne if unreachable end
            ref.null any return
        end
        i32.const 6 call $create_array local.tee $meta struct.get $Array $array local.set $items
    "#,
    );
    for (bit, slot) in [(1, 0), (2, 1)] {
        read.push_str(&format!(r#"
        local.get $flags i32.const {bit} i32.and if
            local.get $items i32.const {slot} local.get $data local.get $end call $fs_packet_text array.set $AnyrefArray
        end
    "#));
    }
    read.push_str(r#"
        local.get $flags i32.const 4 i32.and if
            local.get $data local.get $end call $fs_packet_u32 local.set $count
            local.get $count i32.const 256 i32.gt_u if unreachable end
            local.get $count call $create_array local.set $headers
            local.get $items i32.const 2 local.get $headers array.set $AnyrefArray
            block $done loop $headers
                local.get $i local.get $count i32.ge_u br_if $done
                i32.const 2 call $create_array local.set $pair
                local.get $pair struct.get $Array $array i32.const 0 local.get $data local.get $end call $fs_packet_text array.set $AnyrefArray
                local.get $pair struct.get $Array $array i32.const 1 local.get $data local.get $end call $fs_packet_text array.set $AnyrefArray
                local.get $headers struct.get $Array $array local.get $i local.get $pair array.set $AnyrefArray
                local.get $i i32.const 1 i32.add local.set $i br $headers
            end end
        end
        local.get $flags i32.const 8 i32.and if
            local.get $items i32.const 3 local.get $flags i32.const 16 i32.and i32.eqz i32.eqz call $new_boolean array.set $AnyrefArray
        end
        local.get $flags i32.const 32 i32.and if
            local.get $items i32.const 4 local.get $data local.get $end call $fs_packet_text array.set $AnyrefArray
        end
        local.get $flags i32.const 64 i32.and if
            local.get $data local.get $end call $fs_packet_u32 local.set $low
            local.get $items i32.const 5 local.get $low i64.extend_i32_u
            local.get $data local.get $end call $fs_packet_u32 i64.extend_i32_u i64.const 32 i64.shl i64.or
            f64.reinterpret_i64 call $new_number array.set $AnyrefArray
        end
        global.get $fs_packet_cursor local.get $end i32.ne if unreachable end
        local.get $meta
    "#);
    raw(
        m,
        "fs_packet_metadata",
        &[("$data", T::r#ref("$fs_http_bytes"))],
        Some(T::Anyref),
        &[
            ("$ml", T::I32),
            ("$end", T::I32),
            ("$flags", T::I32),
            ("$count", T::I32),
            ("$i", T::I32),
            ("$low", T::I32),
            ("$meta", T::r#ref("$Array")),
            ("$items", T::r#ref("$AnyrefArray")),
            ("$headers", T::r#ref("$Array")),
            ("$pair", T::r#ref("$Array")),
        ],
        &read,
    );
    raw(
        m,
        "fs_packet_write_text",
        &[("$at", T::I32), ("$limit", T::I32), ("$text", T::Anyref)],
        Some(T::I32),
        &[("$bytes", T::r#ref("$fs_http_bytes")), ("$length", T::I32)],
        r#"
        local.get $text call $fs_http_string_length i32.const 65536 i32.gt_u if unreachable end
        local.get $text call $fs_http_utf8_encode local.tee $bytes array.len local.set $length
        local.get $at local.get $limit i32.gt_u if unreachable end
        local.get $length i32.const 4 i32.add local.get $limit local.get $at i32.sub i32.gt_u if unreachable end
        local.get $at local.get $length i32.store
        local.get $bytes i32.const 0 local.get $length local.get $at i32.const 4 i32.add call $fs_http_copy_out
        local.get $at i32.const 4 i32.add local.get $length i32.add
    "#,
    );
    let mut write = format!(
        r#"
        global.get $fs_http_out_len i32.const {cap} i32.const 24 i32.sub i32.gt_u if unreachable end
        global.get $fs_http_out global.get $fs_http_out_len i32.add local.set $start
        global.get $fs_http_out i32.const {cap} i32.add local.set $limit
        local.get $start i32.const 65556 i32.add local.get $limit i32.lt_u
        if local.get $start i32.const 65556 i32.add local.set $limit end
        local.get $start i32.const 24 i32.add local.set $at
    "#,
        cap = FRAME_CAPACITY
    );
    for (name, bit) in [("url", 1), ("method", 2)] {
        write.push_str(&format!(r#"
        local.get ${name} ref.is_null i32.eqz if
            local.get $flags i32.const {bit} i32.or local.set $flags
            local.get $at local.get $limit local.get ${name} call $fs_packet_write_text local.set $at
        end
    "#));
    }
    write.push_str(r#"
        local.get $headers ref.is_null i32.eqz if
            local.get $flags i32.const 4 i32.or local.set $flags
            local.get $headers ref.cast (ref $Array) local.tee $list struct.get $Array $length local.set $count
            local.get $count i32.const 256 i32.gt_u if unreachable end
            local.get $at i32.const 4 i32.add local.get $limit i32.gt_u if unreachable end
            local.get $at local.get $count i32.store local.get $at i32.const 4 i32.add local.set $at
            block $done loop $headers
                local.get $i local.get $count i32.ge_u br_if $done
                local.get $list struct.get $Array $array local.get $i array.get $AnyrefArray ref.cast (ref $Array) local.set $pair
                local.get $pair struct.get $Array $length i32.const 2 i32.ne if unreachable end
                local.get $at local.get $limit local.get $pair struct.get $Array $array i32.const 0 array.get $AnyrefArray call $fs_packet_write_text local.set $at
                local.get $at local.get $limit local.get $pair struct.get $Array $array i32.const 1 array.get $AnyrefArray call $fs_packet_write_text local.set $at
                local.get $i i32.const 1 i32.add local.set $i br $headers
            end end
        end
        local.get $complete i32.const 0 i32.ge_s if
            local.get $flags i32.const 8 i32.or local.set $flags
            local.get $complete if local.get $flags i32.const 16 i32.or local.set $flags end
        end
        local.get $error ref.is_null i32.eqz if
            local.get $flags i32.const 32 i32.or local.set $flags
            local.get $at local.get $limit local.get $error call $fs_packet_write_text local.set $at
        end
        local.get $delay ref.is_null i32.eqz if
            local.get $flags i32.const 64 i32.or local.set $flags
            local.get $at i32.const 8 i32.add local.get $limit i32.gt_u if unreachable end
            local.get $at local.get $delay ref.cast (ref $Number) struct.get $Number $value f64.store
            local.get $at i32.const 8 i32.add local.set $at
        end
        local.get $at local.get $start i32.sub i32.const 20 i32.sub local.set $ml
    "#);
    write.push_str(&format!(r#"
        local.get $bl i32.const {cap} i32.gt_u if unreachable end
        global.get $fs_http_out_logical i32.const 20 i32.add local.get $ml i32.add local.get $bl i32.add
        local.tee $logical i32.const {cap} i32.gt_u if unreachable end
        global.get $fs_http_bulk_enabled local.get $bl i32.const {threshold} i32.ge_u i32.and
        if
            local.get $at global.get $fs_http_out i32.sub i32.const 4 i32.add local.tee $end i32.const {cap} i32.gt_u if unreachable end
            local.get $at local.get $body local.get $bo local.get $bl call $fs_http_bulk_snapshot i32.store
            local.get $kind i32.const {bulk} i32.or local.set $kind
        else
            local.get $at global.get $fs_http_out i32.sub local.get $bl i32.add local.tee $end i32.const {cap} i32.gt_u if unreachable end
            local.get $bl if local.get $body call $fs_http_bytes_read local.get $bo local.get $bl local.get $at call $fs_http_copy_out end
        end
        local.get $start local.get $kind i32.const -2147483648 i32.or i32.store
        local.get $start local.get $id i32.store offset=4
        local.get $start local.get $aux i32.store offset=8
        local.get $start local.get $ml i32.store offset=12
        local.get $start local.get $bl i32.store offset=16
        local.get $start local.get $flags i32.store offset=20
        local.get $end global.set $fs_http_out_len
        local.get $logical global.set $fs_http_out_logical
    "#,cap=FRAME_CAPACITY, threshold=BULK_THRESHOLD, bulk=BULK_BODY));
    raw(
        m,
        "fs_packet_emit",
        &[
            ("$kind", T::I32),
            ("$id", T::I32),
            ("$aux", T::I32),
            ("$url", T::Anyref),
            ("$method", T::Anyref),
            ("$headers", T::Anyref),
            ("$complete", T::I32),
            ("$error", T::Anyref),
            ("$delay", T::Anyref),
            ("$body", T::Anyref),
            ("$bo", T::I32),
            ("$bl", T::I32),
        ],
        None,
        &[
            ("$start", T::I32),
            ("$at", T::I32),
            ("$limit", T::I32),
            ("$end", T::I32),
            ("$ml", T::I32),
            ("$flags", T::I32),
            ("$logical", T::I32),
            ("$count", T::I32),
            ("$i", T::I32),
            ("$list", T::r#ref("$Array")),
            ("$pair", T::r#ref("$Array")),
        ],
        &write,
    );
}
