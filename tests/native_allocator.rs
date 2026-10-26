#![cfg(all(feature = "jemalloc", target_os = "linux"))]

#[path = "../src/bin/shared/allocator.rs"]
mod install;

fn control<T: Copy + Default>(name: &std::ffi::CStr) -> T {
    let mut value = T::default();
    let mut size = std::mem::size_of::<T>();
    // SAFETY: callers use fixed scalar mallctl keys with their documented
    // types, writable output storage of the matching size, and no write input.
    let status = unsafe {
        tikv_jemalloc_sys::mallctl(
            name.as_ptr(),
            (&mut value as *mut T).cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    assert_eq!(status, 0, "{name:?}");
    assert_eq!(size, std::mem::size_of::<T>());
    value
}

#[test]
fn compiled_allocator_enables_background_decay_before_main() {
    // Query effective allocator state, rather than checking our config string.
    assert!(control::<bool>(c"opt.background_thread"));
    assert!(control::<bool>(c"background_thread"));
    assert_eq!(control::<isize>(c"opt.dirty_decay_ms"), 1000);
    assert_eq!(control::<isize>(c"opt.muzzy_decay_ms"), 1000);
    assert_eq!(control::<isize>(c"arenas.dirty_decay_ms"), 1000);
    assert_eq!(control::<isize>(c"arenas.muzzy_decay_ms"), 1000);
}

#[cfg(feature = "http")]
#[tokio::test]
async fn glibc_trim_is_rejected_when_rust_uses_jemalloc() {
    let result = ferroscript::http::start(ferroscript::http::ServerConfig {
        native_heap_idle_after: Some(std::time::Duration::from_millis(10)),
        ..Default::default()
    })
    .await;
    assert!(
        result
            .err()
            .unwrap()
            .to_string()
            .contains("jemalloc uses background decay")
    );
}
