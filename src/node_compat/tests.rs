//! Milestones 1 and 2 of the opt-in Node.js layer (`JavascriptOptions::node_compat`).
//!
//! Every test that runs JavaScript shares the process's one compiled runtime
//! per configuration (`units::testing::linked`): an empty classic unit is
//! compiled once per configuration and instantiated in a fresh Store per
//! test, and ES modules are answered by an in-memory loader that records the
//! specifiers the host was asked for. Scripts check themselves with `check`
//! and print `PASS` lines; a failed check throws, so the entry reports it.
use crate::embedding::{ModuleAnswer, ModuleEntry, ModuleKind};
use crate::units::{self, Variant, testing};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

fn node() -> crate::JavascriptOptions {
    crate::JavascriptOptions { node_compat: true, ..Default::default() }
}

/// An empty classic unit for `options`' runtime, compiled once per process
/// and configuration (a unit links only against its own runtime).
fn empty_unit(options: crate::JavascriptOptions) -> &'static [u8] {
    static UNITS: OnceLock<Mutex<HashMap<u64, &'static OnceLock<Vec<u8>>>>> = OnceLock::new();
    let slot: &'static OnceLock<Vec<u8>> = *UNITS
        .get_or_init(Default::default)
        .lock()
        .unwrap()
        .entry(units::option_bits(options))
        .or_insert_with(|| Box::leak(Box::new(OnceLock::new())));
    slot.get_or_init(|| testing::units(Variant::Script, options, &[""]).remove(0))
}

/// Assertion helpers every test module source starts with.
const CHECK: &str = r#"
const __fails = [];
globalThis.check = function check(name, ok, detail) {
  if (ok !== true) __fails.push(name + (detail === undefined ? '' : ' => ' + JSON.stringify(detail)));
};
globalThis.same = function same(name, actual, expected) {
  const a = typeof actual === 'bigint' ? actual + 'n' : JSON.stringify(actual);
  const e = typeof expected === 'bigint' ? expected + 'n' : JSON.stringify(expected);
  if (a !== e) __fails.push(name + ': ' + a + ' !== ' + e);
};
globalThis.finish = function finish(label) {
  if (__fails.length) throw new Error(label + ' failed:\n  ' + __fails.join('\n  '));
  console.log('PASS ' + label);
};
"#;

/// A Store with the runtime for `options`, an in-memory module graph and a
/// record of every specifier the host's loader was asked for.
struct Page {
    store: wasmtime::Store<crate::host::Host>,
    runtime: wasmtime::Instance,
    requests: Arc<Mutex<Vec<String>>>,
}

impl Page {
    fn new(
        options: crate::JavascriptOptions,
        modules: &[(&str, &str)],
        configure: impl FnOnce(&mut crate::host::Host),
    ) -> Self {
        let (mut store, runtime, result) = testing::start(options, empty_unit(options), true);
        assert_eq!(result.expect("empty unit"), 0);
        // As the CLI: timers wait in the host's shared-memory wait queue.
        crate::embedding::enable_shared_memory(&mut store, runtime).expect("timers");
        configure(store.data_mut());
        let sources: HashMap<String, String> = std::iter::once(("check.js".to_owned(), CHECK.to_owned()))
            .chain(modules.iter().map(|(name, source)| ((*name).to_owned(), (*source).to_owned())))
            .collect();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let log = requests.clone();
        store.data_mut().module_loader = Some(Box::new(move |_, _: &str, specifier: &str, _: ModuleKind| {
            log.lock().unwrap().push(specifier.to_owned());
            let name = specifier.trim_start_matches("./");
            match sources.get(name) {
                Some(source) => ModuleAnswer::Ready {
                    key: format!("file:///app/{name}"),
                    url: format!("file:///app/{name}"),
                    source: source.clone(),
                },
                None => ModuleAnswer::Failed(format!("Cannot find module {specifier}")),
            }
        }));
        Self { store, runtime, requests }
    }

    fn import(&mut self, specifier: &str) -> ModuleEntry {
        crate::embedding::import_module(&mut self.store, self.runtime, specifier).expect("import_module")
    }

    /// Import `./main.js` and run the event loop until it settles; the
    /// entry's outcome (Err with the error text) and the output.
    fn run(&mut self) -> Result<String, String> {
        let outcome = match self.import("./main.js") {
            ModuleEntry::Evaluated => Ok(()),
            ModuleEntry::Threw(error) => Err(error),
            ModuleEntry::Pending => {
                let settled = crate::embedding::settled_module_entries(&mut self.store, self.runtime).unwrap();
                match settled.into_iter().next() {
                    Some((_, outcome)) => outcome,
                    None => Err("entry still pending".into()),
                }
            }
        };
        outcome.map(|()| self.output()).map_err(|error| format!("{error}\noutput: {}", self.output()))
    }

