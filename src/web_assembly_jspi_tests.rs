//! Original owned-activation probes; no WPT source is embedded here.
use wasmtime::{Engine, Store, Module, Instance, Func, Val, OwnedContinuation, ExternRef, Collector, RootScope};

pub(crate) const ADAPTER: &str = r#"(module
  (type $body (func (param externref) (result externref)))
  (type $stack (cont $body))
  (import "host" "boundary" (func $boundary))
  (tag $yield (param externref) (result externref))
  (tag $reject (export "reject_tag") (param externref))
  (global $saved (mut (ref null $stack)) (ref.null $stack))
  (global (export "pending") (mut i32) (i32.const 0))
  (func $entry (export "owned_entry") (type $body) (param $x externref) (result externref)
    (block $caught (result externref)
      (try_table (result externref) (catch $reject $caught)
        local.get $x call $boundary suspend $yield
        call $boundary suspend $yield drop local.get $x)))
  (elem declare func $entry)
  (func (export "start") (type $body) (param $x externref) (result externref)
    (block $yielded (result externref (ref $stack))
      local.get $x ref.func $entry cont.new $stack
      resume $stack (on $yield $yielded)
      i32.const 0 global.set 1 return)
    global.set $saved i32.const 1 global.set 1)
  (func (export "resume") (type $body) (param $x externref) (result externref)
    (block $yielded (result externref (ref $stack))
      local.get $x global.get $saved ref.as_non_null
      ref.null $stack global.set $saved
      resume $stack (on $yield $yielded)
      i32.const 0 global.set 1 return)
    global.set $saved i32.const 1 global.set 1)
  (func (export "reject") (type $body) (param $x externref) (result externref)
    (block $yielded (result externref (ref $stack))
      local.get $x global.get $saved ref.as_non_null
      ref.null $stack global.set $saved
      resume_throw $stack $reject (on $yield $yielded)
      i32.const 0 global.set 1 return)
    global.set $saved i32.const 1 global.set 1))"#;

fn engine(collector: Collector) -> Engine {
    let mut config = crate::runtime_config();
    config.compiler_inlining(wasmtime::Inlining::Yes).collector(collector).consume_fuel(false).epoch_interruption(false);
    Engine::new(&config).unwrap()
}
fn adapter(engine: &Engine, store: &mut Store<()>) -> (Module, Instance) {
    let bytes = wat::parse_str(ADAPTER).unwrap();
    let mut builder = wasmtime::CodeBuilder::new(engine);
    assert!(Module::validate(engine, &bytes).is_err(), "ordinary compilation must reject continuations");
    assert_eq!(engine.get_compiler_inlining(), wasmtime::Inlining::Yes);
    builder.wasm_binary(&bytes, None).unwrap();
    // SAFETY: the original adapter returns from its gate immediately before suspend.
    unsafe { builder.ferroscript_owned_continuations(); }
    let module = builder.compile_module().unwrap();
    let boundary = Func::wrap(&mut *store, |mut caller: wasmtime::Caller<'_, ()>| {
        OwnedContinuation::check_current_suspend_boundary(&mut caller)
    });
    let instance = Instance::new(store, &module, &[boundary.into()]).unwrap();
    (module, instance)
}
fn invoke(store: &mut impl wasmtime::AsContextMut<Data = ()>, handle: &OwnedContinuation, instance: Instance, name: &str, value: Val) -> Val {
    let f = instance.get_func(&mut *store, name).unwrap();
    let mut result = [Val::null_extern_ref()];
    handle.call(store, &f, &[value], &mut result).unwrap();
    result[0]
}

#[test]
fn owned_continuations_preserve_values_and_collect_between_turns() {
    for collector in [Collector::Copying, Collector::MarkCompact, Collector::Generational] {
        let engine = engine(collector);
        let mut store = Store::new(&engine, ());
        assert_eq!(OwnedContinuation::usage(&mut store).allocated_stacks, 0);
        let (_module, instance) = adapter(&engine, &mut store);
        let handle = OwnedContinuation::new(&mut store, instance, 1, &[]).unwrap();
        let mut scope = RootScope::new(&mut store);
        for i in 0..64 { ExternRef::new(&mut scope, i).unwrap(); }
        let x = ExternRef::new(&mut scope, String::from("kept on guest stack")).unwrap();
        let mut result = [Val::null_extern_ref()];
        let start = instance.get_func(&mut scope, "start").unwrap();
        handle.call(&mut scope, &start, &[Val::ExternRef(Some(x))], &mut result).unwrap();
        assert_eq!(OwnedContinuation::usage(&mut scope).allocated_stacks, 1);
        drop(scope);
        store.gc(None).unwrap();
        // A second suspension returns its first resumption value.
        let x = ExternRef::new(&mut store, String::from("second")).unwrap();
        let y = invoke(&mut store, &handle, instance, "resume", Val::ExternRef(Some(x)));
        assert_eq!(y.unwrap_externref().unwrap().data(&store).unwrap().unwrap().downcast_ref::<String>().unwrap(), "second");
        store.gc(None).unwrap();
        let x = ExternRef::new(&mut store, String::from("done")).unwrap();
        let y = invoke(&mut store, &handle, instance, "resume", Val::ExternRef(Some(x)));
        assert_eq!(y.unwrap_externref().unwrap().data(&store).unwrap().unwrap().downcast_ref::<String>().unwrap(), "kept on guest stack");
        assert_eq!(OwnedContinuation::usage(&mut store).allocated_stacks, 0);
        invoke(&mut store, &handle, instance, "start", Val::null_extern_ref());
        let x = ExternRef::new(&mut store, String::from("rejected")).unwrap();
        let y = invoke(&mut store, &handle, instance, "reject", Val::ExternRef(Some(x)));
        assert_eq!(y.unwrap_externref().unwrap().data(&store).unwrap().unwrap().downcast_ref::<String>().unwrap(), "rejected");
        assert_eq!(OwnedContinuation::usage(&mut store).descriptor_slots, 1);
    }
}

