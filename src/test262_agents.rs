//! Test262's `$262.agent` (docs/atomics.md, INTERPRETING.md): every agent is
//! a thread with its own store, the Test262 runtime and a unit compiled from
//! the agent prelude plus its source. Agents share only the cluster's
//! shared memory and this module's mailboxes and report queue.
//!
//! The executor binds one native, `__fs_test262_agent(op, value, number)`,
//! which the bootstrap (main agent) and `PRELUDE` (other agents) wrap:
//! 0 start(source), 1 broadcast(sab, number), 2 getReport(), 3 sleep(ms),
//! 4 monotonicNow(), 5 receive the broadcast ([sab, number] or undefined),
//! 6 report(string), 9 set [[CanBlock]] (the runner's CanBlockIsFalse).
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use tarnik_ast::{Nullable, Signature, WasmType as T, WatFunction, WatInstruction as W, WatModule};
use wasmtime::{AnyRef, Caller, Engine, Linker, Rooted};

use crate::host::Host;
use crate::shared_memory::{Block, Cluster};

/// What an agent script runs with: `$262.agent` and the broadcast step,
/// which `EPILOGUE` takes once the script has registered its callback.
const PRELUDE: &str = r#"var $262 = (function (agent) {
  var callback;
  globalThis.__fs_test262_agent_main = function () {
    if (typeof callback !== "function") return;
    var message = agent(5);
    if (message !== undefined) callback(message[0], message[1]);
  };
  return { agent: {
    receiveBroadcast: function (f) { callback = f; },
    report: function (value) { agent(6, String(value)); },
    leaving: function () {},
    sleep: function (ms) { agent(3, ms); },
    monotonicNow: function () { return agent(4); }
  } };
})(__fs_test262_agent);
"#;
const EPILOGUE: &str = "__fs_test262_agent_main();\n__fsDrain();\n";

/// A broadcast in flight: the block and the number (an Int32 or a BigInt).
#[derive(Clone)]
struct Message {
    block: Arc<Block>,
    /// 0 a Number, 1 a BigInt (`bits`), 2 undefined.
    kind: i32,
    bits: i64,
    number: f64,
}

#[derive(Default)]
struct Mailbox {
    message: Mutex<Option<Message>>,
    signal: Condvar,
}

/// The agents of one Test262 case.
pub(crate) struct Hub {
    cluster: Arc<Cluster>,
    mailboxes: Mutex<Vec<Arc<Mailbox>>>,
    reports: Mutex<VecDeque<String>>,
    started: Instant,
    threads: Mutex<Vec<std::thread::JoinHandle<()>>>,
    closed: AtomicBool,
}

/// A store's place among the agents: the main agent has no mailbox.
pub(crate) struct Role {
    hub: Arc<Hub>,
    mailbox: Option<Arc<Mailbox>>,
    received: Option<Message>,
}

impl Hub {
    fn close(&self) {
        self.closed.store(true, SeqCst);
        for mailbox in self.mailboxes.lock().unwrap_or_else(|e| e.into_inner()).iter() {
            let _guard = mailbox.message.lock().unwrap_or_else(|e| e.into_inner());
            mailbox.signal.notify_all();
        }
        self.cluster.close();
    }
}

/// The main agent's hub, created with the store's cluster on first use.
fn hub(caller: &mut Caller<'_, Host>) -> Result<Arc<Hub>> {
    if let Some(role) = &caller.data().agent {
        return Ok(role.hub.clone());
    }
    let cluster = crate::shared_memory::cluster(caller)?;
    let hub = Arc::new(Hub {
        cluster,
        mailboxes: Mutex::new(Vec::new()),
        reports: Mutex::new(VecDeque::new()),
        started: Instant::now(),
        threads: Mutex::new(Vec::new()),
        closed: AtomicBool::new(false),
    });
    caller.data_mut().agent = Some(Role {
        hub: hub.clone(),
        mailbox: None,
        received: None,
    });
    Ok(hub)
}