    fn output(&self) -> String {
        String::from_utf8_lossy(&self.store.data().stdout).into_owned()
    }

    fn requests(&self) -> Vec<String> {
        self.requests.lock().unwrap().clone()
    }

    /// Run a classic script in this Store, with its microtask checkpoint
    /// (timers and immediates included).
    fn script(&mut self, source: &str) -> Result<(), String> {
        let source = format!("{source}\n__fsDrain();");
        let unit = crate::embedding::compile_script_unit(&mut self.store, &source).map_err(|e| format!("{e:#}"))?;
        let module = wasmtime::Module::new(testing::engine(), &unit.wasm).map_err(|e| format!("{e:#}"))?;
        let entry = crate::embedding::link_script_unit(&mut self.store, &unit, &module).map_err(|e| format!("{e:#}"))?;
        entry
            .call(&mut self.store, &[], &mut [wasmtime::Val::AnyRef(None)])
            .map_err(|e| format!("{e:#}\noutput: {}", self.output()))
    }
}

/// Run `main` (an ES module; `check`, `same` and `finish` are global) with
/// `modules` on the runtime for `options`; panics unless it prints
/// `PASS <label>`. Returns the page, for its output and loader requests.
#[track_caller]
fn pass_on(
    options: crate::JavascriptOptions,
    label: &str,
    main: &str,
    modules: &[(&str, &str)],
    configure: impl FnOnce(&mut crate::host::Host),
) -> Page {
    let main = format!("import './check.js';\n{main}\nfinish({label:?});");
    let mut all = vec![("main.js", main.as_str())];
    all.extend_from_slice(modules);
    let mut page = Page::new(options, &all, configure);
    let output = page.run().unwrap_or_else(|error| panic!("{label}: {error}"));
    assert!(output.contains(&format!("PASS {label}\n")), "{label}: {output}");
    page
}

#[track_caller]
fn pass(label: &str, main: &str) -> Page {
    pass_on(node(), label, main, &[], |_| {})
}

/// Lines a test compares: without the process warnings Node.js writes to
/// stderr (`(node:PID) ...`), which this host captures with stdout.
fn stdout_lines(output: &str) -> String {
    output
        .lines()
        .filter(|line| !line.starts_with("(node:") && !line.starts_with("(Use `node --trace-"))
        .map(|line| format!("{line}\n"))
        .collect()
}

/// Run a golden module (testdata/NAME.mjs) and compare its output with what
/// Node.js 24.22 printed for it (testdata/NAME.out).
#[track_caller]
fn golden(name: &str, source: &str, expected: &str) {
    let mut page = Page::new(node(), &[("main.js", source)], |_| {});
    let output = page.run().unwrap_or_else(|error| panic!("{name}: {error}"));
    let actual = stdout_lines(&output);
    if actual != expected {
        let first = actual.lines().zip(expected.lines()).position(|(a, e)| a != e);
        panic!(
            "{name}: output differs from Node.js at line {first:?}\n--- actual\n{actual}\n--- expected (Node.js 24)\n{expected}"
        );
    }
}

macro_rules! golden_tests {
    ($($test:ident => $name:literal),* $(,)?) => {$(
        #[test]
        fn $test() {
            golden(
                $name,
                include_str!(concat!("testdata/", $name, ".mjs")),
                include_str!(concat!("testdata/", $name, ".out")),
            );
        }
    )*};
}

// Every Milestone 1 built-in, through both `node:<name>` and `<name>`.
golden_tests! {
    golden_buffer => "buffer",
    golden_events => "events",
    golden_path => "path",
    golden_url => "url",
    golden_querystring => "querystring",
    golden_string_decoder => "string_decoder",
    golden_assert => "assert",
    golden_timers => "timers",
}

// Every Milestone 2 built-in, through both `node:<name>` and `<name>`. The
// fixtures leave out what legitimately differs: compressed bytes of large or
// Brotli inputs (miniz/brotli-rs, not zlib/libbrotli), error stacks (no
// frames here) and uncaught subscriber errors (no `uncaughtException`).
golden_tests! {
    golden_crypto => "crypto",
    golden_zlib => "zlib",
    golden_util => "util",
    golden_async_hooks => "async_hooks",
    golden_diagnostics_channel => "diagnostics_channel",
}

// ---------------------------------------------------------------------------
// Gating and isolation.

