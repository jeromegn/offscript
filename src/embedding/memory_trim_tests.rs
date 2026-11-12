use super::*;
use crate::units::{testing, Variant};
use wasmtime::{Instance, Module, RootScope, Store, Val};

type TestStore = Store<crate::host::Host>;
fn start() -> (TestStore, Instance) {
    let options = crate::JavascriptOptions::default();
    let unit = testing::units(Variant::Script, options, &[""]).remove(0);
    let (store, runtime, result) = testing::start(options, &unit, true);
    assert_eq!(result.unwrap(), 0);
    (store, runtime)
}
fn turn(store: &mut TestStore, source: &str, tiered: bool) {
    let mut scope = RootScope::new(store);
    let lazy = tiered.then(|| compile_lazy_script_snapshot(&snapshot_independent_lazy_script_unit(
        &mut scope, source, 0, &crate::lazy::LazyOptions { tier_threshold: Some(2), ..Default::default() }).unwrap()).unwrap());
    let eager = lazy.is_none().then(|| compile_script_unit(&mut scope, source).unwrap());
    let unit = eager.as_ref().or_else(|| lazy.as_ref().map(|l| &l.unit)).unwrap();
    let module = Module::new(testing::engine(), &unit.wasm).unwrap();
    let entry = if let Some(unit) = &lazy { link_lazy_script_unit(&mut scope, unit, &module) }
        else { link_script_unit(&mut scope, unit, &module) }.unwrap();
    entry.call(&mut scope, &[], &mut [Val::AnyRef(None)]).unwrap();
}
fn anon() -> u64 {
    std::fs::read_to_string("/proc/self/status").unwrap().lines()
        .find_map(|line| line.strip_prefix("RssAnon:").map(|v| v.split_whitespace().next().unwrap().parse::<u64>().unwrap() * 1024)).unwrap()
}

#[test]
fn deferred_nested_timer_preserves_capture_and_target_policy() {
    for threshold in [2, u32::MAX] {
        let output = crate::host::run_lazy_program(include_str!("../../tests/js/tier0-nested-timer-capture.js"),
            &crate::lazy::LazyOptions { tier_threshold: Some(threshold), ..Default::default() }, Default::default()).unwrap();
        assert_eq!(output, include_str!("../../tests/js/tier0-nested-timer-capture.stdout"));
    }
}