fn text(caller: &mut Caller<'_, Host>, at: i32, length: i32) -> Result<String> {
    let memory = caller.get_export("memory").and_then(|e| e.into_memory()).context("guest memory")?;
    let start = usize::try_from(at)?;
    let bytes = memory
        .data(&*caller)
        .get(start..start + usize::try_from(length)? * 2)
        .context("out-of-bounds agent text")?;
    let units: Vec<u16> = bytes.chunks_exact(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]])).collect();
    Ok(String::from_utf16_lossy(&units))
}

/// `$262.agent.start`: returns once the agent's code is about to run.
fn start(caller: &mut Caller<'_, Host>, source: String) -> Result<()> {
    let hub = hub(caller)?;
    let mailbox = Arc::new(Mailbox::default());
    hub.mailboxes.lock().unwrap_or_else(|e| e.into_inner()).push(mailbox.clone());
    let engine = caller.engine().clone();
    let (sender, receiver) = std::sync::mpsc::channel();
    let agent_hub = hub.clone();
    let thread = crate::host::guest_thread_builder()
        .name("test262-agent".into())
        .spawn(move || {
            if let Err(error) = run(&engine, agent_hub, mailbox, &source, &sender) {
                let _ = sender.send(Err(error));
            }
        })?;
    hub.threads.lock().unwrap_or_else(|e| e.into_inner()).push(thread);
    receiver.recv().context("agent thread ended before it started")?
}

/// An agent's thread: compile, instantiate, signal, run.
fn run(
    engine: &Engine,
    hub: Arc<Hub>,
    mailbox: Arc<Mailbox>,
    source: &str,
    started: &std::sync::mpsc::Sender<Result<()>>,
) -> Result<()> {
    let (unit, id, runtime_wasm) = compile(source)?;
    let convert = |error: wasmtime::Error| anyhow::anyhow!("{error:#}");
    let runtime_module = runtime_module(engine, &id, runtime_wasm)?;
    // Keep the artifact's deferred-body descriptors alive until the runtime
    // has taken its own reference during instantiation.
    let module = wasmtime::Module::new(engine, &unit.wasm).map_err(convert)?;
    let mut host = Host::default();
    host.shared.cluster = Some(hub.cluster.clone());
    host.agent = Some(Role {
        hub,
        mailbox: Some(mailbox),
        received: None,
    });
    let mut store = wasmtime::Store::new(engine, host);
    let linker = crate::host::linker(engine).map_err(convert)?;
    let (runtime_instance, instance) =
        crate::units::instantiate(&mut store, &linker, &runtime_module, &module).map_err(convert)?;
    crate::shared_memory::enable(&mut store, &runtime_instance)?;
    // Workers can compile deferred bodies too. Without their own compiler
    // callback a first lazy call ends the worker before it can send reports.
    crate::dynamic::enable(
        &mut store,
        runtime_instance,
        crate::units::Variant::Test262,
        crate::conformance::compile_options(),
    )?;
    let entry = instance
        .get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run")
        .map_err(convert)?;
    let _ = started.send(Ok(()));
    // An agent's own failure only ends it; the main agent sees missing reports.
    let _ = entry.call(&mut store, ());
    Ok(())
}

type Compiled = (crate::Artifact, String, Arc<Vec<u8>>);
type Job = (String, std::sync::mpsc::Sender<Result<Compiled>>);

