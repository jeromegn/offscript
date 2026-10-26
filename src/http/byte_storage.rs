//! ByteBuffer views share an owner. Queued output snapshots retain its backing
//! array, and the next write detaches that owner so every JS alias stays live.
use super::guest::raw;
use tarnik_ast::{StructField, WasmType as T, WatModule};

pub(super) fn install(m: &mut WatModule) {
    m.add_type(
        "$fs_http_byte_owner",
        T::Struct(vec![
            StructField {
                name: Some("$data".into()),
                ty: T::r#ref("$fs_http_bytes"),
                mutable: true,
            },
            StructField {
                name: Some("$shared".into()),
                ty: T::I32,
                mutable: true,
            },
        ]),
    );
    raw(
        m,
        "fs_http_bytes_wrap",
        &[("$value", T::Anyref)],
        Some(T::r#ref("$fs_http_byte_owner")),
        &[],
        r#"
        local.get $value ref.test (ref $fs_http_byte_owner)
        if local.get $value ref.cast (ref $fs_http_byte_owner) return end
        local.get $value ref.cast (ref $fs_http_bytes) i32.const 0 struct.new $fs_http_byte_owner
        "#,
    );
    raw(
        m,
        "fs_http_bytes_read",
        &[("$value", T::Anyref)],
        Some(T::r#ref("$fs_http_bytes")),
        &[],
        r#"
        local.get $value ref.test (ref $fs_http_byte_owner)
        if local.get $value ref.cast (ref $fs_http_byte_owner) struct.get $fs_http_byte_owner $data return end
        local.get $value ref.cast (ref $fs_http_bytes)
        "#,
    );
    raw(
        m,
        "fs_http_bytes_write",
        &[("$value", T::Anyref)],
        Some(T::r#ref("$fs_http_bytes")),
        &[
            ("$owner", T::r#ref("$fs_http_byte_owner")),
            ("$old", T::r#ref("$fs_http_bytes")),
            ("$copy", T::r#ref("$fs_http_bytes")),
        ],
        r#"
        local.get $value ref.test (ref $fs_http_byte_owner) i32.eqz
        if local.get $value ref.cast (ref $fs_http_bytes) return end
        local.get $value ref.cast (ref $fs_http_byte_owner) local.set $owner
        local.get $owner struct.get $fs_http_byte_owner $data local.set $old
        local.get $owner struct.get $fs_http_byte_owner $shared i32.eqz
        if local.get $old return end
        local.get $old array.len array.new_default $fs_http_bytes local.set $copy
        local.get $copy i32.const 0 local.get $old i32.const 0 local.get $old array.len array.copy $fs_http_bytes $fs_http_bytes
        local.get $owner local.get $copy struct.set $fs_http_byte_owner $data
        local.get $owner i32.const 0 struct.set $fs_http_byte_owner $shared
        global.get $fs_http_guest_copies local.get $old array.len i64.extend_i32_u i64.add global.set $fs_http_guest_copies
        local.get $copy
        "#,
    );
}