#[test]
#[cfg(target_os = "linux")]
fn full_memory_trim_releases_resident_pages_and_preserves_frames() {
    const CHILD: &str = "FERROSCRIPT_MEMORY_TRIM_CHILD";
    if std::env::var_os(CHILD).is_none() {
        // Isolate process RSS from other library tests and their compilations.
        let output = std::process::Command::new(testing::executable()).args([
            "--exact", "embedding::memory_trim_tests::full_memory_trim_releases_resident_pages_and_preserves_frames", "--nocapture"])
            .env(CHILD, "1").output().unwrap();
        assert!(output.status.success(), "{}\n{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
        eprintln!("{}", String::from_utf8_lossy(&output.stderr));
        return;
    }
    let (mut store, runtime) = start();
    turn(&mut store, "function trimHot(x) { return x+1; } for(var hot=0;hot<8;hot++) trimHot(hot); var resumeTrim; var asyncTrimValue=0; (async function(){ var captured=41; await new Promise(function(resolve){resumeTrim=resolve;}); return captured+1; })().then(function(v){asyncTrimValue=v;}); var suspendedTrim = (function* () { var captured = {answer:42}; yield 1; return captured.answer; })(); if (suspendedTrim.next().value !== 1) throw new Error('initial yield');", true);
    // Another module owns this memory. Installing its accessor cache must not
    // make it eligible for the runtime's page discard.
    let external = wasmtime::Memory::new(&mut store, wasmtime::MemoryType::new(16, None)).unwrap();
    external.data_mut(&mut store).fill(91);
    let accessors = crate::external_buffers::ExternalMemory::new(&mut store, runtime, external).unwrap();
    turn(&mut store, "var keptTrim = new Uint8Array(1048576); keptTrim.fill(3); var deadTrim = new Uint8Array(67108864); deadTrim.fill(7); deadTrim = null; var trashTrim = []; for (var n=0;n<300000;n++) trashTrim.push({index:n,text:'abcdefgh'.repeat(16)}); trashTrim = null;", false);
    let before = anon();
    let report = trim_memory(&mut store, runtime, TrimLevel::Full).unwrap();
    let after = anon();
    eprintln!("full-trim {:?}; RssAnon {} -> {}", report, before, after);
    assert!(report.gc_heap_bytes >= 8 << 20, "{report:?}");
    assert!(report.linear_memory_bytes >= 64 << 20, "{report:?}");
    assert!(report.resident_before_bytes.unwrap() > report.resident_after_bytes.unwrap() + (32 << 20), "{report:?}");
    assert!(before > after + (32 << 20), "RSS did not fall enough: {before} -> {after}");
    assert!(external.data(&store).iter().all(|&b| b == 91));
    // The evicted compiled accessor module's installed instance still works.
    let _external_buffer = accessors.buffer(&mut store, runtime).unwrap();
    turn(&mut store, "if (trimHot(41) !== 42) throw new Error('native tier'); resumeTrim(); __fsDrain(); if(asyncTrimValue !== 42) throw new Error('async frame'); if (suspendedTrim.next().value !== 42) throw new Error('resumed capture'); if (keptTrim[0] !== 3) throw new Error('live buffer'); var reusedTrim = new Uint8Array(67108864); if (reusedTrim[0] !== 0 || reusedTrim[67108863] !== 0) throw new Error('free-list zeroing'); console.log('trim continuation ok');", false);
    assert!(String::from_utf8_lossy(&store.data().stdout).contains("trim continuation ok"));
    store.enable_gc_diagnostics();
    let collections = |store: &TestStore| store.gc_heap_diagnostics().into_iter().find(|(n,_)| *n == "collections").unwrap().1;
    // A COW placed-data page must keep its private write across light trim.
    let own = runtime.get_memory(&mut store, "memory").unwrap();
    let at = own.data_size(&store);
    own.grow(&mut store, 1).unwrap();
    let path = std::env::current_dir().unwrap().join("target").join(format!("trim-mapped-{}", std::process::id()));
    std::fs::write(&path, vec![7u8; 65536]).unwrap();
    let file = std::fs::File::open(&path).unwrap();
    // SAFETY: this test never modifies the file, and the mapping stays wholly
    // inside an unused newly grown runtime-memory page.
    unsafe { own.ferroscript_map_file_private(&mut store, at, &file, 0, 65536) }.unwrap().unwrap();
    own.data_mut(&mut store)[at] = 99;
    let id = ((at / 65536) as u64) << 17 | 1;
    drop(crate::host::Sentinel { kind: -1, id, order: 0, deaths: store.data().embedded.weak().clone() });
    let before = collections(&store);
    let light = trim_memory(&mut store, runtime, TrimLevel::Light).unwrap();
    assert_eq!(collections(&store), before, "light trim must not collect");
    assert_eq!(own.data(&store)[at], 99, "trim reset a COW placed-data write");
    assert_eq!(store.data().embedded.weak().pop_cell(-1), Some(id), "mapped range was marked discarded");
    std::fs::remove_file(path).unwrap();
    // Already-discarded buffer notices must retain their zero-filled marker.
    assert!(light.linear_memory_bytes < 64 << 20, "dead buffer was discarded twice: {light:?}");
}

#[test]
fn memory_trim_refuses_guest_reentrancy() {
    let (mut store, runtime) = start();
    let mut linker = wasmtime::Linker::new(testing::engine());
    linker.func_wrap("test", "trim", move |mut caller: wasmtime::Caller<'_, crate::host::Host>| {
        let error = trim_memory(&mut caller, runtime, TrimLevel::Full).unwrap_err();
        assert!(error.to_string().contains("between guest turns"), "{error:#}");
    }).unwrap();
    let module = Module::new(testing::engine(), r#"(module (import "test" "trim" (func $trim)) (func (export "run") call $trim))"#).unwrap();
    let instance = linker.instantiate(&mut store, &module).unwrap();
    instance.get_typed_func::<(), ()>(&mut store, "run").unwrap().call(&mut store, ()).unwrap();
}

/// Manual timing probe; use a release build for shipping cost measurements.
#[test]
#[ignore]
fn memory_trim_measurements() {
    let (mut store, runtime) = start();
    let page = std::fs::read_to_string("/data/ferro-agents/shared-bench/page.js").unwrap();
    turn(&mut store, &page, true);
    for level in [TrimLevel::Light, TrimLevel::Full] {
        let before = anon();
        let report = trim_memory(&mut store, runtime, level).unwrap();
        eprintln!("page {level:?}: {report:?}; RssAnon {before} -> {}", anon());
    }
    for count in [200000, 800000] {
        turn(&mut store, &format!("var trimLive = []; for (var i=0;i<{count};i++) trimLive.push({{i:i, text:'abcdefgh'.repeat(8)}}); var trimDead = new Uint8Array(67108864); trimDead.fill(9); trimDead=null;"), false);
        let live = store.gc_heap_allocated_bytes();
        for level in [TrimLevel::Light, TrimLevel::Full] {
            let before = anon();
            let report = trim_memory(&mut store, runtime, level).unwrap();
            eprintln!("large {count} occupied {live} {level:?}: {report:?}; RssAnon {before} -> {}", anon());
        }
    }
}