#[test]
fn owned_continuations_bounds_cancel_stale_and_teardown() {
    let engine = engine(Collector::Copying);
    let mut store = Store::new(&engine, ());
    let bytes = wat::parse_str(ADAPTER).unwrap();
    let mut builder = wasmtime::CodeBuilder::new(&engine);
    builder.wasm_binary(&bytes, None).unwrap();
    // SAFETY: the original adapter returns from its gate immediately before suspend.
    unsafe { builder.ferroscript_owned_continuations(); }
    let module = builder.compile_module().unwrap();
    let boundary = Func::wrap(&mut store, |mut c: wasmtime::Caller<'_, ()>| OwnedContinuation::check_current_suspend_boundary(&mut c));
    let mut handles = Vec::new();
    let mut instances = Vec::new();
    for _ in 0..32 {
        let i = Instance::new(&mut store, &module, &[boundary.into()]).unwrap();
        let h = OwnedContinuation::new(&mut store, i, 1, &[]).unwrap();
        invoke(&mut store, &h, i, "start", Val::null_extern_ref());
        instances.push(i); handles.push(h);
    }
    let usage = OwnedContinuation::usage(&mut store);
    assert_eq!(usage.allocated_stacks, 32);
    assert_eq!(usage.reserved_stack_bytes, 64 << 20);
    let extra = Instance::new(&mut store, &module, &[boundary.into()]).unwrap();
    assert!(OwnedContinuation::new(&mut store, extra, 1, &[]).is_err());
    assert_eq!(OwnedContinuation::usage(&mut store), usage);
    drop(handles.pop());
    store.gc(None).unwrap();
    assert_eq!(OwnedContinuation::usage(&mut store).allocated_stacks, 31);
    let h = OwnedContinuation::new(&mut store, instances[31], 1, &[]).unwrap();
    invoke(&mut store, &h, instances[31], "start", Val::null_extern_ref());
    assert_eq!(OwnedContinuation::usage(&mut store).descriptor_slots, 32);
    h.cancel(&mut store).unwrap();
    let resume = instances[31].get_func(&mut store, "resume").unwrap();
    let mut results = [Val::null_extern_ref()];
    assert!(h.call(&mut store, &resume, &[Val::null_extern_ref()], &mut results).is_err(), "cancelled affine reference must trap");
    for _ in 0..80 {
        invoke(&mut store, &h, instances[31], "start", Val::null_extern_ref());
        h.cancel(&mut store).unwrap();
    }
    assert_eq!(OwnedContinuation::usage(&mut store).descriptor_slots, 32);
    let mut other = Store::new(&engine, ());
    assert!(h.cancel(&mut other).is_err());
    assert!(h.call(&mut other, &resume, &[Val::null_extern_ref()], &mut results).is_err());
    let foreign = Func::wrap(&mut other, || {});
    assert!(h.call(&mut store, &foreign, &[Val::null_extern_ref()], &mut results).is_err(), "foreign Func is a clean error, not a Store-index panic");
    // Outstanding handles may outlive the Store; they contain code metadata,
    // never a Store pointer, GC root index or a borrowed stack.
    drop(store);
    drop(handles);
    drop(h);
}

fn compile_private(engine: &Engine, source: &str) -> Module {
    let bytes = wat::parse_str(source).unwrap();
    let mut builder = wasmtime::CodeBuilder::new(engine);
    // SAFETY: fixed private template; each suspension follows the boundary gate.
    unsafe { builder.wasm_binary(&bytes, None).unwrap().ferroscript_owned_continuations(); }
    assert!(builder.compile_module_serialized().is_err());
    let module = builder.compile_module().unwrap();
    assert!(module.serialize().is_err());
    assert_eq!(engine.get_compiler_inlining(), wasmtime::Inlining::Yes);
    assert!(!engine.get_wasm_features().stack_switching());
    module
}

#[test]
fn owned_continuations_abandonment_releases_gc_roots() {
    use std::sync::{Arc, atomic::{AtomicUsize, Ordering}};
    struct Counted(Arc<AtomicUsize>);
    impl Drop for Counted { fn drop(&mut self) { self.0.fetch_add(1, Ordering::SeqCst); } }
    let count = Arc::new(AtomicUsize::new(0));
    let engine = engine(Collector::Copying);
    let mut store = Store::new(&engine, ());
    let (_module, i) = adapter(&engine, &mut store);
    let handle = OwnedContinuation::new(&mut store, i, 1, &[]).unwrap();
    {
        let mut scope = RootScope::new(&mut store);
        let x = ExternRef::new(&mut scope, Counted(count.clone())).unwrap();
        let start = i.get_func(&mut scope, "start").unwrap();
        handle.call(&mut scope, &start, &[Val::ExternRef(Some(x))], &mut [Val::null_extern_ref()]).unwrap();
    }
    store.gc(None).unwrap();
    assert_eq!(count.load(Ordering::SeqCst), 0);
    drop(handle);
    store.gc(None).unwrap();
    assert_eq!(count.load(Ordering::SeqCst), 1);
    assert_eq!(OwnedContinuation::usage(&mut store).allocated_stacks, 0);
    let handle = OwnedContinuation::new(&mut store, i, 1, &[]).unwrap();
    {
        let mut scope = RootScope::new(&mut store);
        let x = ExternRef::new(&mut scope, Counted(count.clone())).unwrap();
        let start = i.get_func(&mut scope, "start").unwrap();
        handle.call(&mut scope, &start, &[Val::ExternRef(Some(x))], &mut [Val::null_extern_ref()]).unwrap();
    }
    // No resume or explicit cancellation: teardown must still destroy roots.
    drop(store);
    assert_eq!(count.load(Ordering::SeqCst), 2);
    drop(handle);
}

#[test]
fn owned_continuations_reject_host_reentry_and_survive_traps() {
    let engine = engine(Collector::Copying);
    let module = compile_private(&engine, ADAPTER);
    let mut store = Store::new(&engine, true);
    let boundary = Func::wrap(&mut store, |mut caller: wasmtime::Caller<'_, bool>| -> wasmtime::Result<()> {
        if *caller.data() {
            *caller.data_mut() = false;
            let entry = caller.get_export("owned_entry").unwrap().into_func().unwrap();
            entry.call(&mut caller, &[Val::null_extern_ref()], &mut [Val::null_extern_ref()])?;
        }
        OwnedContinuation::check_current_suspend_boundary(&mut caller)
    });
    let i = Instance::new(&mut store, &module, &[boundary.into()]).unwrap();
    let h = OwnedContinuation::new(&mut store, i, 1, &[]).unwrap();
    let start = i.get_func(&mut store, "start").unwrap();
    let mut result = [Val::null_extern_ref()];
    let error = h.call(&mut store, &start, &[Val::null_extern_ref()], &mut result).unwrap_err();
    assert!(format!("{error:#}").contains("no owned continuation"));
    assert_eq!(OwnedContinuation::usage(&mut store).allocated_stacks, 0);
    h.call(&mut store, &start, &[Val::null_extern_ref()], &mut result).unwrap();
    assert_eq!(OwnedContinuation::usage(&mut store).allocated_stacks, 1);
    // A trap while resuming one activation must not destroy another.
    let bad_source = ADAPTER.replace("suspend $yield drop local.get $x", "suspend $yield drop unreachable");
    let bad = compile_private(&engine, &bad_source);
    let b = Instance::new(&mut store, &bad, &[boundary.into()]).unwrap();
    let bh = OwnedContinuation::new(&mut store, b, 1, &[]).unwrap();
    let bs = b.get_func(&mut store, "start").unwrap();
    let br = b.get_func(&mut store, "resume").unwrap();
    bh.call(&mut store, &bs, &[Val::null_extern_ref()], &mut result).unwrap();
    bh.call(&mut store, &br, &[Val::null_extern_ref()], &mut result).unwrap();
    assert!(bh.call(&mut store, &br, &[Val::null_extern_ref()], &mut result).is_err());
    assert_eq!(OwnedContinuation::usage(&mut store).allocated_stacks, 1);
    let resume = i.get_func(&mut store, "resume").unwrap();
    h.call(&mut store, &resume, &[Val::null_extern_ref()], &mut result).unwrap();
    h.call(&mut store, &resume, &[Val::null_extern_ref()], &mut result).unwrap();
    assert_eq!(OwnedContinuation::usage(&mut store).allocated_stacks, 0);
}

