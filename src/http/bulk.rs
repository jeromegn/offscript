//! Optional GC-array transport at the existing dispatch boundary. Guest code
//! snapshots outgoing bytes using shared backing arrays where possible; no
//! guest-to-host imports are added. ByteBuffer writes detach shared storage.
use super::{guest::raw, protocol::BULK_THRESHOLD};
use tarnik_ast::{Global, StructField, WasmType as T, WatInstruction as W, WatModule};

pub(super) fn install(m: &mut WatModule) {
    m.add_type(
        "$fs_http_bulk_body",
        T::Struct(vec![
            StructField {
                name: Some("$bytes".into()),
                ty: T::r#ref("$fs_http_bytes"),
                mutable: false,
            },
            StructField {
                name: Some("$next".into()),
                ty: T::ref_null("$fs_http_bulk_body"),
                mutable: false,
            },
            StructField {
                name: Some("$offset".into()),
                ty: T::I32,
                mutable: false,
            },
            StructField {
                name: Some("$length".into()),
                ty: T::I32,
                mutable: false,
            },
        ]),
    );
    for (name, ty, mutable, initial) in [
        ("fs_http_bulk_version", T::I32, false, W::i32_const(2)),
        ("fs_http_bulk_enabled", T::I32, true, W::i32_const(0)),
        ("fs_http_bulk_count", T::I32, true, W::i32_const(0)),
        ("fs_http_out_logical", T::I32, true, W::i32_const(0)),
        (
            "fs_http_bulk_head",
            T::ref_null("$fs_http_bulk_body"),
            true,
            W::ref_null(T::ref_null("$fs_http_bulk_body")),
        ),
    ] {
        m.globals.insert(
            format!("${name}"),
            Global {
                name: format!("${name}"),
                ty,
                mutable,
                init: vec![initial],
            },
        );
        m.add_export(name, "global", format!("${name}"));
    }
    // Borrow only when length >= ceil(backing length / 2); a small view must
    // not retain a disproportionately large array. Subtraction avoids overflow.
    raw(
        m,
        "fs_http_bulk_snapshot",
        &[
            ("$source", T::Anyref),
            ("$offset", T::I32),
            ("$length", T::I32),
        ],
        Some(T::I32),
        &[
            ("$bytes", T::r#ref("$fs_http_bytes")),
            ("$copy", T::r#ref("$fs_http_bytes")),
            ("$slot", T::I32),
            ("$borrow", T::I32),
        ],
        r#"
        global.get $fs_http_bulk_count local.tee $slot i32.const 1024 i32.ge_u if unreachable end
        local.get $source call $fs_http_bytes_read local.set $bytes
        local.get $offset local.get $bytes array.len i32.gt_u if unreachable end
        local.get $length local.get $bytes array.len local.get $offset i32.sub i32.gt_u if unreachable end
        local.get $source ref.test (ref $fs_http_byte_owner)
        local.get $length local.get $bytes array.len local.get $length i32.sub i32.ge_u i32.and local.set $borrow
        local.get $borrow if
            local.get $source ref.cast (ref $fs_http_byte_owner) i32.const 1 struct.set $fs_http_byte_owner $shared
        else
            local.get $length array.new_default $fs_http_bytes local.set $copy
            local.get $copy i32.const 0 local.get $bytes local.get $offset local.get $length array.copy $fs_http_bytes $fs_http_bytes
            local.get $copy local.set $bytes
            i32.const 0 local.set $offset
            global.get $fs_http_guest_copies local.get $length i64.extend_i32_u i64.add global.set $fs_http_guest_copies
        end
        local.get $bytes global.get $fs_http_bulk_head local.get $offset local.get $length struct.new $fs_http_bulk_body global.set $fs_http_bulk_head
        local.get $slot i32.const 1 i32.add global.set $fs_http_bulk_count
        local.get $slot
    "#,
    );
    // Keep the negotiation self-describing for other embedders and diagnostics.
    m.globals.insert(
        "$fs_http_bulk_threshold".into(),
        Global {
            name: "$fs_http_bulk_threshold".into(),
            ty: T::I32,
            mutable: false,
            init: vec![W::i32_const(BULK_THRESHOLD as i32)],
        },
    );
    m.add_export(
        "fs_http_bulk_threshold",
        "global",
        "$fs_http_bulk_threshold",
    );
}
