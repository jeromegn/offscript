//! Reproducible primitive Wasmtime boundary floor; no Ferroscript JS protocol.
//! N=0 subtracts startup/warmup when counting process instructions with perf.
use std::time::Instant;
use wasmtime::Result;
use wasmtime::{AsContextMut, Caller, Engine, Func, Instance, Module, Store};
fn main() -> Result<()> {
    let mode = std::env::args().nth(1).unwrap_or("nested".into());
    let n: i32 = std::env::args()
        .nth(2)
        .unwrap_or("2000000".into())
        .parse()
        .map_err(wasmtime::Error::msg)?;
    let engine = Engine::new(&ferroscript::runtime_config())?;
    let mut store = Store::new(&engine, ());
    let add = Module::new(
        &engine,
        "(module (func (export \"add\") (param i32 i32) (result i32) local.get 0 local.get 1 i32.add))",
    )?;
    let add = Instance::new(&mut store, &add, &[])?
        .get_typed_func::<(i32, i32), i32>(&mut store, "add")?;
    let entry = if mode == "pad" {
        let adapter = Module::new(
            &engine,
            r#"(module
          (import "r" "add" (func $add (param i32 i32) (result i32)))
          (import "r" "consume" (func $consume (result i32)))
          (tag $private (export "trap"))
          (func (export "adapt") (param i32 i32) (result i32)
            block $caught
              try_table (result i32) (catch $private $caught)
                local.get 0 local.get 1 call $add
              end
              return
            end
            call $consume))"#,
        )?;
        let consume = Func::wrap(&mut store, |mut c: Caller<'_, ()>| {
            c.as_context_mut()
                .ferroscript_take_language_trap()
                .unwrap_or(0) as i32
        });
        let instance = Instance::new(
            &mut store,
            &adapter,
            &[(*add.func()).into(), consume.into()],
        )?;
        // SAFETY: empty non-ref catch immediately consumes the private trap.
        unsafe {
            instance
                .get_tag(&mut store, "trap")
                .unwrap()
                .ferroscript_trap_boundary(&store)?;
        }
        instance.get_func(&mut store, "adapt").unwrap()
    } else if mode == "direct" {
        *add.func()
    } else if mode == "nested" {
        let add = add.clone();
        Func::wrap(&mut store, move |mut c: Caller<'_, ()>, a: i32, b: i32| {
            add.call(&mut c, (a, b))
        })
    } else {
        Func::wrap(&mut store, |a: i32, b: i32| a.wrapping_add(b))
    };
    let loop_module = Module::new(
        &engine,
        r#"(module
      (import "r" "f" (func $f (param i32 i32) (result i32)))
      (func (export "loop") (param $n i32) (result i32) (local $i i32) (local $s i32)
        block $done loop $again
          local.get $i local.get $n i32.ge_s br_if $done
          local.get $s local.get $i i32.const 1023 i32.and i32.const 1 call $f i32.add local.set $s
          local.get $i i32.const 1 i32.add local.set $i br $again
        end end local.get $s))"#,
    )?;
    let run = Instance::new(&mut store, &loop_module, &[entry.into()])?
        .get_typed_func::<i32, i32>(&mut store, "loop")?;
    run.call(&mut store, 10000)?;
    let start = Instant::now();
    let sum = if mode == "typed" {
        let mut sum = 0i32;
        for i in 0..n {
            sum = sum.wrapping_add(add.call(&mut store, (i & 1023, 1))?);
        }
        sum
    } else {
        run.call(&mut store, n)?
    };
    println!("{mode} n={n} ns={} sum={sum}", start.elapsed().as_nanos());
    Ok(())
}