#[test]
fn owned_continuations_nested_activations_are_independent() {
    struct Data {
        inner: Option<(OwnedContinuation, Instance)>, entered: bool,
        resuming: bool, enter_on_resume: bool,
    }
    let engine = engine(Collector::Copying);
    let module = compile_private(&engine, ADAPTER);
    for enter_on_resume in [false, true] {
        let mut store = Store::new(&engine, Data { inner: None, entered: false, resuming: false, enter_on_resume });
        let boundary = Func::wrap(&mut store, |mut caller: wasmtime::Caller<'_, Data>| -> wasmtime::Result<()> {
            let data = caller.data();
            if !data.entered && (!data.enter_on_resume || data.resuming) {
                caller.data_mut().entered = true;
                let (h, i) = caller.data_mut().inner.take().unwrap();
                let start = i.get_func(&mut caller, "start").unwrap();
                h.call(&mut caller, &start, &[Val::null_extern_ref()], &mut [Val::null_extern_ref()])?;
                caller.data_mut().inner = Some((h, i));
            }
            OwnedContinuation::check_current_suspend_boundary(&mut caller)
        });
        let a = Instance::new(&mut store, &module, &[boundary.into()]).unwrap();
        let b = Instance::new(&mut store, &module, &[boundary.into()]).unwrap();
        let ah = OwnedContinuation::new(&mut store, a, 1, &[]).unwrap();
        let bh = OwnedContinuation::new(&mut store, b, 1, &[]).unwrap();
        store.data_mut().inner = Some((bh, b));
        let start = a.get_func(&mut store, "start").unwrap();
        ah.call(&mut store, &start, &[Val::null_extern_ref()], &mut [Val::null_extern_ref()]).unwrap();
        if enter_on_resume {
            store.data_mut().resuming = true;
            let resume = a.get_func(&mut store, "resume").unwrap();
            ah.call(&mut store, &resume, &[Val::null_extern_ref()], &mut [Val::null_extern_ref()]).unwrap();
        }
        assert_eq!(OwnedContinuation::usage(&mut store).allocated_stacks, 2);
        store.gc(None).unwrap();
        let (bh, _) = store.data_mut().inner.take().unwrap();
        for (h, i) in [(&ah, a), (&bh, b)] {
            let resume = i.get_func(&mut store, "resume").unwrap();
            while i.get_global(&mut store, "pending").unwrap().get(&mut store).unwrap_i32() != 0 {
                h.call(&mut store, &resume, &[Val::null_extern_ref()], &mut [Val::null_extern_ref()]).unwrap();
            }
        }
        assert_eq!(OwnedContinuation::usage(&mut store).allocated_stacks, 0);
    }
}

fn control_source() -> String {
    let begin = ADAPTER.find("(block $caught").unwrap();
    let end = ADAPTER.find("(elem declare").unwrap();
    let mut source = format!("{}local.get $x i32.const 0 call_indirect (type $body))\n{}", &ADAPTER[..begin], &ADAPTER[end..]);
    source = source.replace("(global $saved", "(table (export \"target\") 1 1 funcref)\n(global $saved");
    source.pop();
    source.push_str("(func (export \"suspend\") (type $body) (param $x externref) (result externref) local.get $x call $boundary suspend $yield))");
    source
}
const AUTHOR: &str = r#"(module
  (type $cell (struct (field i32)))
  (import "private" "suspend" (func $suspend (param externref) (result externref)))
  (import "private" "reject" (tag $reject (param externref)))
  (import "host" "tick" (func $tick))
  (func (export "work") (param $x externref) (result externref) (local $cell (ref $cell))
    i32.const 73 struct.new $cell local.set $cell
    (block $caught (result externref)
      (try_table (result externref) (catch $reject $caught)
        call $tick local.get $x call $suspend
        call $tick call $suspend drop call $tick
        local.get $cell struct.get $cell 0 i32.const 73 i32.ne if unreachable end
        local.get $x))))"#;

