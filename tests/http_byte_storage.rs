#![cfg(feature = "http")]

#[test]
fn queued_bytes_share_until_write_and_small_views_copy() {
    let artifact = ferroscript::http::compile_http("").unwrap();
    let mut wat = artifact.wat.replace(
        "(export \"wasi:cli/run@0.2.1#run\" (func $outer_init))",
        "(export \"wasi:cli/run@0.2.1#run\" (func $check_byte_storage))",
    );
    let at = wat.rfind(')').unwrap();
    wat.insert_str(at, r#"
        (func $check_byte_storage (result i32)
            (local $owner (ref null $fs_http_byte_owner))
            (local $alias (ref null $fs_http_byte_owner))
            (local $raw (ref null $fs_http_bytes))
            (local $node (ref null $fs_http_bulk_body))
            call $outer_init drop
            i64.const 0 global.set $fs_http_guest_copies
            i32.const 8192 array.new_default $fs_http_bytes local.tee $raw
            call $fs_http_bytes_wrap local.tee $owner
            call $fs_http_bytes_wrap local.set $alias
            local.get $owner local.get $alias ref.eq i32.eqz if unreachable end
            local.get $owner i32.const 2048 i32.const 4096 call $fs_http_bulk_snapshot drop
            global.get $fs_http_bulk_head local.tee $node ref.as_non_null
            struct.get $fs_http_bulk_body $bytes local.get $raw ref.eq i32.eqz if unreachable end
            local.get $node ref.as_non_null struct.get $fs_http_bulk_body $offset i32.const 2048 i32.ne if unreachable end
            local.get $node ref.as_non_null struct.get $fs_http_bulk_body $length i32.const 4096 i32.ne if unreachable end
            global.get $fs_http_guest_copies i64.eqz i32.eqz if unreachable end
            local.get $alias call $fs_http_bytes_write i32.const 2048 i32.const 17 array.set $fs_http_bytes
            local.get $owner call $fs_http_bytes_read i32.const 2048 array.get_u $fs_http_bytes i32.const 17 i32.ne if unreachable end
            local.get $raw ref.as_non_null i32.const 2048 array.get_u $fs_http_bytes if unreachable end
            local.get $owner call $fs_http_bytes_read local.get $raw ref.eq if unreachable end
            global.get $fs_http_guest_copies i64.const 8192 i64.ne if unreachable end
            local.get $alias call $fs_http_bytes_write drop
            global.get $fs_http_guest_copies i64.const 8192 i64.ne if unreachable end
            local.get $owner i32.const 2048 i32.const 4096 call $fs_http_bulk_snapshot drop
            global.get $fs_http_bulk_head ref.as_non_null struct.get $fs_http_bulk_body $bytes
            local.get $owner call $fs_http_bytes_read ref.eq i32.eqz if unreachable end
            global.get $fs_http_guest_copies i64.const 8192 i64.ne if unreachable end

            i32.const 8192 array.new_default $fs_http_bytes call $fs_http_bytes_wrap local.set $owner
            local.get $owner i32.const 1 i32.const 4095 call $fs_http_bulk_snapshot drop
            global.get $fs_http_bulk_head local.tee $node ref.as_non_null
            struct.get $fs_http_bulk_body $bytes array.len i32.const 4095 i32.ne if unreachable end
            local.get $node ref.as_non_null struct.get $fs_http_bulk_body $offset if unreachable end
            local.get $owner ref.as_non_null struct.get $fs_http_byte_owner $shared if unreachable end
            global.get $fs_http_guest_copies i64.const 12287 i64.ne if unreachable end

            i32.const 8 array.new_default $fs_http_bytes local.set $raw
            local.get $raw i32.const 1 i32.const 4 call $fs_http_bulk_snapshot drop
            local.get $raw call $fs_http_bytes_write i32.const 1 i32.const 99 array.set $fs_http_bytes
            global.get $fs_http_bulk_head ref.as_non_null struct.get $fs_http_bulk_body $bytes
            i32.const 0 array.get_u $fs_http_bytes if unreachable end
            global.get $fs_http_guest_copies i64.const 12291 i64.ne if unreachable end
            i32.const 0
        )
    "#);
    assert_eq!(
        ferroscript::execute_javascript(&wat::parse_str(wat).unwrap()).unwrap(),
        ""
    );
}