/// The default runtime has none of the layer: no globals, and `node:` and
/// bare built-in names are ordinary specifiers the host's loader answers.
#[test]
fn default_runtime_has_no_node_globals_or_builtins() {
    let page = pass_on(crate::JavascriptOptions::default(), "default", r#"
        same('Buffer', typeof Buffer, 'undefined');
        same('process', typeof process, 'undefined');
        same('setImmediate', typeof setImmediate, 'undefined');
        same('clearImmediate', typeof clearImmediate, 'undefined');
        same('global', typeof global, 'undefined');
        for (const name of ['node:path', 'path', 'node:buffer', 'events']) {
          try { await import(name); check('import ' + name, false); }
          catch (error) { check('import ' + name + ' fails', String(error).includes('Cannot find module ' + name), String(error)); }
        }
        const local = await import('./local.js');
        same('local', local.value, 7);
    "#, &[("local.js", "export const value = 7;")], |_| {});
    assert_eq!(page.requests(), ["./main.js", "./check.js", "node:path", "path", "node:buffer", "events", "./local.js"]);
}

/// With the layer, the globals exist, built-ins never reach the host's
/// loader, and every other specifier (a custom scheme, a relative file, an
/// unknown `node:` module) still does.
#[test]
fn node_runtime_globals_and_loader_routing() {
    let page = pass_on(node(), "routing", r#"
        import { Buffer as B1 } from 'node:buffer';
        import { Buffer as B2 } from 'buffer';
        import P1 from 'node:process';
        import P2 from 'process';
        import E1, { EventEmitter as E1named } from 'node:events';
        import E2 from 'events';
        import * as T1 from 'node:timers';
        import * as T2 from 'timers';
        import * as kv from 'blobtree:kv';
        import { local } from './local.js';
        same('Buffer', typeof Buffer, 'function');
        same('process', typeof process, 'object');
        same('setImmediate', typeof setImmediate, 'function');
        same('clearImmediate', typeof clearImmediate, 'function');
        check('global', global === globalThis);
        check('Buffer identity', B1 === B2 && B1 === globalThis.Buffer);
        check('process identity', P1 === P2 && P1 === globalThis.process);
        check('events identity', E1 === E2 && E1named === E1 && E1.EventEmitter === E1);
        check('timers identity', T1.setTimeout === T2.setTimeout && T1.setImmediate === globalThis.setImmediate
          && T1.clearImmediate === globalThis.clearImmediate && T1.default === T2.default);
        same('host modules', [kv.get('a'), local], ['kv:a', 'local']);
        // Dynamic imports resolve the same way, to the same instances.
        const dynamic = await import('node:buffer');
        check('dynamic identity', dynamic.Buffer === Buffer && (await import('path')).default === (await import('node:path')).default);
        try { await import('node:fs'); check('node:fs', false); }
        catch (error) { check('node:fs goes to the host', String(error).includes('Cannot find module node:fs'), String(error)); }
    "#, &[
        ("blobtree:kv", "export function get(key) { return 'kv:' + key; }"),
        ("local.js", "export const local = 'local';"),
    ], |_| {});
    assert_eq!(page.requests(), ["./main.js", "./check.js", "blobtree:kv", "./local.js", "node:fs"]);
}

// ---------------------------------------------------------------------------
// Host hooks: Host::env_vars, Host::cwd and Host::write_stdio.

#[test]
fn host_environment_working_directory_and_stdout() {
    let page = pass_on(node(), "host", r#"
        import path from 'node:path';
        same('FOO', process.env.FOO, 'bar');
        same('UNICODE', process.env.UNICODE, 'héllo🚀');
        check('in', 'FOO' in process.env && !('MISSING' in process.env));
        same('keys', Object.keys(process.env), ['FOO', 'UNICODE']);
        same('missing', process.env.MISSING, undefined);
        process.env.NUM = 42;
        same('coerced', process.env.NUM, '42');
        same('coerced type', typeof process.env.NUM, 'string');
        process.env.UNDEF = undefined;
        same('undefined coerced', process.env.UNDEF, 'undefined');
        check('delete', delete process.env.FOO);
        same('deleted', process.env.FOO, undefined);
        check('deleted in', !('FOO' in process.env));
        same('keys after', Object.keys(process.env), ['UNICODE', 'NUM', 'UNDEF']);
        same('cwd', process.cwd(), '/workspace/app');
        same('resolve', path.resolve('sub/file.txt'), '/workspace/app/sub/file.txt');
        same('resolve up', path.resolve('../x'), '/workspace/x');
        same('relative', path.relative(process.cwd(), '/workspace/other'), '../other');
        same('write', process.stdout.write('hello stdout\n'), true);
        process.stdout.write(Buffer.from('bytes é\n'));
        process.stdout.write(new Uint8Array([0x75, 0x38, 0x0a]));
        process.stdout.write('cb\n', () => console.log('write callback'));
        same('stdout fd', process.stdout.fd, 1);
        same('stderr fd', process.stderr.fd, 2);
    "#, &[], |host| {
        host.node_env = Some(vec![("FOO".into(), "bar".into()), ("UNICODE".into(), "héllo🚀".into())]);
        host.node_cwd = Some("/workspace/app".into());
    });
    let output = page.output();
    for line in ["hello stdout\n", "bytes é\n", "u8\n", "cb\n", "write callback\n"] {
        assert!(output.contains(line), "{line:?} missing from {output}");
    }
    assert!(output.find("hello stdout").unwrap() < output.find("bytes é").unwrap(), "{output}");
}