/// Compile an agent's unit on a process-wide compiler thread, which has the
/// compiler's stack and keeps the Test262 runtime between agents; returns
/// the unit, the runtime's id and the runtime's Wasm.
fn compile(source: &str) -> Result<Compiled> {
    use std::sync::{OnceLock, mpsc};
    static JOBS: OnceLock<Mutex<mpsc::Sender<Job>>> = OnceLock::new();
    let jobs = JOBS.get_or_init(|| {
        let (sender, receiver) = mpsc::channel::<Job>();
        std::thread::Builder::new()
            .name("test262-agent-compiler".into())
            .stack_size(16 * 1024 * 1024)
            .spawn(move || {
                let mut wasm: Option<Arc<Vec<u8>>> = None;
                for (source, reply) in receiver {
                    let result = (|| {
                        let options = crate::conformance::compile_options();
                        let runtime = crate::units::runtime(crate::units::Variant::Test262, options)?;
                        let unit = runtime.compile(&[PRELUDE, &source, EPILOGUE], |_, _| {})?;
                        let shared = wasm.get_or_insert_with(|| Arc::new(runtime.wasm.clone())).clone();
                        Ok((unit, runtime.manifest.id.clone(), shared))
                    })();
                    let _ = reply.send(result);
                }
            })
            .expect("agent compiler thread");
        Mutex::new(sender)
    });
    let (reply, result) = mpsc::channel();
    jobs.lock()
        .map_err(|_| anyhow::anyhow!("agent compiler poisoned"))?
        .send((source.to_string(), reply))
        .map_err(|_| anyhow::anyhow!("agent compiler stopped"))?;
    result.recv().map_err(|_| anyhow::anyhow!("agent compiler stopped"))?
}

/// The Test262 runtime compiled for `engine`, kept for the case's agents.
fn runtime_module(engine: &Engine, id: &str, wasm: Arc<Vec<u8>>) -> Result<wasmtime::Module> {
    static MODULE: Mutex<Option<(Engine, String, wasmtime::Module)>> = Mutex::new(None);
    let mut cached = MODULE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((cached_engine, cached_id, module)) = &*cached {
        if Engine::same(cached_engine, engine) && cached_id == id {
            return Ok(module.clone());
        }
    }
    let options = crate::conformance::compile_options();
    let module = crate::units::runtime_module(engine, crate::units::Variant::Test262, options, id, || Ok((*wasm).clone()))?;
    *cached = Some((engine.clone(), id.to_string(), module.clone()));
    Ok(module)
}

fn broadcast(caller: &mut Caller<'_, Host>, message: Message) -> Result<()> {
    let hub = hub(caller)?;
    let mailboxes = hub.mailboxes.lock().unwrap_or_else(|e| e.into_inner()).clone();
    for mailbox in &mailboxes {
        *mailbox.message.lock().unwrap_or_else(|e| e.into_inner()) = Some(message.clone());
        mailbox.signal.notify_all();
    }
    // Blocks until every agent has retrieved the message.
    for mailbox in &mailboxes {
        let mut slot = mailbox.message.lock().unwrap_or_else(|e| e.into_inner());
        while slot.is_some() && !hub.closed.load(SeqCst) {
            slot = mailbox.signal.wait(slot).unwrap_or_else(|e| e.into_inner());
        }
    }
    Ok(())
}

/// An agent waits for the broadcast; `None` once the case has ended.
fn receive(caller: &mut Caller<'_, Host>) -> Result<Option<Rooted<AnyRef>>> {
    let role = caller.data().agent.as_ref().context("not an agent")?;
    let (hub, mailbox) = (role.hub.clone(), role.mailbox.clone().context("the main agent receives nothing")?);
    let message = {
        let mut slot = mailbox.message.lock().unwrap_or_else(|e| e.into_inner());
        while slot.is_none() && !hub.closed.load(SeqCst) {
            slot = mailbox.signal.wait(slot).unwrap_or_else(|e| e.into_inner());
        }
        let message = slot.take();
        mailbox.signal.notify_all();
        message
    };
    let Some(message) = message else { return Ok(None) };
    let block = message.block.clone();
    caller.data_mut().agent.as_mut().context("not an agent")?.received = Some(message);
    crate::shared_memory::handle(caller, block)
}

fn wasm<T>(result: Result<T>) -> wasmtime::Result<T> {
    result.map_err(|error| wasmtime::format_err!("{error:#}"))
}

