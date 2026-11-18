//! Original lower-layer memory probe; this does not expose a JSPI facade.
use anyhow::{Result, ensure};
use wasmtime::{Engine, Store, CodeBuilder, Instance, Func, Val, OwnedContinuation};
const WAT: &str = r#"(module
 (type $f (func (param i32) (result i32))) (type $c (cont $f))
 (import "h" "check" (func $check))
 (tag $yield (param i32) (result i32))
 (global $saved (mut (ref null $c)) (ref.null $c))
 (func $entry (export "entry") (type $f) (param $x i32) (result i32)
  i32.const DEPTH local.get $x call $deep)
 (func $deep (param $depth i32) (param $x i32) (result i32)
  local.get $depth
  if (result i32)
   local.get $depth i32.const 1 i32.sub local.get $x call $deep i32.const 1 i32.add
  else
   local.get $x call $check suspend $yield
  end)
 (elem declare func $entry)
 (func (export "start") (type $f) (param $x i32) (result i32)
  (block $pending (result i32 (ref $c))
   local.get $x ref.func $entry cont.new $c resume $c (on $yield $pending) return)
  global.set $saved))"#;
fn memory() -> Result<(u64,u64)> {
    let status=std::fs::read_to_string("/proc/self/status")?;
    let anon=status.lines().find_map(|line| line.strip_prefix("RssAnon:")?.split_whitespace().next()?.parse().ok()).unwrap();
    let rollup=std::fs::read_to_string("/proc/self/smaps_rollup")?;
    let precise=rollup.lines().find_map(|line| line.strip_prefix("Anonymous:")?.split_whitespace().next()?.parse().ok()).unwrap();
    Ok((anon,precise))
}
fn error(e:wasmtime::Error)->anyhow::Error {anyhow::anyhow!("{e:#}")}
fn main() -> Result<()> {
    let n:usize=std::env::args().nth(1).unwrap_or_else(||"32".into()).parse()?;
    ensure!(n<=32,"N must be 0..=32");
    let depth:usize=std::env::args().nth(2).unwrap_or_else(||"0".into()).parse()?;
    ensure!(depth<=384,"depth must be 0..=384 (boundary trace is bounded)");
    let process=memory()?;
    let mut config=ferroscript::runtime_config();
    config.consume_fuel(false).epoch_interruption(false);
    let engine=Engine::new(&config).map_err(error)?;
    ensure!(engine.get_compiler_inlining()==wasmtime::Inlining::Yes,"ordinary inlining");
    let ordinary=memory()?;
    let bytes=wat::parse_str(WAT.replace("DEPTH",&depth.to_string()))?;
    let mut builder=CodeBuilder::new(&engine);
    // SAFETY: fixed private template; each suspension follows the boundary gate.
    unsafe { builder.wasm_binary(&bytes,None).map_err(error)?.ferroscript_owned_continuations(); }
    let module=builder.compile_module().map_err(error)?;
    let compiled=memory()?;
    let mut store=Store::new(&engine,());
    let check=Func::wrap(&mut store,|mut c:wasmtime::Caller<'_,()>|OwnedContinuation::check_current_suspend_boundary(&mut c));
    // Fixed wrapper pool in every cohort; measure stacks separately from it.
    let mut instances=Vec::new();
    for _ in 0..32 {instances.push(Instance::new(&mut store,&module,&[check.into()]).map_err(error)?);}
    let mut handles=Vec::with_capacity(32);
    let before=memory()?;
    for &i in &instances[..n] {
        let h=OwnedContinuation::new(&mut store,i,1,&[]).map_err(error)?;
        let start=i.get_func(&mut store,"start").unwrap();
        let mut result=[Val::I32(0)];
        h.call(&mut store,&start,&[Val::I32(73)],&mut result).map_err(error)?;
        ensure!(result[0].unwrap_i32()==73,"yielded value");
        handles.push(h);
    }
    let pending=memory()?;
    let usage=OwnedContinuation::usage(&mut store);
    for h in &handles {h.cancel(&mut store).map_err(error)?;}
    drop(handles);
    store.gc(None).map_err(error)?;
    let cancelled=memory()?;
    ensure!(OwnedContinuation::usage(&mut store).allocated_stacks==0,"cancelled mappings");
    drop(store);
    let teardown=memory()?;
    println!("{}",serde_json::json!({"pid":std::process::id(),"n":n,"depth":depth,
        "process_rss_anon_kib":process.0,"ordinary_engine_rss_anon_kib":ordinary.0,"private_compiled_rss_anon_kib":compiled.0,"before_rss_anon_kib":before.0,"before_smaps_anon_kib":before.1,
        "pending_rss_anon_kib":pending.0,"pending_smaps_anon_kib":pending.1,"cancelled_rss_anon_kib":cancelled.0,"cancelled_smaps_anon_kib":cancelled.1,
        "teardown_rss_anon_kib":teardown.0,"teardown_smaps_anon_kib":teardown.1,"reserved_stack_bytes":usage.reserved_stack_bytes,"descriptor_slots":usage.descriptor_slots}));
    Ok(())
}