#[test]
fn default_host_has_empty_environment_and_root_directory() {
    pass("default host", r#"
        import path from 'path';
        same('keys', Object.keys(process.env), []);
        same('cwd', process.cwd(), '/');
        same('resolve', path.resolve('a/b'), '/a/b');
        process.env.SET = 'x';
        same('set', Object.keys(process.env), ['SET']);
    "#);
}

/// Each Store owns its process state: a variable one page sets is not seen
/// by the next page of the same runtime.
#[test]
fn process_state_is_per_store() {
    pass("first store", "process.env.LEAK = '1'; globalThis.leak = 1;");
    pass("second store", "same('env', process.env.LEAK, undefined); same('global', globalThis.leak, undefined);");
}

// ---------------------------------------------------------------------------
// process.nextTick, microtasks, setImmediate and timers.

/// Node.js's order in a classic (CommonJS-like) main script, as Node.js 24
/// prints it for the same program.
#[test]
fn next_tick_microtask_immediate_and_timer_order_in_a_script() {
    let mut page = Page::new(node(), &[], |_| {});
    page.script(r#"
        var log = [];
        setTimeout(function () {
          log.push('timeout1');
          Promise.resolve().then(function () { log.push('timeout1.then'); });
          process.nextTick(function () { log.push('timeout1.tick'); });
          setImmediate(function () { log.push('timeout1.immediate'); });
          setTimeout(function () { log.push('timeout1.timeout'); }, 0);
        }, 0);
        Promise.resolve().then(function () {
          log.push('then1');
          process.nextTick(function () { log.push('then1.tick'); });
          Promise.resolve().then(function () { log.push('then1.then'); });
        });
        process.nextTick(function () {
          log.push('tick1');
          process.nextTick(function () { log.push('tick1.tick'); });
          Promise.resolve().then(function () { log.push('tick1.then'); });
        });
        setImmediate(function () {
          log.push('imm');
          process.nextTick(function () { log.push('imm.tick'); });
          Promise.resolve().then(function () { log.push('imm.then'); });
        });
        log.push('sync');
        setTimeout(function () { console.log(log.join(',')); }, 30);
    "#).unwrap();
    // A due timer and an immediate queued by the main script may run in
    // either order in Node.js; everything else is fixed.
    let output = page.output();
    let order: Vec<&str> = output.trim().split(',').collect();
    let (immediates, timeouts) = order.split_at(order.iter().position(|e| *e == "imm" || *e == "timeout1").unwrap());
    assert_eq!(immediates, ["sync", "tick1", "tick1.tick", "then1", "tick1.then", "then1.then", "then1.tick"], "{output}");
    let imm = ["imm", "imm.tick", "imm.then"];
    let timer = ["timeout1", "timeout1.tick", "timeout1.then"];
    let rest: Vec<&str> = timeouts.to_vec();
    let expected_a: Vec<&str> = imm.iter().chain(&timer).chain(&["timeout1.immediate", "timeout1.timeout"]).copied().collect();
    let expected_b: Vec<&str> = timer.iter().chain(&imm).chain(&["timeout1.immediate", "timeout1.timeout"]).copied().collect();
    assert!(rest == expected_a || rest == expected_b, "{output}");
}

/// The same rules inside module code: ticks queued by a job run after the
/// job queue empties, before the next immediate or timer; nested ticks run
/// before promise jobs; a timer's ticks run before its promise jobs.
#[test]
fn next_tick_order_inside_callbacks_in_a_module() {
    pass("module ticks", r#"
        const log = [];
        await new Promise((resolve) => {
          Promise.resolve().then(() => {
            log.push('then1');
            process.nextTick(() => log.push('then1.tick'));
            Promise.resolve().then(() => log.push('then1.then'));
          });
          setImmediate(() => log.push('immediate'));
          setTimeout(() => {
            log.push('timeout');
            Promise.resolve().then(() => log.push('timeout.then'));
            process.nextTick(() => log.push('timeout.tick'));
            setTimeout(resolve, 5);
          }, 1);
        });
        same('order', log.slice(0, 3), ['then1', 'then1.then', 'then1.tick']);
        same('timer', log.slice(-3), ['timeout', 'timeout.tick', 'timeout.then']);
        check('immediate after ticks', log.indexOf('immediate') === 3, log);
        const nested = [];
        await new Promise((resolve) => {
          process.nextTick(() => {
            nested.push('tick');
            process.nextTick(() => nested.push('tick.tick'));
            Promise.resolve().then(() => nested.push('tick.then'));
          });
          Promise.resolve().then(() => { nested.push('then'); });
          setTimeout(resolve, 1);
        });
        // Module evaluation is itself a job here, as in Node.js: the tick
        // and its nested tick run once the job queue empties.
        same('nested', nested.filter((e) => e.startsWith('tick')), ['tick', 'tick.tick', 'tick.then']);
        // nextTick passes arguments; throwing callbacks are validated.
        const args = await new Promise((resolve) => process.nextTick((a, b) => resolve([a, b]), 1, 'two'));
        same('args', args, [1, 'two']);
        try { process.nextTick(1); check('validate', false); }
        catch (error) { same('validate', [error.name, error.code], ['TypeError', 'ERR_INVALID_ARG_TYPE']); }
        // Many ticks drain in one pass, in FIFO order, without leaking.
        const many = [];
        await new Promise((resolve) => {
          for (let i = 0; i < 5000; i++) process.nextTick(() => many.push(i));
          process.nextTick(resolve);
        });
        check('many', many.length === 5000 && many[0] === 0 && many[4999] === 4999);
    "#);
}

#[test]
fn hrtime_and_process_events() {
    pass("process", r#"
        import { EventEmitter } from 'node:events';
        const start = process.hrtime();
        check('hrtime shape', Array.isArray(start) && start.length === 2 && Number.isInteger(start[0]) && Number.isInteger(start[1]));
        check('hrtime nanoseconds', start[1] >= 0 && start[1] < 1e9);
        let spin = 0; for (let i = 0; i < 100000; i++) spin += i;
        const diff = process.hrtime(start);
        check('hrtime diff', diff[0] >= 0 && diff[1] >= 0 && diff[1] < 1e9 && (diff[0] > 0 || diff[1] > 0), diff);
        const a = process.hrtime.bigint();
        const b = process.hrtime.bigint();
        same('bigint', typeof a, 'bigint');
        check('bigint positive', a > 0n);
        check('bigint monotonic', b >= a);
        try { process.hrtime(1); check('hrtime validates', false); } catch (error) { same('hrtime validates', error.code, 'ERR_INVALID_ARG_TYPE'); }
        check('process is an EventEmitter', process instanceof EventEmitter);
        same('toStringTag', Object.prototype.toString.call(process), '[object process]');
        const warnings = [];
        process.on('warning', (warning) => warnings.push([warning.name, warning.message, warning.code]));
        process.emitWarning('careful');
        process.emitWarning('old', 'DeprecationWarning', 'DEP0001');
        process.emitWarning(new Error('as error'));
        process.emitWarning('typed', { type: 'CustomWarning', code: 'C1' });
        await new Promise((resolve) => setImmediate(resolve));
        same('warnings', warnings, [['Warning', 'careful', undefined], ['DeprecationWarning', 'old', 'DEP0001'],
          ['Error', 'as error', undefined], ['CustomWarning', 'typed', 'C1']]);
        check('process fields', typeof process.pid === 'number' && typeof process.platform === 'string'
          && process.version.startsWith('v') && Array.isArray(process.argv) && typeof process.versions === 'object');
        check('uptime', typeof process.uptime() === 'number' && process.uptime() >= 0);
    "#);
}

// ---------------------------------------------------------------------------
// Whole programs: a classic script and a static ES module bundle.

/// Run a whole-program artifact on the shared test engine.
fn run_whole(wasm: &[u8], host: crate::host::Host) -> String {
    let engine = testing::engine();
    let module = wasmtime::Module::new(engine, wasm).expect("whole module");
    let linker = crate::host::linker(engine).expect("linker");
    let mut store = wasmtime::Store::new(engine, host);
    let instance = linker.instantiate(&mut store, &module).expect("instantiate");
    crate::shared_memory::enable(&mut store, &instance).expect("timers");
    let run = instance.get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run").expect("run export");
    let result = run.call(&mut store, ());
    let output = String::from_utf8_lossy(&store.data().stdout).into_owned();
    match result {
        Ok(0) => output,
        other => panic!("whole program: {other:?}; output: {output}"),
    }
}

fn whole_host() -> crate::host::Host {
    crate::host::Host {
        node_env: Some(vec![("WHOLE".into(), "yes".into())]),
        node_cwd: Some("/srv".into()),
        ..Default::default()
    }
}

/// A classic script compiled whole, with no RegExp of its own: the layer's
/// prelude must not need the RegExp engine the program omits.
#[test]
fn whole_classic_script() {
    let source = r#"
        var log = [];
        Promise.resolve().then(function () { log.push('then'); });
        process.nextTick(function () { log.push('tick'); });
        setImmediate(function () {
          log.push('immediate');
          var b = Buffer.from('héllo', 'utf8');
          console.log(log.join(','), b.toString('hex'), Buffer.from(b.toString('base64'), 'base64').toString(),
            process.env.WHOLE, process.cwd(), typeof global, global === globalThis);
          try { process.umask('9'); } catch (e) { console.log(e.code); }
          try { process.nextTick(1); } catch (e) { console.log(e.code); }
        });
        log.push('sync');
    "#;
    let artifact = crate::compile_javascript_with_options(source, node()).expect("compile");
    let output = run_whole(&artifact.wasm, whole_host());
    assert_eq!(
        output,
        "sync,tick,then,immediate 68c3a96c6c6f héllo yes /srv object true\nERR_INVALID_ARG_VALUE\nERR_INVALID_ARG_TYPE\n"
    );
    // Without the option the same script has no layer.
    let artifact = crate::compile_javascript_with_options(
        "console.log(typeof Buffer, typeof process, typeof setImmediate);",
        crate::JavascriptOptions::default(),
    )
    .expect("compile");
    assert_eq!(run_whole(&artifact.wasm, whole_host()), "undefined undefined undefined\n");
}

/// A static ES module graph bundled whole: built-ins (both spellings) are
/// embedded, a relative import is read from disk, and identities hold.
#[test]
fn whole_module_bundle() {
    let root = std::env::temp_dir().join(format!("offscript-node-bundle-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("local.mjs"), "export const local = /l(o)cal/.exec('local')[1];").unwrap();
    std::fs::write(root.join("main.mjs"), r#"
        import { Buffer as B } from 'node:buffer';
        import { Buffer as B2 } from 'buffer';
        import path from 'path';
        import { EventEmitter, once } from 'node:events';
        import { StringDecoder } from 'string_decoder';
        import { setTimeout as sleep } from 'node:timers/promises';
        import { local } from './local.mjs';
        const ee = new EventEmitter();
        setTimeout(() => ee.emit('go', 1), 1);
        const [value] = await once(ee, 'go');
        await sleep(1);
        const d = new StringDecoder('utf8');
        const text = d.write(B.from([0xe2, 0x82])) + d.write(B.from([0xac]));
        console.log(B === B2, B === Buffer, path.join('/a', '../b'), value, text, local, process.env.WHOLE, path.resolve('x'));
    "#).unwrap();
    let artifact = crate::module_bundle::compile(&root.join("main.mjs"), node());
    std::fs::remove_dir_all(&root).ok();
    let output = run_whole(&artifact.expect("bundle").wasm, whole_host());
    assert_eq!(output, "true true /b 1 € o yes /srv/x\n");
}

// ---------------------------------------------------------------------------
// Declarations.

#[test]
fn typescript_declarations_cover_the_surface() {
    let dts = super::NODE_COMPAT_DTS;
    assert!(dts.len() > 10_000);
    assert_eq!(super::node_compat_dts(), dts);
    assert_eq!(crate::node_compat_dts(), crate::NODE_COMPAT_DTS);
    for declaration in [
        "declare const Buffer: BufferConstructor;",
        "declare const process: NodeJS.Process;",
        "declare function setImmediate",
        "declare function clearImmediate",
        "declare const global: typeof globalThis;",
    ] {
        assert!(dts.contains(declaration), "{declaration}");
    }
    for name in BUILTIN_NAMES {
        for module in [format!("declare module \"node:{name}\""), format!("declare module \"{name}\"")] {
            assert!(dts.contains(&module), "{module}");
        }
    }
    for declaration in [
        "class KeyObject", "function createCipheriv", "function scryptSync", "function hkdfSync",
        "function timingSafeEqual", "function generateKeyPairSync", "webcrypto",
        "function brotliCompressSync", "function createGunzip", "function crc32",
        "function promisify", "function inspect", "function parseArgs", "function isDeepStrictEqual",
        "function isProxy", "function isModuleNamespaceObject",
        "class AsyncLocalStorage", "class AsyncResource", "class Channel", "function tracingChannel",
    ] {
        assert!(dts.contains(declaration), "{declaration}");
    }
}

/// Every built-in module name, Milestone 1 then Milestone 2.
const BUILTIN_NAMES: &[&str] = &[
    "buffer", "events", "path", "path/posix", "path/win32", "url", "querystring",
    "string_decoder", "assert", "assert/strict", "timers", "timers/promises", "process",
    "crypto", "zlib", "util", "util/types", "async_hooks", "diagnostics_channel",
];

#[test]
fn resolves_prefixed_and_bare_builtins() {
    for &name in BUILTIN_NAMES {
        let (key, source) = super::resolve_builtin(name).unwrap();
        assert_eq!(key, format!("node:{name}"));
        assert_eq!(super::resolve_builtin(key), Some((key, source)));
        assert!(super::is_source(source));
    }
    for specifier in ["fs", "node:fs", "./path", "file:///path", "blobtree:x", "node:", "crypto/x", "node:util/"] {
        assert!(super::resolve_builtin(specifier).is_none(), "{specifier}");
    }
    assert!(super::is_source(super::PRELUDE_SOURCE));
    assert!(crate::backend::is_runtime_source(super::PRELUDE_SOURCE));
}

#[test]
fn option_identity_and_gating() {
    let default = crate::JavascriptOptions::default();
    let node = crate::JavascriptOptions { node_compat: true, ..default };
    assert_eq!(units::option_bits(default) ^ units::option_bits(node), 1u64 << 50);
    assert!(units::options_from_bits(units::option_bits(node)).node_compat);
    assert!(!units::options_from_bits(units::option_bits(default)).node_compat);
    assert!(super::enabled(node, Some(Variant::Script)));
    assert!(super::enabled(node, None));
    assert!(!super::enabled(node, Some(Variant::Browser)));
    assert!(!super::enabled(node, Some(Variant::Test262)));
    assert!(!super::enabled(default, Some(Variant::Script)));
}

#[test]
fn default_runtime_has_no_node_imports_or_natives() {
    units::on_compiler_thread(|| {
        // The process-wide cached default runtime, shared with other tests.
        let runtime = units::runtime(Variant::Script, crate::JavascriptOptions::default())?;
        assert!(!units::testing::has_runtime_function(&runtime, "fs_node_"));
        for payload in wasmparser::Parser::new(0).parse_all(&runtime.wasm) {
            if let wasmparser::Payload::ImportSection(reader) = payload? {
                for import in reader.into_imports() {
                    assert_ne!(import?.module, "offscript:node");
                }
            }
        }
        Ok(())
    })
    .unwrap();
}


// ---------------------------------------------------------------------------
// Milestone 2: what the golden fixtures cannot show.

/// AsyncLocalStorage survives host-delivered I/O: three concurrent requests
/// each await a `fetch` the host answers between turns, in reverse order,
/// and each continuation sees its own store.
#[test]
fn async_local_storage_survives_host_delivered_fetch() {
    use crate::embedding::{FetchReply, deliver_fetch};
    let options = crate::JavascriptOptions { host_fetch: true, ..node() };
    let main = r#"
        import './check.js';
        import { AsyncLocalStorage } from 'node:async_hooks';
        const als = new AsyncLocalStorage();
        const other = new AsyncLocalStorage();
        const results = await Promise.all(['req-1', 'req-2', 'req-3'].map((id) => als.run(id, () => other.run(id + '/b', async () => {
          const response = await fetch('https://als.test/' + id);
          const afterFetch = [als.getStore(), other.getStore()];
          const body = await response.text();
          const afterBody = als.getStore();
          await new Promise((resolve) => process.nextTick(resolve));
          await new Promise((resolve) => queueMicrotask(resolve));
          return [afterFetch, body, afterBody, als.getStore(), other.getStore()];
        }))));
        same('stores', results, ['req-1', 'req-2', 'req-3'].map((id) => [[id, id + '/b'], 'body:' + id, id, id, id + '/b']));
        same('outside', [als.getStore(), other.getStore()], [undefined, undefined]);
        finish('fetch');
    "#;
    let mut page = Page::new(options, &[("main.js", main)], |host| host.fetch_probe = Some(Default::default()));
    assert!(matches!(page.import("./main.js"), ModuleEntry::Pending));
    let mut starts = std::mem::take(&mut page.store.data_mut().fetch_probe.as_mut().unwrap().starts);
    assert_eq!(starts.len(), 3, "{}", page.output());
    // Answer the last request first.
    starts.reverse();
    for (_, id, request) in starts {
        let body = format!("body:{}", request.url.rsplit('/').next().unwrap());
        let head = crate::embedding::FetchHead {
            kind: crate::embedding::FetchKind::Basic,
            status: 200,
            status_text: "OK".into(),
            url: None,
            redirected: false,
            headers: vec![],
        };
        assert!(deliver_fetch(&mut page.store, id, FetchReply::Complete(head, Some(body.as_bytes()))).unwrap());
    }
    // As a worker between turns: the microtask checkpoint after delivery.
    let drain = page.runtime.get_typed_func::<(), ()>(&mut page.store, "func/fs_promise_drain").unwrap();
    drain.call(&mut page.store, ()).unwrap();
    let settled = crate::embedding::settled_module_entries(&mut page.store, page.runtime).unwrap();
    assert_eq!(settled.len(), 1, "{}", page.output());
    let (_, outcome) = settled.into_iter().next().unwrap();
    outcome.unwrap_or_else(|error| panic!("{error}\noutput: {}", page.output()));
    assert!(page.output().contains("PASS fetch\n"), "{}", page.output());
}

/// Brand checks run no Proxy traps and cannot be forged: revoked Proxies,
/// objects inheriting a brand's prototype, and module namespaces (runtime
/// Proxies that are not Proxies to util.types).
#[test]
fn util_types_brands_resist_proxies_and_forgery() {
    pass_on(node(), "brands", r#"
        import types from 'node:util/types';
        import util from 'node:util';
        import crypto from 'node:crypto';
        import * as local from './local.js';
        const key = crypto.createSecretKey(Buffer.alloc(8));
        const ck = await crypto.subtle.generateKey({ name: 'AES-GCM', length: 128 }, true, ['encrypt']);
        const revoked = Proxy.revocable({}, {}); revoked.revoke();
        let traps = 0;
        const counting = new Proxy(key, { get() { traps++; }, getPrototypeOf() { traps++; return null; } });
        const all = Object.keys(types).filter((name) => typeof types[name] === 'function');
        for (const value of [revoked.proxy, counting, new Proxy(ck, {})]) {
          same('only isProxy', all.filter((name) => types[name](value)), ['isProxy']);
        }
        same('no traps', traps, 0);
        same('forged', [types.isKeyObject(Object.create(crypto.KeyObject.prototype)), types.isKeyObject({ __proto__: key }),
          types.isCryptoKey(Object.create(CryptoKey.prototype)), types.isKeyObject(key), types.isCryptoKey(ck)], [false, false, false, true, true]);
        try { crypto.createHmac('sha256', Object.create(crypto.KeyObject.prototype)); check('forged key', false); }
        catch (error) { same('forged key', error.code, 'ERR_INVALID_ARG_TYPE'); }
        same('namespace', [types.isModuleNamespaceObject(local), types.isProxy(local), types.isModuleNamespaceObject({ [Symbol.toStringTag]: 'Module', __proto__: null })], [true, false, false]);
        same('namespace inspect', util.inspect(local), "[Module: null prototype] { a: 1, b: 'two' }");
    "#, &[("local.js", "export const a = 1; export let b = 'two';")], |_| {});
}

/// KeyObject.from imports an extractable CryptoKey of every kind and
/// reports a non-extractable one as unsupported (the host keeps it sealed).
#[test]
fn key_object_from_crypto_key() {
    pass("KeyObject.from", r#"
        import crypto from 'node:crypto';
        const { subtle } = crypto;
        const hmac = await subtle.importKey('raw', new Uint8Array([1, 2, 3, 4, 5]), { name: 'HMAC', hash: 'SHA-256' }, true, ['sign']);
        const secret = crypto.KeyObject.from(hmac);
        same('hmac', [secret.type, secret.symmetricKeySize, secret.export().toString('hex')], ['secret', 5, '0102030405']);
        const mac = Buffer.from(await subtle.sign('HMAC', hmac, new TextEncoder().encode('m')));
        check('same mac', mac.equals(crypto.createHmac('sha256', secret).update('m').digest()));
        const aes = await subtle.generateKey({ name: 'AES-CBC', length: 256 }, true, ['encrypt']);
        same('aes', crypto.KeyObject.from(aes).symmetricKeySize, 32);
        const ec = await subtle.generateKey({ name: 'ECDSA', namedCurve: 'P-384' }, true, ['sign', 'verify']);
        const ecPrivate = crypto.KeyObject.from(ec.privateKey), ecPublic = crypto.KeyObject.from(ec.publicKey);
        same('ec', [ecPrivate.type, ecPublic.type, ecPrivate.asymmetricKeyType, ecPublic.asymmetricKeyDetails.namedCurve], ['private', 'public', 'ec', 'secp384r1']);
        check('ec pair', crypto.verify('sha384', Buffer.from('x'), ecPublic, crypto.sign('sha384', Buffer.from('x'), ecPrivate)));
        const ed = await subtle.generateKey({ name: 'Ed25519' }, true, ['sign', 'verify']);
        const edPublic = crypto.KeyObject.from(ed.publicKey);
        const signature = Buffer.from(await subtle.sign('Ed25519', ed.privateKey, new TextEncoder().encode('y')));
        check('ed25519', crypto.verify(null, Buffer.from('y'), edPublic, signature));
        const rsa = await subtle.generateKey({ name: 'RSASSA-PKCS1-v1_5', modulusLength: 2048, publicExponent: new Uint8Array([1, 0, 1]), hash: 'SHA-256' }, true, ['sign', 'verify']);
        same('rsa', crypto.KeyObject.from(rsa.publicKey).asymmetricKeyDetails.modulusLength, 2048);
        const sealed = await subtle.generateKey({ name: 'HMAC', hash: 'SHA-256' }, false, ['sign']);
        try { crypto.KeyObject.from(sealed); check('sealed', false); }
        catch (error) { same('sealed', [error.name, error.code], ['Error', 'ERR_CRYPTO_UNSUPPORTED_OPERATION']); }
        for (const value of [{}, null, new Proxy(hmac, {}), secret]) {
          try { crypto.KeyObject.from(value); check('not a CryptoKey', false); }
          catch (error) { same('not a CryptoKey', error.code, 'ERR_INVALID_ARG_TYPE'); }
        }
    "#);
}