#[test]
fn owned_continuations_admit_only_author_frames() {
    let engine = engine(Collector::Copying);
    let control = compile_private(&engine, &control_source());
    let bytes = wat::parse_str(AUTHOR).unwrap();
    let mut author_builder = wasmtime::CodeBuilder::new(&engine);
    author_builder.wasm_binary(&bytes, None).unwrap().ferroscript_author_gc(true).ferroscript_code_limit(256 << 10, 1 << 20);
    let author = author_builder.compile_module().unwrap();
    let mut store = Store::new(&engine, ());
    let boundary = Func::wrap(&mut store, |mut c: wasmtime::Caller<'_, ()>| OwnedContinuation::check_current_suspend_boundary(&mut c));
    let control_i = Instance::new(&mut store, &control, &[boundary.into()]).unwrap();
    let tick = Func::wrap(&mut store, || {});
    let suspend = control_i.get_func(&mut store, "suspend").unwrap();
    let reject = control_i.get_tag(&mut store, "reject_tag").unwrap();
    let author_i = Instance::new(&mut store, &author, &[suspend.into(), reject.into(), tick.into()]).unwrap();
    let target = author_i.get_func(&mut store, "work").unwrap();
    control_i.get_table(&mut store, "target").unwrap().set(&mut store, 0, wasmtime::Ref::Func(Some(target))).unwrap();
    let h = OwnedContinuation::new(&mut store, control_i, 1, &[]).unwrap();
    let start = control_i.get_func(&mut store, "start").unwrap();
    let mut result = [Val::null_extern_ref()];
    let error = h.call(&mut store, &start, &[Val::null_extern_ref()], &mut result).unwrap_err();
    assert!(format!("{error:#}").contains("unadmitted Wasm frame"));
    drop(h);
    let h = OwnedContinuation::new(&mut store, control_i, 1, &[author]).unwrap();
    invoke(&mut store, &h, control_i, "start", Val::null_extern_ref());
    assert_eq!(wasmtime::ferroscript::instances_on_stack(&store, &[control_i, author_i]), vec![true, true]);
    store.gc(None).unwrap();
    invoke(&mut store, &h, control_i, "resume", Val::null_extern_ref());
    store.gc(None).unwrap();
    invoke(&mut store, &h, control_i, "resume", Val::null_extern_ref());
    assert_eq!(wasmtime::ferroscript::instances_on_stack(&store, &[control_i, author_i]), vec![false, false]);
}

#[test]
fn owned_continuations_tierup_installs_and_live_direct_call_scopes() {
    use crate::units::{self, Variant, testing};
    fn turn(store: &mut impl wasmtime::AsContextMut<Data = crate::host::Host>, text: &str) {
        let unit = crate::dynamic::compile_script_unit(store, text).unwrap();
        let module = units::quick_module(testing::engine(), &unit.wasm).unwrap();
        let entry = crate::dynamic::link_script_unit(store, &unit, &module).unwrap();
        entry.call(store, &[], &mut [Val::null_any_ref()]).unwrap();
    }
    let options = Default::default();
    let initial = units::on_compiler_thread(|| units::runtime(Variant::Script, options).unwrap().compile(&["0;"], |_, _| {})).unwrap();
    let (mut store, runtime, result) = testing::start(options, &initial.wasm, true);
    assert_eq!(result.unwrap(), 0);
    store.data_mut().embedded.enable_lazy_profiling(true);
    crate::dynamic::enable_background_tier_up_workers(&mut store, 64, 1, true, units::script_module).unwrap();
    let source = "function factory(seed){var captured=seed;return function value(n){return captured+n}}var target=factory(730);function reader(n){return target(n)+1}function after(n){return reader(n)+10}var expected=732;";
    let policy = crate::lazy::LazyOptions { tier_threshold: Some(32), batch_bytes: 1, ..Default::default() };
    let unit = crate::dynamic::compile_lazy_script_unit(&mut store, source, 0, &policy).unwrap();
    let module = units::quick_module(testing::engine(), &unit.unit.wasm).unwrap();
    let entry = crate::dynamic::link_lazy_script_unit(&mut store, &unit, &module).unwrap();
    entry.call(&mut store, &[], &mut [Val::null_any_ref()]).unwrap();
    let bytes = wat::parse_str(control_source()).unwrap();
    let mut builder = wasmtime::CodeBuilder::new(testing::engine());
    // SAFETY: fixed private template; each suspension follows the boundary gate.
    unsafe { builder.wasm_binary(&bytes, None).unwrap().ferroscript_owned_continuations(); }
    let control = builder.compile_module().unwrap();
    let author_bytes = wat::parse_str(AUTHOR).unwrap();
    let mut author_builder = wasmtime::CodeBuilder::new(testing::engine());
    author_builder.wasm_binary(&author_bytes, None).unwrap().ferroscript_author_gc(true).ferroscript_code_limit(256 << 10, 1 << 20);
    let author = author_builder.compile_module().unwrap();
    let boundary = Func::wrap(&mut store, |mut c: wasmtime::Caller<'_, crate::host::Host>| OwnedContinuation::check_current_suspend_boundary(&mut c));
    let control_i = Instance::new(&mut store, &control, &[boundary.into()]).unwrap();
    let tick = Func::wrap(&mut store, |mut c: wasmtime::Caller<'_, crate::host::Host>| {
        turn(&mut c, "if(reader(1)!==expected)throw new Error('reader scope');if(after(1)!==expected+10)throw new Error('published scope');");
    });
    let suspend = control_i.get_func(&mut store, "suspend").unwrap();
    let reject = control_i.get_tag(&mut store, "reject_tag").unwrap();
    let author_i = Instance::new(&mut store, &author, &[suspend.into(), reject.into(), tick.into()]).unwrap();
    let target = author_i.get_func(&mut store, "work").unwrap();
    control_i.get_table(&mut store, "target").unwrap().set(&mut store, 0, wasmtime::Ref::Func(Some(target))).unwrap();
    let handle = OwnedContinuation::new(&mut store, control_i, 1, &[author]).unwrap();
    let global = runtime.get_global(&mut store, "global/global_this").unwrap().get(&mut store).unwrap_anyref().copied().unwrap();
    let ext = ExternRef::convert_any(&mut store, global).unwrap();
    let start = control_i.get_func(&mut store, "start").unwrap();
    let resume = control_i.get_func(&mut store, "resume").unwrap();
    let mut out = [Val::null_extern_ref()];
    handle.call(&mut store, &start, &[Val::ExternRef(Some(ext))], &mut out).unwrap();
    // Same-batch reader/value tier up with the author stack suspended.
    turn(&mut store, "for(var i=0;i<48;i++)reader(i);");
    crate::dynamic::finish_tier_up(&mut store).unwrap();
    assert!(crate::dynamic::take_tier_up_totals(&mut store).installations > 0);
    store.gc(None).unwrap();
    handle.call(&mut store, &resume, &[Val::null_extern_ref()], &mut out).unwrap();
    // after -> reader can now use an already-published scalar entry.
    turn(&mut store, "for(var i=0;i<48;i++)after(i);");
    crate::dynamic::finish_tier_up(&mut store).unwrap();
    assert!(crate::dynamic::take_tier_up_totals(&mut store).installations > 0);
    // Same code identity, new live closure scope after specialization.
    turn(&mut store, "target=factory(900);expected=902;for(var i=0;i<12;i++)after(i);");
    store.gc(None).unwrap();
    handle.call(&mut store, &resume, &[Val::null_extern_ref()], &mut out).unwrap();
    let back = wasmtime::AnyRef::convert_extern(&mut store, out[0].unwrap_externref().copied().unwrap()).unwrap();
    assert!(wasmtime::Rooted::ref_eq(&store, &back, &global).unwrap());
    assert_eq!(OwnedContinuation::usage(&mut store).allocated_stacks, 0);
}

#[test]
fn owned_continuations_private_metadata_and_heap_storage_are_bounded() {
    let engine = engine(Collector::Copying);
    for (source, error) in [
        ("(module (type $f (func)) (type $c (cont $f)) (type (struct (field (ref null $c)))))", "GC aggregates"),
        ("(module (type $f (func)) (type $c (cont $f)) (tag (param (ref null $c))))", "payloads"),
        ("(module (type $f (func)) (type $c (cont $f)) (table 1 1 (ref null $c)))", "tables"),
        ("(module (memory 1))", "memory"),
        ("(module (type $f (func)) (type $c (cont $f)) (func (export \"raw\") (result (ref null $c)) ref.null $c))", "parameters/results"),
    ] {
        let bytes = wat::parse_str(source).unwrap();
        let mut builder = wasmtime::CodeBuilder::new(&engine);
        // SAFETY: fixed private template; each suspension follows the boundary gate.
        unsafe { builder.wasm_binary(&bytes, None).unwrap().ferroscript_owned_continuations(); }
        let err = builder.compile_module().unwrap_err();
        assert!(format!("{err:#}").contains(error), "{err:#}");
    }
    let many = format!("(module {})", "(global i32 (i32.const 0))".repeat(33));
    let bytes = wat::parse_str(many).unwrap();
    let mut builder = wasmtime::CodeBuilder::new(&engine);
    // SAFETY: fixed private template; each suspension follows the boundary gate.
    unsafe { builder.wasm_binary(&bytes, None).unwrap().ferroscript_owned_continuations(); }
    assert!(format!("{:#}", builder.compile_module().unwrap_err()).contains("metadata limit"));
    for kind in ["param", "result"] {
        let wide = format!("(module (type (func ({kind} {}))))", "i32 ".repeat(33));
        let bytes = wat::parse_str(wide).unwrap();
        let mut builder = wasmtime::CodeBuilder::new(&engine);
        // SAFETY: compile-only malformed template, never invoked.
        unsafe { builder.wasm_binary(&bytes, None).unwrap().ferroscript_owned_continuations(); }
        assert!(format!("{:#}", builder.compile_module().unwrap_err()).contains("32 parameters/results"));
    }
    assert!(Module::new(&engine, "(module (type (struct (field i32))))").is_ok(), "ordinary author GC is unchanged");
}

#[test]
fn owned_continuations_fresh_leases_protect_instances_and_reject_ordinary_adapters() {
    let engine = engine(Collector::Copying);
    let mut store = Store::new(&engine, ());
    let ordinary = Module::new(&engine, "(module (func (export \"entry\")))").unwrap();
    let i = Instance::new(&mut store, &ordinary, &[]).unwrap();
    assert!(OwnedContinuation::new(&mut store, i, 0, &[]).is_err());
    assert_eq!(OwnedContinuation::usage(&mut store), Default::default());
    let module = compile_private(&engine, "(module (func (export \"entry\")))");
    let i = Instance::new(&mut store, &module, &[]).unwrap();
    assert!(OwnedContinuation::new(&mut store, i, 999, &[]).is_err());
    assert!(OwnedContinuation::new(&mut store, i, 0, &[ordinary]).is_err(), "runtime modules cannot be admitted as authors");
    let h = OwnedContinuation::new(&mut store, i, 0, &[]).unwrap();
    // No exported Func has escaped and there are no tables/tags/memories.
    // The lease is the only inspected owner preventing instance retirement.
    assert_eq!(unsafe { wasmtime::ferroscript::release_instances(&mut store, &[i], &[]) }.unwrap(), vec![false]);
    drop(h);
    assert_eq!(unsafe { wasmtime::ferroscript::release_instances(&mut store, &[i], &[]) }.unwrap(), vec![true]);
    // Never use i after it has been released.
}

#[test]
fn owned_continuations_stack_byte_budget_is_independent_of_handle_limit() {
    let mut config = crate::runtime_config();
    config.compiler_inlining(wasmtime::Inlining::Yes).consume_fuel(false).epoch_interruption(false).async_stack_size(4 << 20);
    let engine = Engine::new(&config).unwrap();
    let module = compile_private(&engine, ADAPTER);
    let mut store = Store::new(&engine, ());
    let boundary = Func::wrap(&mut store, |mut c: wasmtime::Caller<'_, ()>| OwnedContinuation::check_current_suspend_boundary(&mut c));
    let mut handles = Vec::new();
    for n in 0..17 {
        let i = Instance::new(&mut store, &module, &[boundary.into()]).unwrap();
        let h = OwnedContinuation::new(&mut store, i, 1, &[]).unwrap();
        let start = i.get_func(&mut store, "start").unwrap();
        let result = h.call(&mut store, &start, &[Val::null_extern_ref()], &mut [Val::null_extern_ref()]);
        if n < 16 { result.unwrap(); }
        else { assert!(format!("{:#}", result.unwrap_err()).contains("stack budget")); }
        handles.push(h);
    }
    let usage = OwnedContinuation::usage(&mut store);
    assert_eq!(usage.active_handles, 17);
    assert_eq!(usage.allocated_stacks, 16);
    assert_eq!(usage.reserved_stack_bytes, 64 << 20);
    assert_eq!(usage.descriptor_slots, 16);
    for h in &handles { h.cancel(&mut store).unwrap(); }
    assert_eq!(OwnedContinuation::usage(&mut store).allocated_stacks, 0);
}

#[test]
fn owned_continuations_host_panics_release_the_guest_stack() {
    let engine = engine(Collector::Copying);
    let module = compile_private(&engine, ADAPTER);
    let mut store = Store::new(&engine, ());
    let boundary = Func::wrap(&mut store, || -> () { panic!("owned bridge panic probe"); });
    let i = Instance::new(&mut store, &module, &[boundary.into()]).unwrap();
    let h = OwnedContinuation::new(&mut store, i, 1, &[]).unwrap();
    let start = i.get_func(&mut store, "start").unwrap();
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        h.call(&mut store, &start, &[Val::null_extern_ref()], &mut [Val::null_extern_ref()])
    }));
    assert!(outcome.is_err());
    assert_eq!(OwnedContinuation::usage(&mut store).allocated_stacks, 0);
    drop(h);
    store.gc(None).unwrap();
    assert_eq!(OwnedContinuation::usage(&mut store).active_handles, 0);
}