/// The executor's host side of `__fs_test262_agent`.
pub(crate) fn link(linker: &mut Linker<Host>) -> wasmtime::Result<()> {
    const MODULE: &str = "ferroscript:test262";
    linker.func_wrap(MODULE, "agent_text", |mut caller: Caller<'_, Host>, op: i32, at: i32, length: i32| -> wasmtime::Result<i32> {
        wasm((|| {
            let value = text(&mut caller, at, length)?;
            if op == 0 {
                start(&mut caller, value).map(|()| 0)
            } else {
                hub(&mut caller)?.reports.lock().unwrap_or_else(|e| e.into_inner()).push_back(value);
                Ok(0)
            }
        })())
    })?;
    linker.func_wrap(
        MODULE,
        "agent_broadcast",
        |mut caller: Caller<'_, Host>, handle: Option<Rooted<AnyRef>>, kind: i32, bits: i64, number: f64| -> wasmtime::Result<()> {
            wasm((|| {
                let block = crate::shared_memory::block(&mut caller, handle)?;
                broadcast(&mut caller, Message { block, kind, bits, number })
            })())
        },
    )?;
    linker.func_wrap(MODULE, "agent_report_length", |mut caller: Caller<'_, Host>| -> wasmtime::Result<i32> {
        wasm((|| {
            let hub = hub(&mut caller)?;
            let reports = hub.reports.lock().unwrap_or_else(|e| e.into_inner());
            Ok(reports.front().map_or(-1, |report| report.encode_utf16().count() as i32))
        })())
    })?;
    linker.func_wrap(MODULE, "agent_take_report", |mut caller: Caller<'_, Host>, at: i32| -> wasmtime::Result<()> {
        wasm((|| {
            let hub = hub(&mut caller)?;
            let report = hub.reports.lock().unwrap_or_else(|e| e.into_inner()).pop_front().context("no report")?;
            let bytes: Vec<u8> = report.encode_utf16().flat_map(u16::to_le_bytes).collect();
            let memory = caller.get_export("memory").and_then(|e| e.into_memory()).context("guest memory")?;
            memory.write(&mut caller, usize::try_from(at)?, &bytes).map_err(|error| anyhow::anyhow!("{error}"))
        })())
    })?;
    linker.func_wrap(MODULE, "agent_sleep", |_caller: Caller<'_, Host>, ms: f64| {
        if ms > 0.0 && ms.is_finite() {
            std::thread::sleep(Duration::from_secs_f64(ms.min(60_000.0) / 1000.0));
        }
    })?;
    linker.func_wrap(MODULE, "agent_now", |mut caller: Caller<'_, Host>| -> wasmtime::Result<f64> {
        wasm((|| Ok(hub(&mut caller)?.started.elapsed().as_secs_f64() * 1000.0))())
    })?;
    linker.func_wrap(MODULE, "agent_receive", |mut caller: Caller<'_, Host>| -> wasmtime::Result<Option<Rooted<AnyRef>>> {
        wasm(receive(&mut caller))
    })?;
    linker.func_wrap(MODULE, "agent_received_kind", |caller: Caller<'_, Host>| -> i32 {
        caller.data().agent.as_ref().and_then(|role| role.received.as_ref()).map_or(2, |message| message.kind)
    })?;
    linker.func_wrap(MODULE, "agent_received_bits", |caller: Caller<'_, Host>| -> i64 {
        caller.data().agent.as_ref().and_then(|role| role.received.as_ref()).map_or(0, |message| message.bits)
    })?;
    linker.func_wrap(MODULE, "agent_received_number", |caller: Caller<'_, Host>| -> f64 {
        caller.data().agent.as_ref().and_then(|role| role.received.as_ref()).map_or(0.0, |message| message.number)
    })?;
    linker.func_wrap(MODULE, "agent_can_block", |mut caller: Caller<'_, Host>, flag: i32| {
        crate::embedding::set_shared_memory_can_block(&mut caller, flag != 0);
    })?;
    Ok(())
}

/// After a case: end its agents. Blocked ones wake and stop; one stuck in a
/// loop cannot be interrupted (docs/atomics.md) and is left to the process.
pub(crate) fn finish(store: &mut wasmtime::Store<Host>) {
    let Some(role) = store.data_mut().agent.take() else { return };
    role.hub.close();
    let threads = std::mem::take(&mut *role.hub.threads.lock().unwrap_or_else(|e| e.into_inner()));
    let deadline = Instant::now() + Duration::from_secs(2);
    for thread in threads {
        while !thread.is_finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(1));
        }
        if thread.is_finished() {
            let _ = thread.join();
        }
    }
}

fn import(module: &mut WatModule, name: &str, params: Vec<T>, result: Option<T>) {
    module.add_import(
        "ferroscript:test262",
        name,
        T::Func {
            name: Some(format!("$fs_test262_{name}").into()),
            signature: Box::new(Signature {
                params: params.into_iter().map(|ty| (None, ty)).collect(),
                result,
            }),
        },
    );
}

/// Bind `__fs_test262_agent` in the executor's runtime (src/conformance.rs).
pub(crate) fn instrument(module: &mut WatModule) -> Result<()> {
    import(module, "agent_text", vec![T::I32, T::I32, T::I32], Some(T::I32));
    import(module, "agent_broadcast", vec![T::Anyref, T::I32, T::I64, T::F64], None);
    import(module, "agent_report_length", vec![], Some(T::I32));
    import(module, "agent_take_report", vec![T::I32], None);
    import(module, "agent_sleep", vec![T::F64], None);
    import(module, "agent_now", vec![], Some(T::F64));
    import(module, "agent_receive", vec![], Some(T::Anyref));
    import(module, "agent_received_kind", vec![], Some(T::I32));
    import(module, "agent_received_bits", vec![], Some(T::I64));
    import(module, "agent_received_number", vec![], Some(T::F64));
    import(module, "agent_can_block", vec![T::I32], None);
    let (name, _) = module.add_data("__fs_test262_agent".encode_utf16().flat_map(u16::to_le_bytes).collect());
    let (error, _) = module.add_data("TypeError".encode_utf16().flat_map(u16::to_le_bytes).collect());
    let message = "SharedArrayBuffer expected";
    let (text, _) = module.add_data(message.encode_utf16().flat_map(u16::to_le_bytes).collect());
    let not_shared = format!(
        "i32.const {error} i32.const {text} i32.const {} call $new_static_string call $convert_static_string_to_string call $create_error throw $JSException",
        message.len()
    );
    // Reserve `$length` UTF-16 units of scratch memory at `$at`.
    let reserve = "global.get $free_memory_offset local.set $at
        local.get $at local.get $length i32.const 1 i32.shl i32.add i32.const 65535 i32.add i32.const 16 i32.shr_u
        memory.size i32.sub local.tee $pages i32.const 0 i32.gt_s
        if local.get $pages memory.grow i32.const -1 i32.eq if unreachable end end";
    let body = format!(
        "local.get $arguments i32.const 0 call $get_arguments_element call $ToNumber struct.get $Number $value
         i32.trunc_sat_f64_s local.set $op
         local.get $arguments i32.const 1 call $get_arguments_element local.set $value
         local.get $arguments i32.const 2 call $get_arguments_element local.set $number
         local.get $op i32.eqz local.get $op i32.const 6 i32.eq i32.or
         if
           local.get $value call $ToString local.set $value
           local.get $value ref.test (ref $StaticString)
           if (result i32) local.get $value ref.cast (ref $StaticString) struct.get $StaticString $length
           else local.get $value ref.cast (ref $String) struct.get $String $length end
           local.set $length
           {reserve}
           local.get $value ref.test (ref $StaticString)
           if
             local.get $at local.get $value ref.cast (ref $StaticString) struct.get $StaticString $offset
             local.get $length i32.const 1 i32.shl memory.copy
           else
             local.get $value ref.cast (ref $String) local.get $at call $fs_string_store_utf16
           end
           local.get $op local.get $at local.get $length call $fs_test262_agent_text drop
           ref.null any return
         end
         local.get $op i32.const 1 i32.eq
         if
           local.get $value call $fs_is_shared_buffer i32.eqz if {not_shared} end
           i32.const 2 local.set $kind
           local.get $number ref.test (ref $BigInt)
           if local.get $number call $fs_dataview_bigint_bits local.set $bits i32.const 1 local.set $kind end
           local.get $number ref.test (ref $Number)
           if local.get $number ref.cast (ref $Number) struct.get $Number $value local.set $float i32.const 0 local.set $kind end
           local.get $value ref.cast (ref $Object) struct.get $Object $value
           ref.cast (ref $SharedArrayBufferRecord) struct.get $SharedArrayBufferRecord $handle
           local.get $kind local.get $bits local.get $float call $fs_test262_agent_broadcast
           ref.null any return
         end
         local.get $op i32.const 2 i32.eq
         if
           call $fs_test262_agent_report_length local.tee $length i32.const 0 i32.lt_s
           if i32.const 2 ref.i31 return end
           {reserve}
           local.get $at call $fs_test262_agent_take_report
           local.get $at local.get $length call $fs_memory_utf16_string return
         end
         local.get $op i32.const 3 i32.eq
         if local.get $value call $ToNumber struct.get $Number $value call $fs_test262_agent_sleep ref.null any return end
         local.get $op i32.const 4 i32.eq
         if call $fs_test262_agent_now call $new_number return end
         local.get $op i32.const 9 i32.eq
         if local.get $value call $ToNumber struct.get $Number $value i32.trunc_sat_f64_s call $fs_test262_agent_can_block ref.null any return end
         local.get $op i32.const 5 i32.eq
         if
           call $fs_test262_agent_receive local.tee $value ref.is_null if ref.null any return end
           local.get $value global.get $global_sharedarraybuffer_prototype call $fs_shared_wrap local.set $value
           ref.null any local.set $number
           call $fs_test262_agent_received_kind local.tee $kind i32.eqz
           if call $fs_test262_agent_received_number call $new_number local.set $number end
           local.get $kind i32.const 1 i32.eq
           if call $fs_test262_agent_received_bits i32.const 1 call $fs_bigint_from_64_bits local.set $number end
           i32.const 2 call $create_array local.tee $pair struct.get $Array $array local.tee $elements
           i32.const 0 local.get $value array.set $AnyrefArray
           local.get $elements i32.const 1 local.get $number array.set $AnyrefArray
           local.get $pair return
         end
         ref.null any"
    );
    let mut native = WatFunction::new("fs_test262_agent");
    native.add_param("$scope", &T::Ref("$Scope".into(), Nullable::False));
    native.add_param("$this", &T::Anyref);
    native.add_param("$arguments", &T::Ref("$JSArgs".into(), Nullable::False));
    native.add_param("$meta", &T::Anyref);
    native.add_result(T::Anyref);
    for (local, ty) in [
        ("$op", T::I32),
        ("$value", T::Anyref),
        ("$number", T::Anyref),
        ("$length", T::I32),
        ("$at", T::I32),
        ("$pages", T::I32),
        ("$kind", T::I32),
        ("$bits", T::I64),
        ("$float", T::F64),
        ("$pair", T::Ref("$Array".into(), Nullable::True)),
        ("$elements", T::Ref("$AnyrefArray".into(), Nullable::True)),
    ] {
        native.add_local_exact(local, ty);
    }
    native.add_instruction(W::Identifier(crate::allocator::flat_body(&body)));
    module.add_function(native);
    let scope = || T::Ref("$Scope".into(), Nullable::False);
    let mut install = WatFunction::new("fs_test262_agent_install");
    install.add_instructions(vec![
        W::global_get("$global_scope"),
        W::ref_cast(scope()),
        W::i32_const(name as i32),
        W::global_get("$global_scope"),
        W::ref_cast(scope()),
        W::ref_func("$fs_test262_agent"),
        W::ref_null_any(),
        W::call("$new_function"),
        W::i32_const(1),
        W::call("$declare_variable"),
    ]);
    module.add_function(install);
    module
        .get_function_mut("install_globals")
        .context("global initializer")?
        .add_instruction(W::call("$fs_test262_agent_install"));
    Ok(())
}