#[test]
fn owned_continuations_gc_reclaims_abandoned_numeric_stacks() {
    let engine = engine(Collector::Copying);
    let module = compile_private(&engine, r#"(module
        (type $f (func (param i32) (result i32))) (type $c (cont $f))
        (import "host" "boundary" (func $boundary))
        (tag $yield (param i32) (result i32))
        (global $saved (mut (ref null $c)) (ref.null $c))
        (func $entry (type $f) (param $x i32) (result i32)
            local.get $x call $boundary suspend $yield)
        (elem declare func $entry)
        (func (export "start") (type $f) (param $x i32) (result i32)
            (block $pending (result i32 (ref $c))
                local.get $x ref.func $entry cont.new $c
                resume $c (on $yield $pending) return)
            global.set $saved))"#);
    let mut store = Store::new(&engine, ());
    let boundary = Func::wrap(&mut store, |mut c: wasmtime::Caller<'_, ()>| OwnedContinuation::check_current_suspend_boundary(&mut c));
    let i = Instance::new(&mut store, &module, &[boundary.into()]).unwrap();
    let h = OwnedContinuation::new(&mut store, i, 1, &[]).unwrap();
    invoke(&mut store, &h, i, "start", Val::I32(73));
    drop(h);
    let before = OwnedContinuation::usage(&store);
    assert_eq!(before.active_handles, 0);
    assert_eq!(before.allocated_stacks, 1, "usage is a read-only physical census");
    store.gc(None).unwrap();
    assert_eq!(OwnedContinuation::usage(&store).allocated_stacks, 0);
}

#[test]
fn owned_continuations_resume_author_loaded_through_esm() {
    use crate::units::{testing, Variant};
    let options = crate::JavascriptOptions::default();
    let unit = testing::units(Variant::Script, options, &["__es.module_set_referrer('');"]).remove(0);
    let (mut store, _runtime, result) = testing::start(options, &unit, true);
    assert_eq!(result.unwrap(), 0);
    let bytes: std::sync::Arc<[u8]> = wat::parse_str(r#"(module
      (type $yield (func (param externref) (result externref)))
      (type $cell (struct (field i32)))
      (table (export "callbacks") 1 funcref)
      (global $steps (export "steps") (mut i32) (i32.const 0))
      (func (export "work") (param $x externref) (result externref) (local $cookie i64) (local $cell (ref null $cell))
        i32.const 73 struct.new $cell local.set $cell
        i64.const 123456789 local.set $cookie
        local.get $x i32.const 0 call_indirect (type $yield) drop
        global.get $steps i32.const 1 i32.add global.set $steps
        local.get $x i32.const 0 call_indirect (type $yield) drop
        global.get $steps i32.const 1 i32.add global.set $steps
        local.get $cookie i64.const 123456789 i64.ne if unreachable end
        local.get $cell struct.get $cell 0 i32.const 73 i32.ne if unreachable end local.get $x))"#).unwrap().into();
    store.data_mut().module_loader = Some(Box::new(move |_, _, specifier, _| {
        if specifier.ends_with("author.wasm") {
            crate::embedding::ModuleAnswer::Wasm { key: "owned-esm-author".into(), url: "https://example.test/author.wasm".into(), bytes: bytes.clone() }
        } else {
            crate::embedding::ModuleAnswer::Ready { key: "owned-esm-root".into(), url: "https://example.test/root.js".into(), source: "import {work} from './author.wasm'; globalThis.esmWork=work;".into() }
        }
    }));
    assert!(matches!(crate::embedding::import_module(&mut store, _runtime, "https://example.test/root.js").unwrap(), crate::embedding::ModuleEntry::Evaluated));
    // The normal ESM loader owns the wrapper. Obtain its underlying Core
    // export only for the private service probe; no JSPI facade is simulated.
    let functions: Vec<_> = store.data().embedded.web_assembly().unwrap().functions.values().filter_map(std::sync::Weak::upgrade).collect();
    assert_eq!(functions.len(), 1);
    let target = functions[0].func;
    let author_i = target.ferroscript_defining_instance(&mut store).unwrap();
    let author = author_i.module(&store).clone();
    let ordinary_inlining = testing::engine().get_compiler_inlining();
    let bytes = wat::parse_str(control_source()).unwrap();
    let mut builder = wasmtime::CodeBuilder::new(testing::engine());
    // SAFETY: original fixed template, with its returned gate before suspend.
    unsafe { builder.wasm_binary(&bytes, None).unwrap().ferroscript_owned_continuations(); }
    let control = builder.compile_module().unwrap();
    assert_eq!(testing::engine().get_compiler_inlining(), ordinary_inlining);
    let boundary = Func::wrap(&mut store, |mut c: wasmtime::Caller<'_, crate::host::Host>| OwnedContinuation::check_current_suspend_boundary(&mut c));
    let control_i = Instance::new(&mut store, &control, &[boundary.into()]).unwrap();
    let suspend = control_i.get_func(&mut store, "suspend").unwrap();
    author_i.get_table(&mut store, "callbacks").unwrap().set(&mut store, 0, wasmtime::Ref::Func(Some(suspend))).unwrap();
    control_i.get_table(&mut store, "target").unwrap().set(&mut store, 0, wasmtime::Ref::Func(Some(target))).unwrap();
    let activation = OwnedContinuation::new(&mut store, control_i, 1, &[author]).unwrap();
    for (name, expected) in [("start", 0), ("resume", 1), ("resume", 2)] {
        let call = control_i.get_func(&mut store, name).unwrap();
        activation.call(&mut store, &call, &[Val::null_extern_ref()], &mut [Val::null_extern_ref()]).unwrap();
        store.gc(None).unwrap();
        assert_eq!(author_i.get_global(&mut store, "steps").unwrap().get(&mut store).unwrap_i32(), expected);
    }
    assert_eq!(OwnedContinuation::usage(&store).allocated_stacks, 0);
}

#[test]
fn owned_continuations_code_limit_cannot_be_raised_after_opt_in() {
    let engine = engine(Collector::Copying);
    let source = format!(r#"(module (func (export "entry") (param i64 i64) (result i64) local.get 0 {}))"#, "local.get 1 i64.div_s ".repeat(20_000));
    let bytes = wat::parse_str(source).unwrap();
    assert!(bytes.len() < 64 << 10, "within the private input limit");
    let mut builder = wasmtime::CodeBuilder::new(&engine);
    // SAFETY: compiled only, never invoked; it contains no suspensions.
    unsafe { builder.wasm_binary(&bytes, None).unwrap().ferroscript_owned_continuations(); }
    builder.ferroscript_code_limit(usize::MAX, usize::MAX);
    let error = builder.compile_module().err().expect("private native code ceiling");
    assert!(format!("{error:#}").contains("too large"), "{error:#}");
}

#[test]
fn owned_continuations_private_provenance_is_weak_and_bounded() {
    let engine = engine(Collector::Copying);
    let source = r#"(module (func (export "entry")))"#;
    let mut modules = Vec::new();
    for _ in 0..128 { modules.push(compile_private(&engine, source)); }
    let bytes = wat::parse_str(source).unwrap();
    let mut builder = wasmtime::CodeBuilder::new(&engine);
    // SAFETY: compile-only template with no continuations or suspensions.
    unsafe { builder.wasm_binary(&bytes, None).unwrap().ferroscript_owned_continuations(); }
    assert!(format!("{:#}", builder.compile_module().unwrap_err()).contains("adapter limit"));
    drop(modules.pop());
    let replacement = compile_private(&engine, source);
    drop(modules);
    drop(replacement);
    // Dead weak entries must recycle, not consume a lifetime compilation quota.
    for _ in 0..160 { drop(compile_private(&engine, source)); }
}

#[test]
fn owned_continuations_lazy_gc_table_preserves_vendor_contref_roundtrips() {
    let mut config = crate::runtime_config();
    config.wasm_stack_switching(true).compiler_inlining(wasmtime::Inlining::No)
        .consume_fuel(false).epoch_interruption(false);
    let engine = Engine::new(&config).unwrap();
    let module = Module::new(&engine, r#"(module
      (type $f (func)) (type $c (cont $f))
      (type $box (struct (field (ref null $c))))
      (func $entry (export "entry")) (elem declare func $entry)
      (func (export "null") (result i32)
        ref.null $c struct.new $box struct.get $box 0 ref.is_null)
      (func (export "live") (result i32)
        ref.func $entry cont.new $c struct.new $box struct.get $box 0 ref.is_null))"#).unwrap();
    let mut store = Store::new(&engine, ());
    let instance = Instance::new(&mut store, &module, &[]).unwrap();
    let null = instance.get_typed_func::<(), i32>(&mut store, "null").unwrap();
    let live = instance.get_typed_func::<(), i32>(&mut store, "live").unwrap();
    assert_eq!(null.call(&mut store, ()).unwrap(), 1);
    assert_eq!(live.call(&mut store, ()).unwrap(), 0);
    store.gc(None).unwrap();
    assert_eq!(null.call(&mut store, ()).unwrap(), 1);
    assert_eq!(live.call(&mut store, ()).unwrap(), 0);
}


#[test]
fn promising_export_and_suspending_import_cross_esm_edges() {
    use crate::units::{testing, Variant};
    use std::sync::Arc;
    let options = crate::JavascriptOptions::default();
    let unit = testing::units(Variant::Script, options, &["__es.module_set_referrer('');"]).remove(0);
    let (mut store, runtime, result) = testing::start(options, &unit, true);
    assert_eq!(result.unwrap(), 0);
    let bytes: Arc<[u8]> = wat::parse_str(r#"(module
        (import "./callback.js" "wait" (func $wait (result i32)))
        (func (export "work") (result i32)
            call $wait i32.const 1 i32.add)
    )"#).unwrap().into();
    store.data_mut().module_loader = Some(Box::new(move |_, _, specifier, _| {
        if specifier.ends_with("author.wasm") {
            crate::embedding::ModuleAnswer::Wasm {
                key: "jspi-author".into(),
                url: "https://example.test/author.wasm".into(),
                bytes: bytes.clone(),
            }
        } else {
            let source = if specifier.ends_with("callback.js") {
                "export const wait = new WebAssembly.Suspending(() => Promise.resolve(41));"
            } else {
                "import {work} from './author.wasm'; WebAssembly.promising(work)().then(x => print('esm '+x));"
            };
            crate::embedding::ModuleAnswer::Ready {
                key: specifier.into(),
                url: format!("https://example.test/{}", specifier.rsplit('/').next().unwrap()),
                source: source.into(),
            }
        }
    }));
    assert!(matches!(crate::embedding::import_module(&mut store, runtime, "https://example.test/root.js").unwrap(),
        crate::embedding::ModuleEntry::Evaluated));
    let drain = runtime.get_func(&mut store, "func/fs_promise_drain").unwrap();
    drain.call(&mut store, &[], &mut []).unwrap();
    assert_eq!(store.data().stdout, b"esm 42\n");
}

#[test]
fn parked_snapshot_restores_traced_values_across_collectors() {
    use wasmtime::{ArrayRefPre, ArrayType, FieldType, Mutability, ValType};
    for collector in [Collector::Copying, Collector::MarkCompact, Collector::Generational] {
        let engine = engine(collector);
        let mut store = Store::new(&engine, ());
        let (_, instance) = adapter(&engine, &mut store);
        let handle = OwnedContinuation::new(&mut store, instance, 1, &[]).unwrap();
        let array = ArrayType::new(&engine, FieldType::new(Mutability::Var, ValType::ANYREF.into()));
        let snapshot_type = ArrayRefPre::new(&mut store, array);
        let snapshot = {
            let mut scope = RootScope::new(&mut store);
            // Put garbage before the reference so compaction can move it.
            for _ in 0..64 {
                ExternRef::new(&mut scope, ()).unwrap();
            }
            let held = ExternRef::new(&mut scope, String::from("parked")).unwrap();
            invoke(&mut scope, &handle, instance, "start", Val::ExternRef(Some(held)));
            // SAFETY: keep the snapshot opaque and use it only to restore this lease.
            let snapshot = unsafe { handle.park_roots(&mut scope, &snapshot_type) }.unwrap();
            snapshot.to_owned_rooted(&mut scope).unwrap()
        };
        store.gc(None).unwrap();
        store.gc(None).unwrap();
        let snapshot = snapshot.to_rooted(&mut store);
        // SAFETY: same private snapshot, only restored once.
        unsafe { handle.restore_roots(&mut store, snapshot) }.unwrap();
        invoke(&mut store, &handle, instance, "resume", Val::null_extern_ref());
        let result = invoke(&mut store, &handle, instance, "resume", Val::null_extern_ref());
        assert_eq!(result.unwrap_externref().unwrap().data(&store).unwrap().unwrap()
            .downcast_ref::<String>().unwrap(), "parked");
        assert_eq!(OwnedContinuation::usage(&store).allocated_stacks, 0);
    }
}

#[test]
fn promising_namespace_shell_publishes_names_without_native_facade() {
    use crate::units::{self, testing, Variant};

    let options = crate::JavascriptOptions::default();
    let initial = testing::units(Variant::Script, options, &["0;"]).remove(0);
    for exhausted_name_budget in [false, true] {
        let (mut store, runtime, started) = testing::start(options, &initial, true);
        assert_eq!(started.unwrap(), 0);
        assert!(store.data().embedded.web_assembly().is_none());
        if exhausted_name_budget {
            let count = runtime.get_global(&mut store, "global/fs_runtime_name_count").unwrap();
            count.set(&mut store, Val::I32(32_768)).unwrap();
        }
        let run = |store: &mut Store<crate::host::Host>, source: &str| {
            let unit = crate::dynamic::compile_script_unit(store, source).unwrap();
            let module = units::quick_module(testing::engine(), &unit.wasm).unwrap();
            let entry = crate::dynamic::link_script_unit(store, &unit, &module).unwrap();
            entry.call(store, &[], &mut [Val::null_any_ref()]).unwrap();
        };
        // This unit contains none of the three names. Enumerating own keys
        // must see them without loading the native facade in the usual case.
        run(&mut store, "
            globalThis.shell = WebAssembly;
            globalThis.ext = Object.getOwnPropertyNames(shell).filter(
                key => key.startsWith('Suspend') || key.startsWith('promis'));
            print(ext.join(','));
        ");
        assert_eq!(store.data().stdout, b"Suspending,promising,SuspendError\n");
        assert_eq!(store.data().embedded.web_assembly().is_some(), exhausted_name_budget);
        run(&mut store, "
            delete shell[ext[0]];
            shell[ext[1]] = 6;
            print([shell[ext[2]].name, Object.hasOwn(shell, ext[0]),
                shell[ext[1]], shell === WebAssembly].join(' '));
        ");
        assert_eq!(store.data().stdout, b"Suspending,promising,SuspendError\nSuspendError false 6 true\n");
        assert_eq!(OwnedContinuation::usage(&store).allocated_stacks, 0);
    }
}
