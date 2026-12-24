//! Milestones 1 to 3 of the opt-in Node.js layer (`JavascriptOptions::node_compat`).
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

#[test]
fn posix_path_operations_match_segment_model() {
    golden(
        "node-path-fast",
        include_str!("../../tests/js/node-path-fast.js"),
        include_str!("../../tests/js/node-path-fast.stdout"),
    );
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

// Milestone 3: streams (with zlib streams as Transforms) and the parts of
// node:http/node:https that need no I/O. HTTP exchanges over the host's
// fetch() are covered by the tests below.
golden_tests! {
    golden_stream => "stream",
    golden_http => "http",
    golden_net_ip => "net_ip",
}

#[test]
fn paired_event_listeners_snapshot_before_dispatch() {
    pass("paired listeners", r#"
        import { EventEmitter } from 'node:events';
        const events = new EventEmitter();
        for (const args of [[], ['socket'], ['req', 'res'], [1, 2, 3]]) {
          const log = [];
          function second(...received) { log.push(['second', this === events, received]); }
          function first(...received) {
            log.push(['first', this === events, received]);
            this.off('run', second);
            this.once('run', () => log.push('later'));
          }
          events.once('run', first);
          events.on('run', second);
          events.emit('run', ...args);
          events.emit('run');
          same('listener snapshot', log, [['first', true, args], ['second', true, args], 'later']);
        }
        const capture = new EventEmitter({ captureRejections: true });
        const failure = new Promise(resolve => capture.on('error', err => resolve(err.message)));
        capture.on('finish', () => {});
        capture.on('finish', async () => { throw new Error('rejection'); });
        capture.emit('finish');
        same('captured second listener', await failure, 'rejection');
    "#);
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
        try { await import('node:unknown-builtin'); check('node:unknown-builtin', false); }
        catch (error) { check('node:unknown-builtin goes to the host', String(error).includes('Cannot find module node:unknown-builtin'), String(error)); }
    "#, &[
        ("blobtree:kv", "export function get(key) { return 'kv:' + key; }"),
        ("local.js", "export const local = 'local';"),
    ], |_| {});
    assert_eq!(page.requests(), ["./main.js", "./check.js", "blobtree:kv", "./local.js", "node:unknown-builtin"]);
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
fn host_argv_is_process_argv() {
    pass_on(node(), "argv", r#"
        same('argv', process.argv, ['/opt/app/bin', 'app.js', '--flag', 'héllo world']);
        same('argv0', process.argv0, '/opt/app/bin');
        same('execPath', process.execPath, '/opt/app/bin');
        same('args', process.argv.slice(2), ['--flag', 'héllo world']);
    "#, &[], |host| {
        host.node_argv = Some(["/opt/app/bin", "app.js", "--flag", "héllo world"].map(String::from).to_vec());
    });
}

#[test]
fn default_host_has_empty_environment_and_root_directory() {
    pass("default host", r#"
        import path from 'path';
        same('keys', Object.keys(process.env), []);
        same('cwd', process.cwd(), '/');
        same('argv', [process.argv, process.argv0, process.execPath], [['node'], 'node', '/usr/bin/node']);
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
        import { AsyncLocalStorage } from 'node:async_hooks';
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
        // A nested tick may reuse a just-drained entry. Keep its exact
        // arity, arguments and async frame independent from adjacent ticks.
        const frames = new AsyncLocalStorage();
        const seen = [];
        const marker = {};
        await new Promise((resolve) => {
          function record(...values) {
            seen.push([frames.getStore(), values.length, values[0] === undefined,
                       values[1] === marker, values.slice(2)]);
          }
          frames.run('outer', () => process.nextTick(() => {
            process.nextTick(record, undefined, marker);
            process.nextTick(record, 'a', marker, 'b', 3);
            process.nextTick(resolve);
          }));
          frames.run('inner', () => process.nextTick(record, undefined));
          process.nextTick(record);
        });
        same('tick records', seen, [
          ['inner', 1, true, false, []], [undefined, 0, true, false, []],
          ['outer', 2, true, true, []], ['outer', 4, false, true, ['b', 3]],
        ]);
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
        "class Readable", "class Writable", "class Duplex", "class Transform", "class PassThrough",
        "function pipeline", "function finished", "function addAbortSignal", "function compose",
        "function arrayBuffer", "function blob", "function buffer", "function json", "function text",
        "class IncomingMessage", "class ServerResponse", "class ClientRequest", "class Agent",
        "function createServer", "function request", "function validateHeaderName", "handleFetch",
        "const METHODS", "const STATUS_CODES",
        "class Socket extends Duplex", "function isIPv4", "function isIPv6", "class TLSSocket",
        "function lookup(", "function readFileSync", "function writeFileSync", "function createReadStream",
        "function createWriteStream", "interface Stats", "interface Dirent",
    ] {
        assert!(dts.contains(declaration), "{declaration}");
    }
}

/// Every built-in module name, Milestones 1 to 5.
const BUILTIN_NAMES: &[&str] = &[
    "buffer", "events", "path", "path/posix", "path/win32", "url", "querystring",
    "string_decoder", "assert", "assert/strict", "timers", "timers/promises", "process",
    "crypto", "zlib", "util", "util/types", "async_hooks", "diagnostics_channel",
    "stream", "stream/web", "stream/promises", "stream/consumers", "http", "https",
    "net", "tls", "dns", "dns/promises", "fs", "fs/promises",
    "os", "perf_hooks", "constants", "module", "tty", "console", "worker_threads",
    "inspector", "v8", "vm", "punycode", "child_process", "http2", "readline", "readline/promises", "sqlite", "wasi",
];

#[test]
fn resolves_prefixed_and_bare_builtins() {
    for &name in BUILTIN_NAMES {
        let (key, source) = super::resolve_builtin(name).unwrap();
        assert_eq!(key, format!("node:{name}"));
        assert_eq!(super::resolve_builtin(key), Some((key, source)));
        assert!(super::is_source(source));
    }
    assert_eq!(BUILTIN_NAMES.len(), 48);
    for specifier in [
        "unknown-builtin", "node:unknown-builtin", "cluster", "node:cluster", "dgram", "./path", "file:///path", "blobtree:x", "node:",
        "crypto/x", "node:util/", "stream/", "node:stream/x",
    ] {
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

// ---------------------------------------------------------------------------
// Milestone 3: node:http and node:https over the host's fetch().

fn http_options() -> crate::JavascriptOptions {
    crate::JavascriptOptions { node_compat: true, host_fetch: true, ..Default::default() }
}

/// How the host answers one fetch.
enum Answer {
    /// One buffered reply.
    Complete(u16, &'static [(&'static str, &'static str)], &'static str),
    /// A head, then each chunk on its own pull credit, then the end.
    Stream(u16, &'static [(&'static str, &'static str)], &'static [&'static str]),
    /// No answer: the request stays in flight.
    Hold,
}

fn fetch_head(status: u16, headers: &[(&str, &str)]) -> crate::embedding::FetchHead {
    crate::embedding::FetchHead {
        kind: crate::embedding::FetchKind::Basic,
        status,
        status_text: String::new(),
        url: None,
        redirected: false,
        headers: headers.iter().map(|&(n, v)| (n.to_owned(), v.to_owned())).collect(),
    }
}

/// What the host saw of the exchanges `http_exchange` served.
struct Exchange {
    output: String,
    requests: Vec<(crate::embedding::FetchId, crate::embedding::FetchRequest)>,
    events: Vec<(crate::embedding::FetchId, crate::embedding::FetchEvent)>,
}

/// Run `main` (prefixed with the check helpers) as a worker would: answer
/// each fetch it starts with `answer`, deliver streamed chunks as the guest
/// grants pull credit, and run the microtask checkpoint between turns until
/// the entry settles; panics unless it printed `PASS <label>`.
#[track_caller]
fn http_exchange(label: &str, main: &str, mut answer: impl FnMut(&crate::embedding::FetchRequest) -> Answer) -> Exchange {
    use crate::embedding::{FetchEvent, FetchReply, deliver_fetch};
    let main = format!("import './check.js';\n{main}\nfinish({label:?});");
    let mut page = Page::new(http_options(), &[("main.js", main.as_str())], |host| {
        // The probe's default upload limit (0) refuses request bodies.
        host.fetch_probe = Some(crate::host_fetch::Probe { limit: 1 << 20, ..Default::default() })
    });
    let mut outcome = match page.import("./main.js") {
        ModuleEntry::Evaluated => Some(Ok(())),
        ModuleEntry::Threw(error) => Some(Err(error)),
        ModuleEntry::Pending => None,
    };
    let drain = page.runtime.get_typed_func::<(), ()>(&mut page.store, "func/fs_promise_drain").unwrap();
    let mut requests = Vec::new();
    let mut events = Vec::new();
    // Chunks still to send, per streaming fetch.
    let mut streams: Vec<(crate::embedding::FetchId, std::collections::VecDeque<&'static str>)> = Vec::new();
    let mut idle = 0;
    while outcome.is_none() {
        let probe = page.store.data_mut().fetch_probe.as_mut().unwrap();
        let starts = std::mem::take(&mut probe.starts);
        let new_events = std::mem::take(&mut probe.events);
        let progressed = !starts.is_empty() || !new_events.is_empty();
        for (_, id, request) in starts {
            match answer(&request) {
                Answer::Complete(status, headers, body) => {
                    let reply = FetchReply::Complete(fetch_head(status, headers), Some(body.as_bytes()));
                    assert!(deliver_fetch(&mut page.store, id, reply).unwrap());
                }
                Answer::Stream(status, headers, chunks) => {
                    assert!(deliver_fetch(&mut page.store, id, FetchReply::Head(fetch_head(status, headers))).unwrap());
                    streams.push((id, chunks.iter().copied().collect()));
                }
                Answer::Hold => {}
            }
            requests.push((id, request));
        }
        for &(_, id, event) in &new_events {
            if let FetchEvent::Pull(credit) = event
                && let Some(at) = streams.iter().position(|(stream, _)| *stream == id)
            {
                let chunk = streams[at].1.pop_front().unwrap();
                assert!(chunk.len() <= credit);
                assert!(deliver_fetch(&mut page.store, id, FetchReply::Chunk(chunk.as_bytes())).unwrap());
                if streams[at].1.is_empty() {
                    assert!(deliver_fetch(&mut page.store, id, FetchReply::End).unwrap());
                    streams.remove(at);
                }
            }
            events.push((id, event));
        }
        drain.call(&mut page.store, ()).unwrap_or_else(|error| panic!("{label}: {error:?}\noutput: {}", page.output()));
        if let Some((_, result)) = crate::embedding::settled_module_entries(&mut page.store, page.runtime).unwrap().into_iter().next() {
            outcome = Some(result);
        }
        idle = if progressed { 0 } else { idle + 1 };
        assert!(idle < 3, "{label}: stalled\noutput: {}", page.output());
    }
    let output = page.output();
    if let Some(Err(error)) = outcome {
        panic!("{label}: {error}\noutput: {output}");
    }
    assert!(output.contains(&format!("PASS {label}\n")), "{label}: {output}");
    // What happened during the last turn, or during import_module when the
    // entry settled without waiting for the host.
    let probe = page.store.data_mut().fetch_probe.as_mut().unwrap();
    requests.extend(std::mem::take(&mut probe.starts).into_iter().map(|(_, id, request)| (id, request)));
    events.extend(std::mem::take(&mut probe.events).into_iter().map(|(_, id, event)| (id, event)));
    Exchange { output, requests, events }
}

fn header<'a>(request: &'a crate::embedding::FetchRequest, name: &str) -> Vec<&'a str> {
    request
        .headers
        .chunks(2)
        .filter(|pair| pair[0].eq_ignore_ascii_case(name))
        .map(|pair| pair[1].as_str())
        .collect()
}

/// http.request: a POST with a JSON body written in two parts, custom and
/// repeated headers and Basic auth; a 302 reaches the caller unfollowed, with
/// repeated headers joined and Set-Cookie lines kept apart; a streamed multi-chunk response is read through
/// 'data'/'end' and through `for await`.
#[test]
fn http_request_post_redirect_and_streamed_response() {
    let exchange = http_exchange("http client", r#"
        import http from 'node:http';
        const body = JSON.stringify({ hello: 'world', list: [1, 2, 3] });
        const res1 = await new Promise((resolve, reject) => {
          const req = http.request({
            host: 'api.test', port: 8080, path: '/submit?x=1', method: 'post', auth: 'user:pa ss',
            headers: { 'Content-Type': 'application/json', 'X-Custom': ['a', 'b'], 'Content-Length': Buffer.byteLength(body) },
          }, resolve);
          req.on('error', reject);
          same('request', [req.method, req.path, req.host, req.port, req.protocol], ['POST', '/submit?x=1', 'api.test', 8080, 'http:']);
          same('request headers', req.getHeaders(), {
            'content-type': 'application/json', 'x-custom': ['a', 'b'], 'content-length': body.length,
            host: 'api.test:8080', authorization: 'Basic ' + Buffer.from('user:pa ss').toString('base64'),
          });
          req.write(body.slice(0, 7));
          req.end(body.slice(7));
        });
        same('302', [res1.statusCode, res1.statusMessage, res1.httpVersion, res1.headers.location], [302, 'Found', '1.1', '/elsewhere']);
        // The host's fetch transport withholds Set-Cookie (docs/host-fetch.md);
        // what reaches a response is parsed as Node.js does: one array entry
        // and one raw pair per line.
        same('set-cookie withheld', res1.headers['set-cookie'], undefined);
        const parsed = new http.IncomingMessage(null);
        parsed._setWebHeaders(new Headers([['set-cookie', 'a=1; Path=/'], ['Set-Cookie', 'b=2; Expires=Wed, 21 Oct 2026 07:28:00 GMT'], ['x-dup', 'one']]));
        same('set-cookie', parsed.headers['set-cookie'], ['a=1; Path=/', 'b=2; Expires=Wed, 21 Oct 2026 07:28:00 GMT']);
        same('raw set-cookie', parsed.rawHeaders, ['x-dup', 'one', 'set-cookie', 'a=1; Path=/', 'set-cookie', 'b=2; Expires=Wed, 21 Oct 2026 07:28:00 GMT']);
        same('joined', res1.headers['x-dup'], 'one, two');
        let moved = '';
        for await (const chunk of res1) moved += chunk;
        same('302 body', [moved, res1.complete], ['moved', true]);

        const res2 = await new Promise((resolve, reject) => http.get('http://api.test:8080/stream', resolve).on('error', reject));
        res2.setEncoding('utf8');
        const parts = [];
        res2.on('data', (chunk) => parts.push(chunk));
        await new Promise((resolve) => res2.on('end', resolve));
        same('data/end', [res2.statusCode, res2.headers['content-type'], parts.join('|'), res2.complete], [200, 'text/plain', 'one,|two,|three', true]);

        const res3 = await new Promise((resolve) => http.get('http://api.test:8080/stream', resolve));
        const chunks = [];
        for await (const chunk of res3) chunks.push(Buffer.isBuffer(chunk) ? chunk.toString() : 'not a Buffer');
        same('for await', chunks.join('|'), 'one,|two,|three');
        await new Promise((resolve) => setImmediate(resolve));
        same('closed', [res3.destroyed, res3.req.destroyed], [true, true]);
    "#, |request| {
        if request.url.ends_with("/stream") {
            Answer::Stream(200, &[("content-type", "text/plain")], &["one,", "two,", "three"])
        } else {
            Answer::Complete(
                302,
                &[("location", "/elsewhere"), ("set-cookie", "a=1; Path=/"), ("set-cookie", "b=2; HttpOnly"), ("x-dup", "one"), ("x-dup", "two")],
                "moved",
            )
        }
    });
    assert_eq!(exchange.requests.len(), 3, "the 302 is not followed: {}", exchange.output);
    let (_, post) = &exchange.requests[0];
    assert_eq!(post.url, "http://api.test:8080/submit?x=1");
    assert_eq!(post.method, "POST");
    assert_eq!(post.redirect, "manual");
    assert_eq!(post.body.as_deref(), Some(br#"{"hello":"world","list":[1,2,3]}"#.as_slice()));
    assert_eq!(header(post, "content-type"), ["application/json"]);
    assert_eq!(header(post, "x-custom"), ["a, b"]);
    assert_eq!(header(post, "authorization"), ["Basic dXNlcjpwYSBzcw=="]);
    // Framing and Host belong to the host's transport.
    assert!(header(post, "content-length").is_empty() && header(post, "host").is_empty(), "{:?}", post.headers);
    for (_, get) in &exchange.requests[1..] {
        assert_eq!((get.method.as_str(), get.url.as_str(), get.body.is_none()), ("GET", "http://api.test:8080/stream", true));
    }
}

/// https.get uses the https: scheme, port 443 and https.globalAgent.
#[test]
fn https_get_defaults() {
    let exchange = http_exchange("https", r#"
        import https from 'node:https';
        import http from 'node:http';
        const { req, res } = await new Promise((resolve, reject) => {
          const req = https.get('https://secure.test/path?q=1', (res) => resolve({ req, res }));
          req.on('error', reject);
        });
        same('request', [req.protocol, req.port, req.host, req.path, req.agent === https.globalAgent], ['https:', 443, 'secure.test', '/path?q=1', true]);
        same('socket', [req.socket.encrypted, req.socket.remotePort], [true, 443]);
        same('host header', req.getHeader('host'), 'secure.test');
        same('response', [res.statusCode, res.headers['x-tls']], [200, 'yes']);
        same('body', await new Promise((resolve) => { let s = ''; res.on('data', (c) => { s += c; }); res.on('end', () => resolve(s)); }), 'secure');
        const explicit = await new Promise((resolve) => https.get({ host: 'secure.test', port: 8443, path: '/p' }, resolve));
        same('explicit port', [explicit.req.port, explicit.req.getHeader('host')], [8443, 'secure.test:8443']);
        explicit.resume();
        let error;
        try { http.get('https://secure.test/'); } catch (e) { error = e.code; }
        same('http rejects https:', error, 'ERR_INVALID_PROTOCOL');
    "#, |_| Answer::Complete(200, &[("x-tls", "yes")], "secure"));
    let urls: Vec<&str> = exchange.requests.iter().map(|(_, r)| r.url.as_str()).collect();
    assert_eq!(urls, ["https://secure.test/path?q=1", "https://secure.test:8443/p"]);
}

/// An AbortSignal aborting an in-flight request destroys it with an
/// AbortError and aborts the host's fetch; `timeout` emits 'timeout' while
/// the host has not answered, and destroying the request then aborts it too.
#[test]
fn http_request_abort_signal_and_timeout() {
    use crate::embedding::FetchEvent;
    let exchange = http_exchange("abort", r#"
        import http from 'node:http';
        const controller = new AbortController();
        const events = [];
        const error = await new Promise((resolve) => {
          const req = http.request('http://slow.test/abort', { signal: controller.signal });
          req.on('response', () => events.push('response'));
          req.on('error', resolve);
          req.on('close', () => events.push('close'));
          req.end();
          setTimeout(() => controller.abort(), 5);
        });
        same('abort error', [error.name, error.code], ['AbortError', 'ABORT_ERR']);
        await new Promise((resolve) => setImmediate(resolve));
        same('abort events', events, ['close']);

        const timed = [];
        const req = http.get('http://slow.test/timeout', { timeout: 10 });
        req.on('error', (e) => timed.push('error:' + e.code));
        req.on('close', () => timed.push('close'));
        await new Promise((resolve) => req.on('timeout', () => { timed.push('timeout'); resolve(); }));
        same('timeout value', req.timeout, 10);
        req.destroy();
        await new Promise((resolve) => setImmediate(resolve));
        same('timeout events', timed, ['timeout', 'error:ECONNRESET', 'close']);
    "#, |_| Answer::Hold);
    assert_eq!(exchange.requests.len(), 2, "{}", exchange.output);
    for (id, request) in &exchange.requests {
        assert!(
            exchange.events.contains(&(*id, FetchEvent::Aborted)),
            "{}: {:?}", request.url, exchange.events
        );
    }
}

/// http.createServer answers Web Requests through server.handleFetch: a
/// buffered body, a streamed one, headers, status codes, 204 without a
/// body, the query string and a request body.
#[test]
fn http_server_handle_fetch() {
    pass_on(http_options(), "server", r#"
        import http from 'node:http';
        const seen = [];
        const server = http.createServer((req, res) => {
          seen.push([req.method, req.url, req.headers['x-in'], req.httpVersion, !!req.socket.encrypted]);
          if (req.url === '/empty') { res.statusCode = 204; res.end(); return; }
          if (req.url.startsWith('/stream')) {
            res.writeHead(201, { 'Content-Type': 'text/plain', 'X-Out': ['1', '2'] });
            res.write('a');
            setTimeout(() => { res.write('b'); res.end('c'); }, 1);
            return;
          }
          if (req.method === 'POST') {
            let body = '';
            req.setEncoding('utf8');
            req.on('data', (c) => { body += c; });
            req.on('end', () => { res.setHeader('content-type', 'application/json'); res.end(JSON.stringify({ echo: body })); });
            return;
          }
          res.setHeader('Set-Cookie', ['s=1', 't=2']);
          res.end('hello ' + new URL(req.url, 'http://x').searchParams.get('name'));
        });
        server.listen(0);
        const buffered = await server.handleFetch(new Request('http://local.test/greet?name=node', { headers: { 'x-in': 'yes' } }));
        same('buffered', [buffered.status, buffered.statusText, await buffered.text(), buffered.headers.getSetCookie()], [200, 'OK', 'hello node', ['s=1', 't=2']]);
        check('date', buffered.headers.has('date'));
        const streamed = await server.handleFetch(new Request('https://local.test/stream?x=1'));
        same('streamed head', [streamed.status, streamed.statusText, streamed.headers.get('content-type'), streamed.headers.get('x-out')], [201, 'Created', 'text/plain', '1, 2']);
        same('streamed body', await streamed.text(), 'abc');
        const empty = await server.handleFetch(new Request('http://local.test/empty'));
        same('204', [empty.status, empty.body, await empty.text()], [204, null, '']);
        const posted = await server.handleFetch(new Request('http://local.test/echo', { method: 'POST', body: 'payload' }));
        same('post', await posted.json(), { echo: 'payload' });
        same('requests', seen, [
          ['GET', '/greet?name=node', 'yes', '1.1', false], ['GET', '/stream?x=1', undefined, '1.1', true],
          ['GET', '/empty', undefined, '1.1', false], ['POST', '/echo', undefined, '1.1', false],
        ]);
        server.close();
    "#, &[], |_| {});
}

#[test]
fn http_lazy_incoming_header_maps() {
    pass_on(http_options(), "lazy header maps", r#"
        import http from 'node:http';
        const msg = new http.IncomingMessage(null);
        msg.rawHeaders.push('local', 'extra');
        same('no parsed fields', [msg.headers, msg.headersDistinct], [{}, {}]);
        const pairs = ['X-Data', 'one', 'x-data', 'two'];
        const expected = { 'x-data': ['one', 'two'] };
        const req = new http.IncomingMessage(null);
        req._addHeaderLines(pairs, pairs.length);
        pairs.push('extra', 'unparsed');
        let calls = 0;
        const add = req._addHeaderLineDistinct;
        req._addHeaderLineDistinct = function(field, value, dest) {
          calls++;
          if (dest !== this.headersDistinct) throw Error('distinct map replaced');
          add.call(this, field, value, dest);
        };
        same('distinct', req.headersDistinct, expected);
        same('cached', [calls, req.headersDistinct, calls], [2, expected, 2]);
        delete req._addHeaderLineDistinct;
        req.complete = true;
        const trailers = req.trailers;
        req._addHeaderLines(['X-End', 'a', 'x-end', 'b'], 4);
        same('observed trailers', [trailers === req.trailers, trailers, req.trailersDistinct],
          [true, { 'x-end': 'a, b' }, { 'x-end': ['a', 'b'] }]);
        same('headers still separate', req.headers, { 'x-data': 'one, two' });
    "#, &[], |_| {});
}

#[test]
fn http_response_final_callback_and_listener_order() {
    pass_on(http_options(), "response final", r#"
        import http from 'node:http';
        const log = [];
        let closed;
        const server = http.createServer((req, res) => {
          if (req.url === '/custom') {
            const original = res._final;
            let first = true;
            Object.defineProperty(res, '_final', { get() {
              log.push(['get', this._writableState.pendingcb]);
              if (first) { first = false; return original; }
              return function(cb) {
                log.push(['custom', this === res]);
                process.nextTick(() => original.call(this, cb));
              };
            }});
          }
          res.once('prefinish', () => log.push('prefinish'));
          res.once('finish', () => log.push('finish'));
          res.once('close', () => { log.push('close'); closed(); });
          res.end(() => log.push('callback'));
          log.push('returned');
        });
        for (const path of ['/ordinary', '/custom']) {
          const done = new Promise(resolve => { closed = resolve; });
          await server.handleFetch(new Request('http://local.test' + path));
          await done;
        }
        same('completion order', log, [
          'prefinish', 'returned', 'callback', 'finish', 'close',
          ['get', 0], ['get', 1], ['custom', true], 'returned',
          'prefinish', 'callback', 'finish', 'close'
        ]);
    "#, &[], |_| {});
}

/// AsyncLocalStorage follows each request through 'response', 'data' and
/// 'end' while the host streams the bodies of concurrent requests.
#[test]
fn async_local_storage_survives_http_get() {
    let exchange = http_exchange("http als", r#"
        import http from 'node:http';
        import { AsyncLocalStorage } from 'node:async_hooks';
        const als = new AsyncLocalStorage();
        const results = await Promise.all(['r1', 'r2', 'r3'].map((id) => als.run(id, () => new Promise((resolve, reject) => {
          const seen = { request: als.getStore() };
          http.get('http://als.test/' + id, (res) => {
            seen.response = als.getStore();
            let body = '';
            res.on('data', (chunk) => { body += chunk; seen.data = als.getStore(); });
            res.on('end', () => { seen.end = als.getStore(); seen.body = body; resolve(seen); });
          }).on('error', reject);
        }))));
        same('stores', results, ['r1', 'r2', 'r3'].map((id) => ({ request: id, response: id, data: id, end: id, body: 'x-y' })));
        same('outside', als.getStore(), undefined);
    "#, |_| Answer::Stream(200, &[], &["x-", "y"]));
    assert_eq!(exchange.requests.len(), 3);
}


// ---------------------------------------------------------------------------
// Milestone 4: Virtual Host I/O hooks (node:net, node:tls, node:dns, node:fs).

/// Default `Host` denies virtual TCP, TLS, hostname DNS, and every virtual FS
/// operation cleanly without crashing or leaking host state.
#[test]
fn default_host_denies_net_tls_dns_and_fs() {
    pass("m4 default deny", r#"
        import net from 'node:net';
        import tls from 'node:tls';
        import dns from 'node:dns';
        import dnsP from 'node:dns/promises';
        import fs from 'node:fs';
        import fsp from 'node:fs/promises';

        const tcpErr = await new Promise((resolve) => {
          const s = net.connect({ host: '127.0.0.1', port: 5432 });
          s.on('error', resolve);
        });
        same('tcp refused', tcpErr.code, 'ECONNREFUSED');

        const tlsErr = await new Promise((resolve) => {
          const s = tls.connect({ host: 'db.local', port: 5432 });
          s.on('error', resolve);
        });
        same('tls refused', tlsErr.code, 'ECONNREFUSED');

        const dnsErr = await new Promise((resolve) => {
          dns.lookup('example.com', (err) => resolve(err));
        });
        same('dns denied', dnsErr.code, 'ENOTFOUND');
        const lit = await dnsP.lookup('127.0.0.1');
        same('dns literal ip', lit, { address: '127.0.0.1', family: 4 });

        for (const [name, fn] of [
          ['readFileSync', () => fs.readFileSync('/secret')],
          ['writeFileSync', () => fs.writeFileSync('/secret', 'x')],
          ['mkdirSync', () => fs.mkdirSync('/dir')],
          ['readdirSync', () => fs.readdirSync('/')],
          ['statSync', () => fs.statSync('/secret')],
          ['lstatSync', () => fs.lstatSync('/secret')],
          ['unlinkSync', () => fs.unlinkSync('/secret')],
          ['rmSync', () => fs.rmSync('/secret')],
          ['renameSync', () => fs.renameSync('/a', '/b')],
          ['realpathSync', () => fs.realpathSync('/a')],
        ]) {
          let code = null;
          try { fn(); } catch (e) { code = e.code; }
          same('fs ' + name, code, 'EACCES');
        }
        same('existsSync denied', fs.existsSync('/secret'), false);
        let pCode = null;
        try { await fsp.readFile('/secret'); } catch (e) { pCode = e.code; }
        same('fsp readFile denied', pCode, 'EACCES');

        // Embedded NUL byte rejected in JS before calling Host.
        let nulCode = null;
        try { fs.readFileSync('/bad\0path'); } catch (e) { nulCode = e.code; }
        same('fs nul byte', nulCode, 'ERR_INVALID_ARG_VALUE');
    "#);
}

#[derive(Default)]
struct VirtualFsEntry {
    is_dir: bool,
    data: Vec<u8>,
}

/// Embedder-style custom `Host` proving external embedders can implement
/// virtual TCP/TLS, DNS, and FS directly over `crate::embedding::Host`.
struct VirtualIoHost {
    state: crate::embedding::State,
    stdout: Vec<u8>,
    modules: HashMap<String, String>,
    cwd: Option<String>,
    // Virtual TCP/TLS state.
    tcp_connects: Vec<(crate::embedding::TcpId, crate::embedding::TcpConnectRequest)>,
    tcp_writes: Vec<(crate::embedding::TcpId, Vec<u8>)>,
    tcp_tls_upgrades: Vec<(crate::embedding::TcpId, String)>,
    tcp_ends: Vec<crate::embedding::TcpId>,
    tcp_destroys: Vec<crate::embedding::TcpId>,
    allow_tcp: bool,
    allow_tls_upgrade: bool,
    // Virtual DNS map.
    dns_records: HashMap<String, Vec<crate::embedding::DnsRecord>>,
    // Virtual in-memory FS (canonical POSIX paths).
    fs_entries: HashMap<String, VirtualFsEntry>,
    fs_paths_seen: Vec<String>,
    // Optional page-level SQLite storage (tests `Host::sqlite_open` object-storage hook).
    sqlite_pages: Option<std::sync::Arc<std::sync::Mutex<HashMap<String, Vec<u8>>>>>,
    sqlite_ops: std::sync::Arc<std::sync::Mutex<Vec<(&'static str, u64, usize)>>>,
}

impl VirtualIoHost {
    fn new(modules: &[(&str, &str)]) -> Self {
        let mut map = HashMap::new();
        map.insert("check.js".to_owned(), CHECK.to_owned());
        for &(k, v) in modules {
            map.insert(k.to_owned(), v.to_owned());
        }
        let mut fs_entries = HashMap::new();
        fs_entries.insert("/".to_owned(), VirtualFsEntry { is_dir: true, data: Vec::new() });
        Self {
            state: crate::embedding::State::default(),
            stdout: Vec::new(),
            modules: map,
            cwd: Some("/work".to_owned()),
            tcp_connects: Vec::new(),
            tcp_writes: Vec::new(),
            tcp_tls_upgrades: Vec::new(),
            tcp_ends: Vec::new(),
            tcp_destroys: Vec::new(),
            allow_tcp: true,
            allow_tls_upgrade: true,
            dns_records: HashMap::new(),
            fs_entries,
            fs_paths_seen: Vec::new(),
            sqlite_pages: None,
            sqlite_ops: std::sync::Arc::new(std::sync::Mutex::new(Vec::new())),
        }
    }
}

struct TrackingPageStorage {
    path: String,
    store: std::sync::Arc<std::sync::Mutex<HashMap<String, Vec<u8>>>>,
    ops: std::sync::Arc<std::sync::Mutex<Vec<(&'static str, u64, usize)>>>,
}

impl crate::embedding::SqliteStorage for TrackingPageStorage {
    fn file_size(&mut self) -> Result<u64, crate::embedding::FsError> {
        let map = self.store.lock().unwrap();
        Ok(map.get(&self.path).map_or(0, |v| v.len() as u64))
    }
    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<usize, crate::embedding::FsError> {
        self.ops.lock().unwrap().push(("read", offset, buf.len()));
        let map = self.store.lock().unwrap();
        let Some(data) = map.get(&self.path) else { return Ok(0) };
        let off = offset as usize;
        if off >= data.len() { return Ok(0); }
        let n = (data.len() - off).min(buf.len());
        buf[..n].copy_from_slice(&data[off..off + n]);
        Ok(n)
    }
    fn write_at(&mut self, offset: u64, bytes: &[u8]) -> Result<(), crate::embedding::FsError> {
        self.ops.lock().unwrap().push(("write", offset, bytes.len()));
        let mut map = self.store.lock().unwrap();
        let data = map.entry(self.path.clone()).or_default();
        let off = offset as usize;
        let end = off + bytes.len();
        if end > data.len() { data.resize(end, 0); }
        data[off..end].copy_from_slice(bytes);
        Ok(())
    }
    fn truncate(&mut self, size: u64) -> Result<(), crate::embedding::FsError> {
        self.ops.lock().unwrap().push(("truncate", size, 0));
        let mut map = self.store.lock().unwrap();
        let data = map.entry(self.path.clone()).or_default();
        data.resize(size as usize, 0);
        Ok(())
    }
    fn sync(&mut self) -> Result<(), crate::embedding::FsError> {
        self.ops.lock().unwrap().push(("sync", 0, 0));
        Ok(())
    }
}

impl crate::embedding::Host for VirtualIoHost {
    fn offscript(&self) -> &crate::embedding::State { &self.state }
    fn offscript_mut(&mut self) -> &mut crate::embedding::State { &mut self.state }
    fn runtime_charge(&mut self, _bytes: usize) -> wasmtime::Result<()> { Ok(()) }
    fn cwd(&self) -> Option<String> { self.cwd.clone() }
    fn write_stdio(&mut self, _realm: crate::embedding::RealmId, fd: u32, bytes: &[u8]) -> bool {
        if fd == 1 {
            self.stdout.extend_from_slice(bytes);
            true
        } else {
            false
        }
    }
    fn load_module(
        &mut self,
        _realm: crate::embedding::RealmId,
        _referrer: &str,
        specifier: &str,
        _kind: ModuleKind,
    ) -> ModuleAnswer {
        let name = specifier.trim_start_matches("./");
        match self.modules.get(name) {
            Some(source) => ModuleAnswer::Ready {
                key: format!("file:///app/{name}"),
                url: format!("file:///app/{name}"),
                source: source.clone(),
            },
            None => ModuleAnswer::Failed(format!("Cannot find module {specifier}")),
        }
    }
    fn start_tcp_connect(
        &mut self,
        _realm: crate::embedding::RealmId,
        id: crate::embedding::TcpId,
        request: crate::embedding::TcpConnectRequest,
    ) -> bool {
        if !self.allow_tcp {
            return false;
        }
        self.tcp_connects.push((id, request));
        true
    }
    fn start_tcp_upgrade_tls(
        &mut self,
        _realm: crate::embedding::RealmId,
        id: crate::embedding::TcpId,
        server_name: &str,
    ) -> bool {
        if !self.allow_tls_upgrade {
            return false;
        }
        self.tcp_tls_upgrades.push((id, server_name.to_owned()));
        true
    }
    fn tcp_write(
        &mut self,
        _realm: crate::embedding::RealmId,
        id: crate::embedding::TcpId,
        bytes: &[u8],
    ) -> bool {
        self.tcp_writes.push((id, bytes.to_vec()));
        true
    }
    fn tcp_end(&mut self, _realm: crate::embedding::RealmId, id: crate::embedding::TcpId) {
        self.tcp_ends.push(id);
    }
    fn tcp_destroy(&mut self, _realm: crate::embedding::RealmId, id: crate::embedding::TcpId) {
        self.tcp_destroys.push(id);
    }
    fn dns_lookup(
        &mut self,
        _realm: crate::embedding::RealmId,
        hostname: &str,
        family: u8,
    ) -> Result<Vec<crate::embedding::DnsRecord>, (String, String)> {
        let Some(records) = self.dns_records.get(hostname) else {
            return Err(("ENOTFOUND".into(), format!("getaddrinfo ENOTFOUND {hostname}")));
        };
        let filtered: Vec<_> = records
            .iter()
            .filter(|r| family == 0 || r.family == family)
            .cloned()
            .collect();
        if filtered.is_empty() {
            Err(("ENOTFOUND".into(), format!("getaddrinfo ENOTFOUND {hostname}")))
        } else {
            Ok(filtered)
        }
    }
    fn fs_read_file(
        &mut self,
        _realm: crate::embedding::RealmId,
        path: &str,
    ) -> Result<Vec<u8>, crate::embedding::FsError> {
        self.fs_paths_seen.push(path.to_owned());
        match self.fs_entries.get(path) {
            Some(e) if e.is_dir => Err(crate::embedding::FsError::eisdir(path)),
            Some(e) => Ok(e.data.clone()),
            None => Err(crate::embedding::FsError::enoent(path)),
        }
    }
    fn fs_write_file(
        &mut self,
        _realm: crate::embedding::RealmId,
        path: &str,
        data: &[u8],
        append: bool,
    ) -> Result<(), crate::embedding::FsError> {
        self.fs_paths_seen.push(path.to_owned());
        if let Some(parent) = path.rsplit_once('/').map(|(p, _)| if p.is_empty() { "/" } else { p }) {
            if !self.fs_entries.get(parent).is_some_and(|e| e.is_dir) {
                return Err(crate::embedding::FsError::enoent(path));
            }
        }
        let entry = self.fs_entries.entry(path.to_owned()).or_default();
        if entry.is_dir {
            return Err(crate::embedding::FsError::eisdir(path));
        }
        if append {
            entry.data.extend_from_slice(data);
        } else {
            entry.data = data.to_vec();
        }
        Ok(())
    }
    fn fs_mkdir(
        &mut self,
        _realm: crate::embedding::RealmId,
        path: &str,
        recursive: bool,
    ) -> Result<(), crate::embedding::FsError> {
        self.fs_paths_seen.push(path.to_owned());
        if self.fs_entries.contains_key(path) {
            if recursive && self.fs_entries[path].is_dir {
                return Ok(());
            }
            return Err(crate::embedding::FsError::eexist(path));
        }
        if recursive {
            let mut cur = String::new();
            for part in path.split('/').filter(|s| !s.is_empty()) {
                cur.push('/');
                cur.push_str(part);
                self.fs_entries.entry(cur.clone()).or_insert_with(|| VirtualFsEntry {
                    is_dir: true,
                    data: Vec::new(),
                });
            }
            Ok(())
        } else {
            let parent = path.rsplit_once('/').map(|(p, _)| if p.is_empty() { "/" } else { p }).unwrap_or("/");
            if !self.fs_entries.get(parent).is_some_and(|e| e.is_dir) {
                return Err(crate::embedding::FsError::enoent(path));
            }
            self.fs_entries.insert(path.to_owned(), VirtualFsEntry { is_dir: true, data: Vec::new() });
            Ok(())
        }
    }
    fn fs_readdir(
        &mut self,
        _realm: crate::embedding::RealmId,
        path: &str,
    ) -> Result<Vec<crate::embedding::FsDirEntry>, crate::embedding::FsError> {
        self.fs_paths_seen.push(path.to_owned());
        match self.fs_entries.get(path) {
            None => return Err(crate::embedding::FsError::enoent(path)),
            Some(e) if !e.is_dir => return Err(crate::embedding::FsError::enotdir(path)),
            _ => {}
        }
        let prefix = if path == "/" { "/".to_owned() } else { format!("{path}/") };
        let mut out = Vec::new();
        for (k, v) in &self.fs_entries {
            if let Some(rest) = k.strip_prefix(&prefix) {
                if !rest.is_empty() && !rest.contains('/') {
                    out.push(crate::embedding::FsDirEntry {
                        name: rest.to_owned(),
                        is_file: !v.is_dir,
                        is_directory: v.is_dir,
                        is_symlink: false,
                    });
                }
            }
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }
    fn fs_stat(
        &mut self,
        _realm: crate::embedding::RealmId,
        path: &str,
        _follow_symlinks: bool,
    ) -> Result<crate::embedding::FsMetadata, crate::embedding::FsError> {
        self.fs_paths_seen.push(path.to_owned());
        let Some(e) = self.fs_entries.get(path) else {
            return Err(crate::embedding::FsError::enoent(path));
        };
        Ok(crate::embedding::FsMetadata {
            is_file: !e.is_dir,
            is_directory: e.is_dir,
            is_symlink: false,
            size: e.data.len() as u64,
            mode: if e.is_dir { 0o40755 } else { 0o100644 },
            atime_ms: 1_700_000_000_000.0,
            mtime_ms: 1_700_000_000_000.0,
            ctime_ms: 1_700_000_000_000.0,
            birthtime_ms: 1_700_000_000_000.0,
        })
    }
    fn fs_unlink(
        &mut self,
        _realm: crate::embedding::RealmId,
        path: &str,
    ) -> Result<(), crate::embedding::FsError> {
        match self.fs_entries.get(path) {
            None => Err(crate::embedding::FsError::enoent(path)),
            Some(e) if e.is_dir => Err(crate::embedding::FsError::eisdir(path)),
            Some(_) => {
                self.fs_entries.remove(path);
                Ok(())
            }
        }
    }
    fn fs_rm(
        &mut self,
        _realm: crate::embedding::RealmId,
        path: &str,
        recursive: bool,
        force: bool,
    ) -> Result<(), crate::embedding::FsError> {
        if !self.fs_entries.contains_key(path) {
            return if force { Ok(()) } else { Err(crate::embedding::FsError::enoent(path)) };
        }
        if self.fs_entries[path].is_dir && !recursive {
            return Err(crate::embedding::FsError::eisdir(path));
        }
        let prefix = format!("{path}/");
        self.fs_entries.retain(|k, _| k != path && !k.starts_with(&prefix));
        Ok(())
    }
    fn fs_rename(
        &mut self,
        _realm: crate::embedding::RealmId,
        from: &str,
        to: &str,
    ) -> Result<(), crate::embedding::FsError> {
        let Some(entry) = self.fs_entries.remove(from) else {
            return Err(crate::embedding::FsError::enoent(from));
        };
        self.fs_entries.insert(to.to_owned(), entry);
        Ok(())
    }
    fn fs_realpath(
        &mut self,
        _realm: crate::embedding::RealmId,
        path: &str,
    ) -> Result<String, crate::embedding::FsError> {
        if !self.fs_entries.contains_key(path) {
            return Err(crate::embedding::FsError::enoent(path));
        }
        Ok(path.to_owned())
    }
    fn sqlite_open(
        &mut self,
        _realm: crate::embedding::RealmId,
        path: &str,
        read_only: bool,
    ) -> Option<Result<Box<dyn crate::embedding::SqliteStorage>, crate::embedding::FsError>> {
        let store = self.sqlite_pages.as_ref()?.clone();
        if read_only && !store.lock().unwrap().contains_key(path) {
            return Some(Err(crate::embedding::FsError::enoent(path)));
        }
        Some(Ok(Box::new(TrackingPageStorage {
            path: path.to_owned(),
            store,
            ops: self.sqlite_ops.clone(),
        })))
    }
}

fn start_virtual_io(host: VirtualIoHost) -> (wasmtime::Store<VirtualIoHost>, wasmtime::Instance) {
    let options = node();
    let engine = testing::engine();
    let linked = testing::linked(Variant::Script, options);
    let unit = wasmtime::Module::new(engine, empty_unit(options)).unwrap();
    let mut store = wasmtime::Store::new(engine, host);
    crate::configure_gc_heap(&mut store);
    let mut linker = wasmtime::Linker::<VirtualIoHost>::new(engine);
    crate::embedding::link_page(&mut linker).unwrap();
    linker
        .func_wrap("wasi_snapshot_preview1", "fd_write", |mut caller: wasmtime::Caller<'_, VirtualIoHost>, fd: i32, iovs: i32, count: i32, written: i32| -> wasmtime::Result<i32> {
            let mem = caller.get_export("memory").and_then(wasmtime::Extern::into_memory).unwrap();
            let mut total = 0u32;
            for i in 0..count {
                let base = (iovs + i * 8) as usize;
                let data = mem.data(&caller);
                let ptr = u32::from_le_bytes(data[base..base + 4].try_into().unwrap()) as usize;
                let len = u32::from_le_bytes(data[base + 4..base + 8].try_into().unwrap()) as usize;
                let slice = data[ptr..ptr + len].to_vec();
                if fd == 1 || fd == 2 {
                    caller.data_mut().stdout.extend_from_slice(&slice);
                }
                total += len as u32;
            }
            mem.data_mut(&mut caller)[written as usize..written as usize + 4].copy_from_slice(&total.to_le_bytes());
            Ok(0)
        })
        .unwrap();
    linker
        .func_wrap("wasi_snapshot_preview1", "proc_exit", |_: wasmtime::Caller<'_, VirtualIoHost>, code: i32| -> wasmtime::Result<()> {
            wasmtime::bail!("proc_exit({code})")
        })
        .unwrap();
    linker
        .func_wrap("wasi:io/poll@0.2.1", "poll", |_: wasmtime::Caller<'_, VirtualIoHost>, _: i32, _: i32, _: i32| -> wasmtime::Result<()> {
            Ok(())
        })
        .unwrap();
    linker
        .func_wrap("wasi:clocks/monotonic-clock@0.2.1", "subscribe-duration", |_: wasmtime::Caller<'_, VirtualIoHost>, _: i64| -> wasmtime::Result<i32> {
            wasmtime::bail!("wasi timers unused")
        })
        .unwrap();
    linker
        .func_wrap("wasi_snapshot_preview1", "clock_time_get", |mut caller: wasmtime::Caller<'_, VirtualIoHost>, _: i32, _: i64, out: i32| -> wasmtime::Result<i32> {
            let mem = caller.get_export("memory").and_then(wasmtime::Extern::into_memory).unwrap();
            let ns = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos() as u64;
            mem.data_mut(&mut caller)[out as usize..out as usize + 8].copy_from_slice(&ns.to_le_bytes());
            Ok(0)
        })
        .unwrap();
    linker
        .func_wrap("wasi_snapshot_preview1", "random_get", |mut caller: wasmtime::Caller<'_, VirtualIoHost>, ptr: i32, len: i32| -> wasmtime::Result<i32> {
            let mem = caller.get_export("memory").and_then(wasmtime::Extern::into_memory).unwrap();
            for (i, b) in mem.data_mut(&mut caller)[ptr as usize..(ptr + len) as usize].iter_mut().enumerate() {
                *b = (i as u8).wrapping_mul(31).wrapping_add(7);
            }
            Ok(0)
        })
        .unwrap();
    let (runtime, entry) = units::instantiate(&mut store, &linker, &linked.module, &unit).unwrap();
    crate::web_crypto::enable(&mut store, runtime).unwrap();
    crate::embedding::enable_shared_memory(&mut store, runtime).unwrap();
    crate::dynamic::enable(&mut store, runtime, Variant::Script, options).unwrap();
    let result = entry.get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run").unwrap().call(&mut store, ()).unwrap();
    assert_eq!(result, 0);
    (store, runtime)
}

fn pg_msg(tag: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(5 + payload.len());
    out.push(tag);
    out.extend_from_slice(&((4 + payload.len()) as u32).to_be_bytes());
    out.extend_from_slice(payload);
    out
}

/// Full PostgreSQL v3 binary wire protocol over `node:net.Socket` + STARTTLS
/// upgrade via `node:tls.connect({ socket, servername })`: SSLRequest -> 'S' ->
/// TLS upgrade -> StartupMessage -> AuthenticationOk/ReadyForQuery -> corked
/// Parse+Bind+Describe+Execute+Sync -> RowDescription+DataRow+CommandComplete
/// -> Terminate -> EOF!
#[test]
fn virtual_tcp_postgres_v3_handshake_and_starttls() {
    use crate::embedding::{
        deliver_tcp_connected, deliver_tcp_data, deliver_tcp_eof, deliver_tcp_tls_upgraded,
    };
    let main = format!(
        "import './check.js';\n{}\nfinish('pg v3');",
        r#"
        import net from 'node:net';
        import tls from 'node:tls';
        import { AsyncLocalStorage } from 'node:async_hooks';

        const als = new AsyncLocalStorage();
        const result = await als.run('pg-req-1', () => new Promise((resolve, reject) => {
          const raw = net.connect({ host: 'db.internal', port: 5432, noDelay: true, keepAlive: true });
          const trace = [];
          raw.on('error', reject);
          raw.on('connect', () => {
            trace.push(['connect', als.getStore(), raw.remoteAddress, raw.remotePort]);
            // Send PG v3 SSLRequest: len=8, code=80877103 (0x04d2162f).
            const sslReq = Buffer.alloc(8);
            sslReq.writeInt32BE(8, 0);
            sslReq.writeInt32BE(80877103, 4);
            raw.write(sslReq);
          });
          raw.once('data', (chunk) => {
            trace.push(['ssl-reply', chunk.toString('ascii'), als.getStore()]);
            same('ssl ack', chunk.toString('ascii'), 'S');
            const secure = tls.connect({ socket: raw, servername: 'db.internal' });
            secure.on('error', reject);
            secure.on('secureConnect', () => {
              trace.push(['secure', secure.encrypted, secure.authorized, secure.alpnProtocol, als.getStore()]);
              // Send PG v3 StartupMessage (protocol 3.0 = 196608).
              const params = Buffer.from('user\0postgres\0database\0space\0\0', 'utf8');
              const startup = Buffer.alloc(8 + params.length);
              startup.writeInt32BE(startup.length, 0);
              startup.writeInt32BE(196608, 4);
              params.copy(startup, 8);
              secure.write(startup);
            });

            let rx = Buffer.alloc(0);
            let sentQuery = false;
            const rows = [];
            let commandTag = null;
            secure.on('data', (buf) => {
              rx = Buffer.concat([rx, buf]);
              while (rx.length >= 5) {
                const tag = String.fromCharCode(rx[0]);
                const len = rx.readInt32BE(1);
                if (rx.length < 1 + len) break;
                const payload = rx.subarray(5, 1 + len);
                rx = rx.subarray(1 + len);
                if (tag === 'Z') {
                  if (!sentQuery) {
                    sentQuery = true;
                    // Coalesce Parse + Bind + Execute + Sync using cork/uncork!
                    secure.cork();
                    const pBody = Buffer.from('\0SELECT $1::int AS id, $2::text AS name\0\x00\x00', 'utf8');
                    const parse = Buffer.alloc(5 + pBody.length);
                    parse[0] = 0x50; parse.writeInt32BE(4 + pBody.length, 1); pBody.copy(parse, 5);
                    const bBody = Buffer.from('\0\0\x00\x00\x00\x02\x00\x00\x00\x0242\x00\x00\x00\x09offscript\x00\x00', 'utf8');
                    const bind = Buffer.alloc(5 + bBody.length);
                    bind[0] = 0x42; bind.writeInt32BE(4 + bBody.length, 1); bBody.copy(bind, 5);
                    const exec = Buffer.from([0x45, 0, 0, 0, 9, 0, 0, 0, 0, 0]);
                    const sync = Buffer.from([0x53, 0, 0, 0, 4]);
                    secure.write(parse);
                    secure.write(bind);
                    secure.write(exec);
                    secure.write(sync);
                    secure.uncork();
                  } else {
                    // Send Terminate ('X', len=4) and finish!
                    secure.end(Buffer.from([0x58, 0, 0, 0, 4]));
                  }
                } else if (tag === 'D') {
                  const cols = payload.readInt16BE(0);
                  let off = 2;
                  const row = [];
                  for (let c = 0; c < cols; c++) {
                    const clen = payload.readInt32BE(off);
                    off += 4;
                    row.push(payload.subarray(off, off + clen).toString('utf8'));
                    off += clen;
                  }
                  rows.push(row);
                } else if (tag === 'C') {
                  commandTag = payload.subarray(0, payload.length - 1).toString('utf8');
                }
              }
            });
            secure.on('end', () => {
              trace.push(['end', als.getStore()]);
              resolve({ trace, rows, commandTag, bytesRead: secure.bytesRead, bytesWritten: secure.bytesWritten });
            });
          });
        }));
        same('rows', result.rows, [['42', 'offscript']]);
        same('commandTag', result.commandTag, 'SELECT 1');
        same('trace', result.trace, [
          ['connect', 'pg-req-1', '10.0.0.5', 5432],
          ['ssl-reply', 'S', 'pg-req-1'],
          ['secure', true, true, 'postgresql', 'pg-req-1'],
          ['end', 'pg-req-1'],
        ]);
        check('byte counters', result.bytesRead > 0 && result.bytesWritten > 0);
        "#
    );
    let host = VirtualIoHost::new(&[("main.js", &main)]);
    let (mut store, runtime) = start_virtual_io(host);
    let mut outcome = match crate::embedding::import_module(&mut store, runtime, "./main.js").unwrap() {
        ModuleEntry::Evaluated => Some(Ok(())),
        ModuleEntry::Threw(e) => Some(Err(e)),
        ModuleEntry::Pending => None,
    };
    let drain = runtime.get_typed_func::<(), ()>(&mut store, "func/fs_promise_drain").unwrap();
    let mut stage = 0u8;
    let mut active_id = None;
    let mut steps = 0;
    while outcome.is_none() {
        steps += 1;
        assert!(steps < 20, "PG handshake stalled at stage {stage}");
        let connects = std::mem::take(&mut store.data_mut().tcp_connects);
        for (id, req) in connects {
            assert_eq!(req.host, "db.internal");
            assert_eq!(req.port, 5432);
            assert_eq!(req.tls_server_name, None);
            active_id = Some(id);
            assert!(deliver_tcp_connected(&mut store, id, Some(("127.0.0.1", 51000)), Some(("10.0.0.5", 5432))).unwrap());
        }
        let upgrades = std::mem::take(&mut store.data_mut().tcp_tls_upgrades);
        for (id, sni) in upgrades {
            assert_eq!(sni, "db.internal");
            assert!(deliver_tcp_tls_upgraded(&mut store, id, Some("postgresql")).unwrap());
        }
        let writes = std::mem::take(&mut store.data_mut().tcp_writes);
        for (id, bytes) in writes {
            if stage == 0 && bytes == [0, 0, 0, 8, 4, 210, 22, 47] {
                stage = 1;
                assert!(deliver_tcp_data(&mut store, id, b"S").unwrap());
            } else if stage == 1 && bytes.len() >= 8 && u32::from_be_bytes(bytes[4..8].try_into().unwrap()) == 196608 {
                stage = 2;
                let mut reply = Vec::new();
                reply.extend(pg_msg(b'R', &0u32.to_be_bytes()));
                reply.extend(pg_msg(b'S', b"server_version\016.0\0"));
                reply.extend(pg_msg(b'K', &[0, 0, 0, 1, 0, 0, 0, 2]));
                reply.extend(pg_msg(b'Z', b"I"));
                assert!(deliver_tcp_data(&mut store, id, &reply).unwrap());
            } else if stage == 2 && bytes.first() == Some(&b'P') {
                // Verify cork() coalesced Parse + Bind + Execute + Sync into ONE write!
                assert!(bytes.contains(&b'B') && bytes.contains(&b'E') && bytes.ends_with(&[b'S', 0, 0, 0, 4]));
                stage = 3;
                let mut reply = Vec::new();
                reply.extend(pg_msg(b'1', &[]));
                reply.extend(pg_msg(b'2', &[]));
                // DataRow: 2 cols: "42" and "offscript"
                let mut row = Vec::new();
                row.extend_from_slice(&2i16.to_be_bytes());
                row.extend_from_slice(&2i32.to_be_bytes());
                row.extend_from_slice(b"42");
                row.extend_from_slice(&9i32.to_be_bytes());
                row.extend_from_slice(b"offscript");
                reply.extend(pg_msg(b'D', &row));
                reply.extend(pg_msg(b'C', b"SELECT 1\0"));
                reply.extend(pg_msg(b'Z', b"I"));
                assert!(deliver_tcp_data(&mut store, id, &reply).unwrap());
            } else if stage == 3 && bytes == [b'X', 0, 0, 0, 4] {
                stage = 4;
                assert!(deliver_tcp_eof(&mut store, id).unwrap());
            }
        }
        drain.call(&mut store, ()).unwrap();
        if let Some((_, res)) = crate::embedding::settled_module_entries(&mut store, runtime).unwrap().into_iter().next() {
            outcome = Some(res);
        }
    }
    let output = String::from_utf8_lossy(&store.data().stdout).into_owned();
    if let Some(Err(err)) = outcome {
        panic!("pg v3 failed: {err}\noutput: {output}");
    }
    assert!(output.contains("PASS pg v3\n"), "{output}");
    assert_eq!(stage, 4);
    assert!(active_id.is_some());
}

/// Direct TLS, error delivery, socket retirement, DNS lookup, and virtual FS
/// (sync, callback async, promises, streams + gzip pipeline, path traversal).
#[test]
fn virtual_dns_fs_and_tls_lifecycle() {
    use crate::embedding::{
        DnsRecord, deliver_tcp_connected, deliver_tcp_data, deliver_tcp_error, retire_tcp_sockets,
    };
    let main = format!(
        "import './check.js';\n{}\nfinish('m4 io');",
        r#"
        import tls from 'node:tls';
        import dns from 'node:dns';
        import dnsP from 'node:dns/promises';
        import fs from 'node:fs';
        import fsp from 'node:fs/promises';
        import zlib from 'node:zlib';
        import { pipeline } from 'node:stream/promises';

        // 1. Virtual DNS
        const one = await dnsP.lookup('api.space');
        same('dns one', one, { address: '10.1.2.3', family: 4 });
        const all = await dnsP.lookup('api.space', { all: true });
        same('dns all', all, [{ address: '10.1.2.3', family: 4 }, { address: 'fd00::1', family: 6 }]);
        const v6 = await dnsP.lookup('api.space', 6);
        same('dns v6', v6, { address: 'fd00::1', family: 6 });
        const cbRes = await new Promise((resolve, reject) => {
          dns.lookup('api.space', 4, (err, addr, fam) => err ? reject(err) : resolve([addr, fam]));
        });
        same('dns cb', cbRes, ['10.1.2.3', 4]);

        // 2. Virtual FS (sync, callback, promises, path normalization & URL paths)
        fs.mkdirSync('nested/sub', { recursive: true });
        fs.writeFileSync('nested/sub/hello.txt', 'hello ');
        fs.appendFileSync('nested/sub/hello.txt', 'world');
        same('read utf8', fs.readFileSync('/work/nested/sub/hello.txt', 'utf8'), 'hello world');
        same('read traversal normalized', fs.readFileSync('/work/nested/sub/../../nested/./sub/hello.txt', 'utf8'), 'hello world');
        same('read file URL', fs.readFileSync(new URL('file:///work/nested/sub/hello.txt'), 'utf8'), 'hello world');
        same('exists', [fs.existsSync('/work/nested/sub/hello.txt'), fs.existsSync('/work/nope')], [true, false]);
        const st = fs.statSync('nested/sub/hello.txt');
        same('stat', [st.isFile(), st.isDirectory(), st.size], [true, false, 11]);
        same('stat missing no-throw', fs.statSync('/missing', { throwIfNoEntry: false }), undefined);
        const entries = fs.readdirSync('/work/nested', { withFileTypes: true });
        same('readdir dirent', entries.map((d) => [d.name, d.isDirectory(), d.isFile()]), [['sub', true, false]]);

        await fsp.copyFile('/work/nested/sub/hello.txt', '/work/nested/sub/copy.txt');
        let exclCode = null;
        try { fs.copyFileSync('/work/nested/sub/hello.txt', '/work/nested/sub/copy.txt', fs.constants.COPYFILE_EXCL); }
        catch (e) { exclCode = e.code; }
        same('copy excl', exclCode, 'EEXIST');
        await fsp.rename('/work/nested/sub/copy.txt', '/work/nested/sub/moved.txt');
        same('realpath', await fsp.realpath('/work/nested/../nested/sub/moved.txt'), '/work/nested/sub/moved.txt');
        await fsp.unlink('/work/nested/sub/moved.txt');
        same('unlinked', fs.existsSync('/work/nested/sub/moved.txt'), false);

        // 3. FS streams piped through node:zlib Transform!
        await pipeline(
          fs.createReadStream('/work/nested/sub/hello.txt', { highWaterMark: 4 }),
          zlib.createGzip(),
          fs.createWriteStream('/work/nested/sub/hello.txt.gz'),
        );
        const outChunks = [];
        await pipeline(
          fs.createReadStream('/work/nested/sub/hello.txt.gz', { highWaterMark: 8 }),
          zlib.createGunzip(),
          async function* (src) {
            for await (const c of src) outChunks.push(c);
          },
        );
        same('fs+zlib pipeline', Buffer.concat(outChunks).toString('utf8'), 'hello world');

        await fsp.rm('/work/nested', { recursive: true, force: true });
        same('rm recursive', fs.existsSync('/work/nested'), false);

        // 4. Direct TLS + deliver_tcp_error
        const tlsData = await new Promise((resolve, reject) => {
          const s = tls.connect({ host: 'tls.space', port: 443, servername: 'tls.space' });
          let got = '';
          s.on('secureConnect', () => s.write('PING'));
          s.on('data', (c) => { got += c.toString('utf8'); });
          s.on('error', (err) => resolve({ got, code: err.code }));
        });
        same('direct tls + error', tlsData, { got: 'PONG', code: 'ECONNRESET' });
        "#
    );
    let mut host = VirtualIoHost::new(&[("main.js", &main)]);
    host.fs_entries.insert("/work".to_owned(), VirtualFsEntry { is_dir: true, data: Vec::new() });
    host.dns_records.insert(
        "api.space".to_owned(),
        vec![
            DnsRecord { address: "10.1.2.3".to_owned(), family: 4 },
            DnsRecord { address: "fd00::1".to_owned(), family: 6 },
        ],
    );
    let (mut store, runtime) = start_virtual_io(host);
    let mut outcome = match crate::embedding::import_module(&mut store, runtime, "./main.js").unwrap() {
        ModuleEntry::Evaluated => Some(Ok(())),
        ModuleEntry::Threw(e) => Some(Err(e)),
        ModuleEntry::Pending => None,
    };
    let drain = runtime.get_typed_func::<(), ()>(&mut store, "func/fs_promise_drain").unwrap();
    let mut steps = 0;
    while outcome.is_none() {
        steps += 1;
        assert!(steps < 20, "m4 io stalled");
        for (id, req) in std::mem::take(&mut store.data_mut().tcp_connects) {
            assert_eq!(req.host, "tls.space");
            assert_eq!(req.port, 443);
            assert_eq!(req.tls_server_name.as_deref(), Some("tls.space"));
            assert!(deliver_tcp_connected(&mut store, id, None, Some(("10.9.9.9", 443))).unwrap());
        }
        for (id, bytes) in std::mem::take(&mut store.data_mut().tcp_writes) {
            assert_eq!(bytes, b"PING");
            assert!(deliver_tcp_data(&mut store, id, b"PONG").unwrap());
            assert!(deliver_tcp_error(&mut store, id, "ECONNRESET", "peer reset").unwrap());
        }
        drain.call(&mut store, ()).unwrap();
        if let Some((_, res)) = crate::embedding::settled_module_entries(&mut store, runtime).unwrap().into_iter().next() {
            outcome = Some(res);
        }
    }
    // Verify no leaked sockets remain after error & retire is idempotent.
    assert_eq!(retire_tcp_sockets(&mut store, 0).unwrap(), 0);
    // Verify host NEVER saw an unnormalized `..` path!
    assert!(store.data().fs_paths_seen.iter().all(|p| !p.contains("..")));
    let output = String::from_utf8_lossy(&store.data().stdout).into_owned();
    if let Some(Err(err)) = outcome {
        panic!("m4 io failed: {err}\noutput: {output}");
    }
    assert!(output.contains("PASS m4 io\n"), "{output}");
}

#[test]
fn vm_compile_function_in_current_realm() {
    pass("vm.compileFunction", r#"
        import { createRequire } from 'node:module';
        import { compileFunction } from 'node:vm';
        check('same compiler', createRequire(import.meta.url)('vm').compileFunction === compileFunction);
        globalThis.Function = () => { throw new Error('replaced constructor'); };
        const manifest = {};
        const fn = compileFunction('globalThis.answer = process.env.n; return 42;',
            ['globalThis', 'process'], { filename: 'manifest.js' });
        same('no eager execution', manifest, {});
        same('call', fn(manifest, {env: {n: 7}}), 42);
        same('parameters', [fn.length, fn.name, manifest.answer, globalThis.answer], [2, '', 7, undefined]);
        check('current realm', compileFunction('return globalThis')() === globalThis);
        for (const options of [{parsingContext: {}}, Object.create({contextExtensions: []}),
            {cachedData: []}, {importModuleDynamically() {}}]) {
          let code;
          try { compileFunction('return 0', [], options); } catch (e) { code = e.code; }
          same('unsupported options', code, 'ERR_NOT_IMPLEMENTED');
        }
        for (const params of [['x,y'], ['x = 1'], [0]]) {
          let rejected = false;
          try { compileFunction('', params); } catch (e) { rejected = e instanceof TypeError; }
          check('parameter rejected', rejected);
        }
    "#);
}

#[test]
fn vm_compile_function_respects_host_policy() {
    pass_on(node(), "vm policy", r#"
        import { compileFunction } from 'node:vm';
        let denied = false;
        try { compileFunction('return 42'); } catch { denied = true; }
        check('compilation denied', denied);
    "#, &[], |host| {
        host.compilation_policy = Some(Box::new(|_, kind| {
            !matches!(kind, Some(crate::units::DynamicKind::Function))
        }));
    });
}

#[test]
fn inspector_reports_no_active_debugger() {
    pass(
        "inspector",
        r#"
        import inspector, { url } from 'node:inspector';
        import { createRequire } from 'node:module';
        same('builtin', createRequire(import.meta.url)('inspector'), inspector);
        same('process builtin', process.getBuiltinModule('node:inspector'), inspector);
        same('url', url(), undefined);
        same('close', inspector.close(), undefined);
        for (const call of [inspector.open, inspector.waitForDebugger, () => new inspector.Session()]) {
          let code;
          try { call(); } catch (error) { code = error.code; }
          same('disabled', code, 'ERR_INSPECTOR_NOT_AVAILABLE');
        }
        "#,
    );
}

#[test]
fn performance_globals_share_the_perf_hooks_timeline() {
    pass(
        "global user timing",
        r#"
        // This is the first statement in some server entrypoints. No
        // perf_hooks import should be needed to start recording marks.
        const mark = performance.mark('boot', { startTime: 1 });
        check('mark', mark instanceof PerformanceMark && mark instanceof PerformanceEntry);
        check('performance', performance instanceof Performance && performance instanceof EventTarget);
        const hooks = await import('node:perf_hooks');
        same('identity', hooks.performance, performance);
        same('observer identity', hooks.PerformanceObserver, PerformanceObserver);
        same('constructor', hooks.Performance, Performance);
        same('same entries', hooks.performance.getEntriesByName('boot')[0], mark);
        const observer = new PerformanceObserver(() => {});
        observer.observe({ type: 'measure' });
        const span = hooks.performance.measure('startup', { start: 'boot', end: 11 });
        same('duration', span.duration, 10);
        same('observer', observer.takeRecords()[0], span);
        observer.disconnect();
        same('end and duration', performance.measure('startup', { end: 8, duration: 3 }).startTime, 5);
        performance.clearMeasures('startup');
        hooks.performance.clearMarks();
        same('clear', performance.getEntries().length, 0);
        check('clock intact', performance.now() >= 0 && performance.timeOrigin > 0);
        "#,
    );
}

#[test]
fn os_perf_hooks_constants_and_module() {
    pass(
        "os+perf+constants+module",
        r#"
        import os from 'node:os';
        import perfHooks, { performance, PerformanceObserver } from 'node:perf_hooks';
        import constants from 'node:constants';
        import mod, { createRequire, isBuiltin, builtinModules } from 'node:module';

        // os
        same('os.EOL', os.EOL, '\n');
        same('os.platform', os.platform(), 'linux');
        same('os.type', os.type(), 'Linux');
        same('os.arch', typeof os.arch(), 'string');
        same('os.endianness', os.endianness(), 'LE');
        same('os.tmpdir', os.tmpdir(), '/tmp');
        same('os.homedir', os.homedir(), '/');
        same('os.hostname', os.hostname(), 'offscript');
        same('os.userInfo', os.userInfo().username, 'user');
        check('os.cpus', Array.isArray(os.cpus()) && os.cpus().length >= 1);
        check('os.availableParallelism', os.availableParallelism() >= 1);
        check('os.constants.errno.ENOENT', typeof os.constants.errno.ENOENT === 'number');
        same('os.networkInterfaces', typeof os.networkInterfaces(), 'object');

        // perf_hooks
        check('performance.now', typeof performance.now() === 'number' && performance.now() >= 0);
        check('performance.timeOrigin', typeof performance.timeOrigin === 'number');
        performance.mark('m5-a');
        performance.mark('m5-b');
        const m = performance.measure('m5-ab', 'm5-a', 'm5-b');
        same('measure name', m.name, 'm5-ab');
        same('measure entryType', m.entryType, 'measure');
        check('getEntriesByName', performance.getEntriesByName('m5-ab').length >= 1);
        const observed = [];
        const obs = new PerformanceObserver((list) => {
          for (const e of list.getEntries()) observed.push(e.name);
        });
        obs.observe({ entryTypes: ['mark'] });
        performance.mark('m5-c');
        await new Promise((r) => setTimeout(r, 0));
        check('PerformanceObserver saw m5-c', observed.includes('m5-c'));
        obs.disconnect();
        check('perfHooks.constants', typeof perfHooks.constants.NODE_PERFORMANCE_GC_MAJOR === 'number');

        // constants
        check('constants.ENOENT', typeof constants.ENOENT === 'number');
        check('constants.O_RDONLY', typeof constants.O_RDONLY === 'number');
        check('constants.S_IFREG', typeof constants.S_IFREG === 'number');

        // module
        check('builtinModules includes os', builtinModules.includes('os') && builtinModules.includes('crypto'));
        same('isBuiltin node:fs', isBuiltin('node:fs'), true);
        same('isBuiltin crypto', isBuiltin('crypto'), true);
        same('isBuiltin bogus', isBuiltin('not-a-real-builtin'), false);
        const req = createRequire(import.meta.url);
        const reqOs = req('os');
        same('createRequire os', reqOs.EOL, '\n');
        const reqCrypto = req('node:crypto');
        same('createRequire crypto sha256', reqCrypto.createHash('sha256').update('abc').digest('hex'),
          'ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad');
        const reqPath = req('path');
        same('createRequire path.join', reqPath.join('/a', 'b', '..', 'c'), '/a/c');
        const reqBuf = req('buffer');
        same('createRequire buffer', reqBuf.Buffer.from('hi').toString('hex'), '6869');
        const reqStream = req('stream');
        check('createRequire stream.Readable', typeof reqStream.Readable === 'function');
        const reqUtil = req('util');
        same('createRequire util.format', reqUtil.format('%s:%d', 'x', 7), 'x:7');
        const reqEvents = req('events');
        check('createRequire events is EE fn', typeof reqEvents === 'function' && typeof reqEvents.EventEmitter === 'function');
        let errCode = null;
        try { req('./nonexistent'); } catch (e) { errCode = e.code; }
        same('createRequire unknown throws MODULE_NOT_FOUND', errCode, 'MODULE_NOT_FOUND');
        same('mod.createRequire === createRequire', mod.createRequire, createRequire);
        "#,
    );
}

/// Regression for node-postgres (`pg`): `pg` attaches its `'close'` listener
/// to the raw `net.Socket` before calling `tls.connect({ socket })` for
/// STARTTLS, and awaits that `'close'` event during `client.end()`. Closing
/// the upgraded `TLSSocket` must propagate `'close'` to the adopted parent
/// socket (and destroying the parent must tear down the `TLSSocket`).
#[test]
fn starttls_close_propagates_to_parent_socket() {
    use crate::embedding::{
        deliver_tcp_connected, deliver_tcp_data, deliver_tcp_eof, deliver_tcp_tls_upgraded,
        set_shared_memory_can_block,
    };
    let main = format!(
        "import './check.js';\n{}\nfinish('starttls close');",
        r#"
        import net from 'node:net';
        import tls from 'node:tls';

        // Case 1: TLSSocket finishes (end + peer EOF) -> parent net.Socket emits 'close'.
        const events1 = await new Promise((resolve, reject) => {
          const ev = [];
          const raw = net.connect({ host: 'db.local', port: 5432 });
          raw.on('error', reject);
          raw.on('close', () => { ev.push('raw:close'); resolve(ev); });
          raw.once('connect', () => raw.write('SSL'));
          raw.once('data', () => {
            const sec = tls.connect({ socket: raw, servername: 'db.local' });
            sec.on('error', reject);
            sec.on('close', () => ev.push('tls:close'));
            sec.once('secureConnect', () => {
              sec.write('BYE', () => sec.end());
            });
            sec.resume();
          });
        });
        check('tls closed and parent closed', events1.includes('tls:close') && events1.includes('raw:close'));

        // Case 2: Destroying raw parent socket while TLS is active tears down TLSSocket too.
        const events2 = await new Promise((resolve, reject) => {
          const ev = [];
          const raw = net.connect({ host: 'db.local', port: 5432 });
          raw.on('error', reject);
          raw.once('connect', () => raw.write('SSL'));
          raw.once('data', () => {
            const sec = tls.connect({ socket: raw, servername: 'db.local' });
            sec.on('error', reject);
            sec.on('close', () => { ev.push('tls:close'); resolve(ev); });
            sec.once('secureConnect', () => raw.destroy());
          });
        });
        same('parent destroy closes tls', events2, ['tls:close']);
        "#
    );
    let host = VirtualIoHost::new(&[("main.js", &main)]);
    let (mut store, runtime) = start_virtual_io(host);
    set_shared_memory_can_block(&mut store, false);
    let mut outcome = match crate::embedding::import_module(&mut store, runtime, "./main.js").unwrap() {
        ModuleEntry::Evaluated => Some(Ok(())),
        ModuleEntry::Threw(e) => Some(Err(e)),
        ModuleEntry::Pending => None,
    };
    let drain = runtime.get_typed_func::<(), ()>(&mut store, "func/fs_promise_drain").unwrap();
    let mut steps = 0;
    while outcome.is_none() {
        steps += 1;
        assert!(steps < 50, "starttls close test stalled");
        for (id, _) in std::mem::take(&mut store.data_mut().tcp_connects) {
            assert!(deliver_tcp_connected(&mut store, id, None, Some(("10.0.0.5", 5432))).unwrap());
        }
        for (id, _) in std::mem::take(&mut store.data_mut().tcp_tls_upgrades) {
            assert!(deliver_tcp_tls_upgraded(&mut store, id, Some("postgresql")).unwrap());
        }
        for (id, bytes) in std::mem::take(&mut store.data_mut().tcp_writes) {
            if bytes == b"SSL" {
                assert!(deliver_tcp_data(&mut store, id, b"S").unwrap());
            } else if bytes == b"BYE" {
                assert!(deliver_tcp_eof(&mut store, id).unwrap());
            }
        }
        drain.call(&mut store, ()).unwrap();
        if let Some((_, res)) = crate::embedding::settled_module_entries(&mut store, runtime).unwrap().into_iter().next() {
            outcome = Some(res);
        }
    }
    let output = String::from_utf8_lossy(&store.data().stdout).into_owned();
    if let Some(Err(err)) = outcome {
        panic!("starttls close failed: {err}\noutput: {output}");
    }
    assert!(output.contains("PASS starttls close\n"), "{output}");
}

/// Regression for Stripe's default `NodeHttpClient`: setting an 80-second
/// request timeout (`req.setTimeout(80000, cb)`) in a non-blocking host
/// (`set_shared_memory_can_block(&mut store, false)`) must not stall
/// `import_module` / `fs_promise_drain` before `Host::start_fetch` is served.
#[test]
fn https_request_with_long_timeout_in_nonblocking_host() {
    use crate::embedding::{FetchReply, deliver_fetch, set_shared_memory_can_block};
    let main = format!(
        "import './check.js';\n{}\nfinish('https long timeout');",
        r#"
        import https from 'node:https';
        const body = await new Promise((resolve, reject) => {
          const req = https.request({
            host: 'api.example.test',
            port: 443,
            path: '/v1/ping',
            method: 'POST',
            headers: { 'content-type': 'application/json' },
          }, (res) => {
            let chunks = '';
            res.setEncoding('utf8');
            res.on('data', (c) => { chunks += c; });
            res.on('end', () => resolve({ status: res.statusCode, body: chunks }));
          });
          req.setTimeout(80000, () => req.destroy(new Error('unexpected timeout')));
          req.on('error', reject);
          req.write('{"ping":true}');
          req.end();
        });
        same('https reply', body, { status: 200, body: '{"pong":true}' });
        "#
    );
    let mut page = Page::new(http_options(), &[("main.js", main.as_str())], |host| {
        host.fetch_probe = Some(crate::host_fetch::Probe { limit: 1 << 20, ..Default::default() });
    });
    set_shared_memory_can_block(&mut page.store, false);
    let mut outcome = match page.import("./main.js") {
        ModuleEntry::Evaluated => Some(Ok(())),
        ModuleEntry::Threw(error) => Some(Err(error)),
        ModuleEntry::Pending => None,
    };
    let drain = page.runtime.get_typed_func::<(), ()>(&mut page.store, "func/fs_promise_drain").unwrap();
    let mut steps = 0;
    while outcome.is_none() {
        steps += 1;
        assert!(steps < 20, "https long timeout stalled");
        let starts = std::mem::take(&mut page.store.data_mut().fetch_probe.as_mut().unwrap().starts);
        for (_, id, req) in starts {
            assert_eq!(req.method, "POST");
            assert_eq!(req.url, "https://api.example.test/v1/ping");
            let reply = FetchReply::Complete(
                fetch_head(200, &[("content-type", "application/json")]),
                Some(br#"{"pong":true}"#),
            );
            assert!(deliver_fetch(&mut page.store, id, reply).unwrap());
        }
        drain.call(&mut page.store, ()).unwrap();
        if let Some((_, res)) = crate::embedding::settled_module_entries(&mut page.store, page.runtime).unwrap().into_iter().next() {
            outcome = Some(res);
        }
    }
    let output = page.output();
    if let Some(Err(err)) = outcome {
        panic!("https long timeout failed: {err}\noutput: {output}");
    }
    assert!(output.contains("PASS https long timeout\n"), "{output}");
}

/// Security audit regressions: crypto key/document size caps, KDF bounds,
/// zlib decompression bomb protection, and virtual FS path normalization.
#[test]
fn security_crypto_zlib_and_fs_bounds() {
    // 1. Rust-side virtual path canonicalization invariants.
    use crate::node_compat::io_host::normalize_virtual_path;
    assert_eq!(normalize_virtual_path("/a/b/../c").unwrap(), "/a/c");
    assert_eq!(normalize_virtual_path("/../../../../etc/passwd").unwrap(), "/etc/passwd");
    assert_eq!(normalize_virtual_path("///foo//./bar///").unwrap(), "/foo/bar");
    assert_eq!(normalize_virtual_path("/").unwrap(), "/");
    assert_eq!(normalize_virtual_path("").unwrap_err().code, "ENOENT");
    assert_eq!(normalize_virtual_path("/bad\0path").unwrap_err().code, "EINVAL");
    assert_eq!(normalize_virtual_path(&"a".repeat(5000)).unwrap_err().code, "ENAMETOOLONG");

    // 2. Guest-side crypto & zlib bounds.
    pass(
        "security bounds",
        r#"
        import crypto from 'node:crypto';
        import zlib from 'node:zlib';

        // Oversize secret key (> 1 MiB) rejected cleanly.
        let secretErr = null;
        try { crypto.createSecretKey(Buffer.alloc((1 << 20) + 1)); }
        catch (e) { secretErr = e.code; }
        same('oversize secret key', secretErr, 'ERR_OUT_OF_RANGE');

        // Oversize key document (> 1 MiB) rejected cleanly before copy.
        let docErr = null;
        try { crypto.createPublicKey({ key: Buffer.alloc((1 << 20) + 1), format: 'der', type: 'spki' }); }
        catch (e) { docErr = e.code; }
        same('oversize key doc', docErr, 'ERR_OUT_OF_RANGE');

        // PBKDF2 excessive iterations rejected cleanly.
        let pbkdfErr = null;
        try { crypto.pbkdf2Sync('pw', 'salt', 20_000_000, 32, 'sha256'); }
        catch (e) { pbkdfErr = e.code; }
        check('excessive pbkdf2 rejected', pbkdfErr !== null);

        // scrypt excessive memory rejected cleanly.
        let scryptErr = null;
        try { crypto.scryptSync('pw', 'salt', 32, { N: 1 << 20, r: 8, p: 1 }); }
        catch (e) { scryptErr = e.code; }
        same('excessive scrypt rejected', scryptErr, 'ERR_CRYPTO_INVALID_SCRYPT_PARAMS');

        // timingSafeEqual rejects mismatched lengths.
        let tseErr = null;
        try { crypto.timingSafeEqual(Buffer.from('ab'), Buffer.from('abc')); }
        catch (e) { tseErr = e.code; }
        same('timingSafeEqual length mismatch', tseErr, 'ERR_CRYPTO_TIMING_SAFE_EQUAL_LENGTH');

        // Zlib decompression bomb (gzip of 1 MiB zeros -> tiny payload -> maxOutputLength=4096).
        const bomb = zlib.gzipSync(Buffer.alloc(1 << 20));
        check('bomb is tiny', bomb.length < 4096);
        let bombErr = null;
        try { zlib.gunzipSync(bomb, { maxOutputLength: 4096 }); }
        catch (e) { bombErr = e.code; }
        same('gzip bomb stopped', bombErr, 'ERR_BUFFER_TOO_LARGE');

        // Brotli decompression bomb stopped too.
        const brBomb = zlib.brotliCompressSync(Buffer.alloc(1 << 20));
        check('br bomb is tiny', brBomb.length < 4096);
        let brErr = null;
        try { zlib.brotliDecompressSync(brBomb, { maxOutputLength: 4096 }); }
        catch (e) { brErr = e.code; }
        same('brotli bomb stopped', brErr, 'ERR_BUFFER_TOO_LARGE');
        "#,
    );
}

/// Security regression: if a guest TCP 'data' callback throws an uncaught
/// exception during `deliver_tcp_data`, the host must still drop the socket
/// root and invoke `Host::tcp_destroy` so OS sockets are never leaked; and
/// `retire_tcp_sockets` tears down all open sockets for the realm.
#[test]
fn security_tcp_destroys_on_callback_error_and_retire() {
    use crate::embedding::{
        deliver_tcp_connected, deliver_tcp_data, retire_tcp_sockets, set_shared_memory_can_block,
    };
    let main = r#"
        import net from 'node:net';
        const s1 = net.connect({ host: 'one.local', port: 5432 });
        s1.on('data', () => { throw new Error('boom-in-data'); });
        const s2 = net.connect({ host: 'two.local', port: 5432 });
        s2.on('error', () => {});
        const s3 = net.connect({ host: 'three.local', port: 5432 });
        s3.on('error', () => {});
        globalThis.__sockets = [s1, s2, s3];
    "#;
    let host = VirtualIoHost::new(&[("main.js", main)]);
    let (mut store, runtime) = start_virtual_io(host);
    set_shared_memory_can_block(&mut store, false);
    assert_eq!(
        crate::embedding::import_module(&mut store, runtime, "./main.js").unwrap(),
        ModuleEntry::Evaluated
    );
    let connects = std::mem::take(&mut store.data_mut().tcp_connects);
    assert_eq!(connects.len(), 3);
    let id1 = connects[0].0;
    let id2 = connects[1].0;
    let id3 = connects[2].0;
    assert!(deliver_tcp_connected(&mut store, id1, None, Some(("10.0.0.1", 5432))).unwrap());
    assert!(deliver_tcp_connected(&mut store, id2, None, Some(("10.0.0.2", 5432))).unwrap());
    assert!(deliver_tcp_connected(&mut store, id3, None, Some(("10.0.0.3", 5432))).unwrap());
    // Guest callback throws synchronously during deliver_tcp_data:
    let err = deliver_tcp_data(&mut store, id1, b"trigger");
    assert!(err.is_err(), "expected uncaught callback error");
    // Host::tcp_destroy MUST have been called for id1 even on callback trap!
    assert!(store.data().tcp_destroys.contains(&id1), "id1 leaked without tcp_destroy");
    // Subsequent delivery to id1 returns false (root already dropped).
    assert!(!deliver_tcp_data(&mut store, id1, b"after").unwrap());
    // Retiring realm 0 cleans up both remaining sockets (id2 and id3).
    assert_eq!(retire_tcp_sockets(&mut store, 0).unwrap(), 2);
    assert!(store.data().tcp_destroys.contains(&id2));
    assert!(store.data().tcp_destroys.contains(&id3));
    assert_eq!(retire_tcp_sockets(&mut store, 0).unwrap(), 0);
}

#[test]
fn crypto_rsa_encrypt_decrypt_and_aes_kw() {
    pass(
        "rsa crypt + aeskw",
        r#"
        import crypto, {
          publicEncrypt, privateDecrypt, privateEncrypt, publicDecrypt,
          getCipherInfo, getCiphers, randomUUIDv7, constants,
        } from 'node:crypto';

        // 1. RSA-OAEP (default sha1, sha256, sha384, sha512, custom oaepLabel) & PKCS1 v1.5
        const { publicKey, privateKey } = crypto.generateKeyPairSync('rsa', { modulusLength: 2048 });
        const msg = Buffer.from('hello jose v5 rsaes!');

        const ctDefault = publicEncrypt(publicKey, msg);
        same('oaep default', privateDecrypt(privateKey, ctDefault).toString('utf8'), 'hello jose v5 rsaes!');

        for (const oaepHash of ['sha1', 'sha256', 'sha384', 'sha512']) {
          const ct = publicEncrypt({ key: publicKey, padding: constants.RSA_PKCS1_OAEP_PADDING, oaepHash }, msg);
          const pt = privateDecrypt({ key: privateKey, padding: constants.RSA_PKCS1_OAEP_PADDING, oaepHash }, ct);
          same(`oaep ${oaepHash}`, pt.toString('utf8'), 'hello jose v5 rsaes!');
        }

        const label = Buffer.from('custom-label');
        const ctLabel = publicEncrypt({ key: publicKey, oaepHash: 'sha256', oaepLabel: label }, msg);
        same('oaep label ok', privateDecrypt({ key: privateKey, oaepHash: 'sha256', oaepLabel: label }, ctLabel).toString('utf8'), 'hello jose v5 rsaes!');
        let badLabelThrew = false;
        try { privateDecrypt({ key: privateKey, oaepHash: 'sha256', oaepLabel: Buffer.from('wrong') }, ctLabel); }
        catch { badLabelThrew = true; }
        same('oaep wrong label throws', badLabelThrew, true);

        const ctPkcs1 = publicEncrypt({ key: publicKey, padding: constants.RSA_PKCS1_PADDING }, msg);
        same('pkcs1', privateDecrypt({ key: privateKey, padding: constants.RSA_PKCS1_PADDING }, ctPkcs1).toString('utf8'), 'hello jose v5 rsaes!');

        // 2. privateEncrypt / publicDecrypt (PKCS1 v1.5 block type 1)
        const signed = privateEncrypt(privateKey, msg);
        same('privEnc->pubDec', publicDecrypt(publicKey, signed).toString('utf8'), 'hello jose v5 rsaes!');
        // Also works when passing privateKey to publicDecrypt/publicEncrypt (Node behavior)
        same('pubDec with privKey', publicDecrypt(privateKey, signed).toString('utf8'), 'hello jose v5 rsaes!');

        // 3. RFC 3394 AES Key Wrap (aes128-wrap, aes192-wrap, aes256-wrap)
        check('getCiphers includes aes256-wrap', getCiphers().includes('aes256-wrap') && getCiphers().includes('aes128-wrap'));
        const k = Buffer.alloc(32, 0x11);
        const iv = Buffer.alloc(8, 0xa6);
        const cek = Buffer.alloc(32, 0x22);
        const enc = crypto.createCipheriv('aes256-wrap', k, iv);
        const wrapped = Buffer.concat([enc.update(cek), enc.final()]);
        same('aes256-wrap matches Node 24 vector', wrapped.toString('hex'),
          '87ca1088b05590d44c4f867da9ccf5f78ee09ffa6b0b193be942fcdeead5ec3558b9a2f43e1a683e');
        const dec = crypto.createDecipheriv('aes256-wrap', k, iv);
        const unwrapped = Buffer.concat([dec.update(wrapped), dec.final()]);
        same('aes256-unwrap matches cek', unwrapped.equals(cek), true);
        // Tampered ciphertext must fail integrity check!
        const badWrap = Buffer.from(wrapped);
        badWrap[0] ^= 0x01;
        let badWrapThrew = false;
        try {
          const d2 = crypto.createDecipheriv('aes256-wrap', k, iv);
          d2.update(badWrap);
          d2.final();
        } catch { badWrapThrew = true; }
        same('aes256-unwrap rejects tamper', badWrapThrew, true);

        // 4. getCipherInfo & randomUUIDv7
        const gcmInfo = getCipherInfo('aes-256-gcm');
        same('getCipherInfo gcm', [gcmInfo.name, gcmInfo.keyLength, gcmInfo.ivLength, gcmInfo.mode], ['aes-256-gcm', 32, 12, 'gcm']);
        const wrapInfo = getCipherInfo('aes256-wrap');
        same('getCipherInfo wrap', [wrapInfo.keyLength, wrapInfo.ivLength, wrapInfo.mode], [32, 8, 'wrap']);
        same('getCipherInfo unknown', getCipherInfo('not-a-cipher'), undefined);
        const u7 = randomUUIDv7();
        check('uuidv7 format', u7.length === 36 && u7[14] === '7' && '89ab'.includes(u7[19]));

        // 5. util.promisify(crypto.generateKeyPair) custom multi-arg return + util.MIMEType
        const { promisify, MIMEType } = await import('node:util');
        const genPairAsync = promisify(crypto.generateKeyPair);
        const ecPair = await genPairAsync('ec', { namedCurve: 'P-256' });
        same('promisify generateKeyPair', [ecPair.publicKey.type, ecPair.privateKey.type], ['public', 'private']);
        const mt = new MIMEType('Text/HTML; Charset=UTF-8; foo="bar\\"baz"');
        same('MIMEType', [mt.essence, mt.params.get('charset'), mt.params.get('foo')], ['text/html', 'UTF-8', 'bar"baz']);
        "#,
    );
}

#[test]
fn phase5e_constants_perf_process_util_and_ecdh() {
    pass(
        "phase5e exports",
        r#"
        // 1. process.getBuiltinModule works BEFORE node:module is ever imported!
        const pPath = process.getBuiltinModule('node:path');
        same('getBuiltinModule node:path', pPath.join('/a', 'b'), '/a/b');
        const pUrl = process.getBuiltinModule('url');
        same('getBuiltinModule bare url', typeof pUrl.fileURLToPath, 'function');
        same('getBuiltinModule unknown', process.getBuiltinModule('not-a-builtin'), undefined);
        let badArgCode = null;
        try { process.getBuiltinModule(123); } catch (e) { badArgCode = e.code; }
        same('getBuiltinModule bad arg', badArgCode, 'ERR_INVALID_ARG_TYPE');

        const {
          getBuiltinModule,
          setUncaughtExceptionCaptureCallback,
          hasUncaughtExceptionCaptureCallback,
        } = await import('node:process');
        same('node:process getBuiltinModule', getBuiltinModule('path') === pPath, true);
        same('uncaught default false', hasUncaughtExceptionCaptureCallback(), false);
        setUncaughtExceptionCaptureCallback(() => {});
        same('uncaught set true', hasUncaughtExceptionCaptureCallback(), true);
        setUncaughtExceptionCaptureCallback(null);
        same('uncaught cleared', hasUncaughtExceptionCaptureCallback(), false);

        // 2. node:constants named exports
        const { ENOENT, SIGTERM, O_RDONLY, RSA_PKCS1_OAEP_PADDING } = await import('node:constants');
        same('constants named exports', [ENOENT, SIGTERM, O_RDONLY, RSA_PKCS1_OAEP_PADDING], [2, 15, 0, 4]);

        // 3. node:perf_hooks top-level timerify and eventLoopUtilization
        const { performance, timerify, eventLoopUtilization } = await import('node:perf_hooks');
        same('timerify identical', timerify === performance.timerify, true);
        const fn = timerify((x) => x * 2);
        same('timerify call', fn(21), 42);
        const elu = eventLoopUtilization();
        check('eventLoopUtilization shape', typeof elu.idle === 'number' && typeof elu.active === 'number' && typeof elu.utilization === 'number');

        // 4. util.parseEnv matching Node 24 Dotenv::ParseContent
        const { parseEnv } = await import('node:util');
        const parsed = parseEnv([
          '# leading comment',
          'FOO=bar',
          '  BAR = baz  ',
          'EMPTY=',
          'export EXPORTED=hello # inline comment',
          'INLINE_HASH=val#cut',
          "SINGLE='hello \\n world # not comment'",
          'DOUBLE="line1\\nline2\\t\\\\"',
          'BACKTICK=`a\nb`',
          'MULTILINE="m1\r\nm2"',
          'DUP=first',
          'DUP=second',
          'NO_EQUALS',
          '=NO_KEY',
          'UNTERM="unterminated',
          'AFTER=ok',
        ].join('\r\n'));
        same('parseEnv null proto', Object.getPrototypeOf(parsed), null);
        same('parseEnv values', Object.assign({}, parsed), {
          FOO: 'bar',
          BAR: 'baz',
          EMPTY: '',
          EXPORTED: 'hello',
          INLINE_HASH: 'val',
          SINGLE: 'hello \\n world # not comment',
          DOUBLE: 'line1\nline2\\t\\\\',
          BACKTICK: 'a\nb',
          MULTILINE: 'm1\nm2',
          DUP: 'second',
          UNTERM: '"unterminated',
          AFTER: 'ok',
        });

        // 5. crypto.createECDH & ECDH.convertKey (P-256, P-384, P-521)
        const { createECDH, ECDH } = await import('node:crypto');
        for (const [curve, pubLen, compLen, secLen] of [
          ['prime256v1', 65, 33, 32],
          ['secp384r1', 97, 49, 48],
          ['secp521r1', 133, 67, 66],
        ]) {
          const a = createECDH(curve);
          const b = createECDH(curve);
          check(`${curve} instanceof ECDH`, a instanceof ECDH);
          const pubA = a.generateKeys();
          const pubB = b.generateKeys();
          same(`${curve} uncompressed len`, [pubA.length, pubA[0]], [pubLen, 4]);
          const compA = a.getPublicKey(null, 'compressed');
          const hybA = a.getPublicKey(null, 'hybrid');
          same(`${curve} compressed len`, [compA.length, compA[0] === 2 || compA[0] === 3], [compLen, true]);
          same(`${curve} hybrid len`, [hybA.length, hybA[0] === 6 || hybA[0] === 7], [pubLen, true]);

          const sAB = a.computeSecret(pubB);
          const sBA = b.computeSecret(pubA);
          const sBAComp = b.computeSecret(compA);
          const sBAHyb = b.computeSecret(hybA);
          same(`${curve} secret len`, sAB.length, secLen);
          same(`${curve} secret match`, [sAB.equals(sBA), sAB.equals(sBAComp), sAB.equals(sBAHyb)], [true, true, true]);

          // setPrivateKey round-trip (including stripping leading zero bytes if present)
          const privA = a.getPrivateKey();
          const c = createECDH(curve);
          c.setPrivateKey(privA);
          same(`${curve} setPrivateKey pub`, c.getPublicKey().equals(pubA), true);
          same(`${curve} setPrivateKey secret`, c.computeSecret(pubB).equals(sAB), true);

          // ECDH.convertKey round-trip
          const rtUncomp = ECDH.convertKey(compA, curve, undefined, undefined, 'uncompressed');
          const rtComp = ECDH.convertKey(pubA, curve, undefined, undefined, 'compressed');
          const rtHex = ECDH.convertKey(pubA.toString('hex'), curve, 'hex', 'hex', 'compressed');
          same(`${curve} convertKey`, [rtUncomp.equals(pubA), rtComp.equals(compA), rtHex === compA.toString('hex')], [true, true, true]);
        }

        // Fixed deterministic scalar test (short scalar left-padded): d = 1 -> generator G on P-256!
        const gTest = createECDH('prime256v1');
        gTest.setPrivateKey(Buffer.from([1]));
        same('P-256 generator G uncompressed', gTest.getPublicKey('hex'),
          '046b17d1f2e12c4247f8bce6e563a440f277037d812deb33a0f4a13945d898c2964fe342e2fe1a7f9b8ee7eb4a7c0f9e162bce33576b315ececbb6406837bf51f5');
        same('P-256 generator G compressed', gTest.getPublicKey('hex', 'compressed'),
          '036b17d1f2e12c4247f8bce6e563a440f277037d812deb33a0f4a13945d898c296');

        // Error cases
        let badCurveCode = null;
        try { createECDH('no-such-curve'); } catch (e) { badCurveCode = e.code; }
        same('invalid curve error', badCurveCode, 'ERR_CRYPTO_ECDH_INVALID_CURVE');
        let badPtCode = null;
        try { gTest.computeSecret(Buffer.alloc(65, 4)); } catch (e) { badPtCode = e.code; }
        same('invalid point error', badPtCode, 'ERR_CRYPTO_ECDH_INVALID_PUBLIC_KEY');
        "#,
    );
}

#[test]
fn phase5e_fs_mkdtemp_truncate_and_cp() {
    let main = format!(
        "import './check.js';\n{}\nfinish('phase5e fs');",
        r#"
        import fs from 'node:fs';
        import * as fsp from 'node:fs/promises';

        same('FileStream aliases', [fs.FileReadStream === fs.ReadStream, fs.FileWriteStream === fs.WriteStream], [true, true]);

        // 1. mkdtempSync & fsp.mkdtemp
        const tmp1 = fs.mkdtempSync('/work/run-');
        check('mkdtemp prefix', tmp1.startsWith('/work/run-') && tmp1.length === '/work/run-'.length + 6);
        same('mkdtemp created dir', fs.statSync(tmp1).isDirectory(), true);
        const tmpSlash = fs.mkdtempSync('/work/');
        check('mkdtemp trailing slash', tmpSlash.startsWith('/work/') && tmpSlash.length === '/work/'.length + 6);
        const tmpAsync = await fsp.mkdtemp('/work/async-');
        check('fsp.mkdtemp created', tmpAsync.startsWith('/work/async-') && fs.statSync(tmpAsync).isDirectory());

        // 2. truncateSync & fsp.truncate (shrink and zero-extend)
        const tf = tmp1 + '/data.bin';
        fs.writeFileSync(tf, 'hello world');
        fs.truncateSync(tf, 5);
        same('truncate shrink', fs.readFileSync(tf, 'utf8'), 'hello');
        await fsp.truncate(tf, 8);
        same('truncate grow zero-fill', fs.readFileSync(tf).toString('hex'), '68656c6c6f000000');

        // 3. cpSync & fsp.cp (recursive + filter + errorOnExist + EISDIR)
        fs.mkdirSync('/work/src/sub', { recursive: true });
        fs.writeFileSync('/work/src/a.txt', 'alpha');
        fs.writeFileSync('/work/src/skip.txt', 'ignored');
        fs.writeFileSync('/work/src/sub/b.txt', 'beta');

        let nonRecCode = null;
        try { fs.cpSync('/work/src', '/work/dest0'); } catch (e) { nonRecCode = e.code; }
        same('cpSync dir without recursive', nonRecCode, 'ERR_FS_EISDIR');

        fs.cpSync('/work/src', '/work/dest1', {
          recursive: true,
          filter: (src) => !src.endsWith('skip.txt'),
        });
        same('cpSync copied a', fs.readFileSync('/work/dest1/a.txt', 'utf8'), 'alpha');
        same('cpSync copied nested b', fs.readFileSync('/work/dest1/sub/b.txt', 'utf8'), 'beta');
        same('cpSync filtered skip', fs.existsSync('/work/dest1/skip.txt'), false);

        let existErrCode = null;
        try {
          fs.cpSync('/work/src/a.txt', '/work/dest1/a.txt', { force: false, errorOnExist: true });
        } catch (e) { existErrCode = e.code; }
        same('cpSync errorOnExist', existErrCode, 'EEXIST');

        await fsp.cp('/work/src', '/work/dest2', { recursive: true });
        same('fsp.cp copied all', fs.readFileSync('/work/dest2/skip.txt', 'utf8'), 'ignored');
        "#
    );
    let mut host = VirtualIoHost::new(&[("main.js", &main)]);
    host.fs_entries.insert("/work".to_owned(), VirtualFsEntry { is_dir: true, data: Vec::new() });
    let (mut store, runtime) = start_virtual_io(host);
    let mut outcome = match crate::embedding::import_module(&mut store, runtime, "./main.js").unwrap() {
        ModuleEntry::Evaluated => Some(Ok(())),
        ModuleEntry::Threw(e) => Some(Err(e)),
        ModuleEntry::Pending => None,
    };
    let drain = runtime.get_typed_func::<(), ()>(&mut store, "func/fs_promise_drain").unwrap();
    let mut steps = 0;
    while outcome.is_none() {
        steps += 1;
        assert!(steps < 20, "phase5e fs stalled");
        drain.call(&mut store, ()).unwrap();
        if let Some((_, res)) = crate::embedding::settled_module_entries(&mut store, runtime).unwrap().into_iter().next() {
            outcome = Some(res);
        }
    }
    let output = String::from_utf8_lossy(&store.data().stdout).into_owned();
    if let Some(Err(err)) = outcome {
        panic!("phase5e fs failed: {err}\noutput: {output}");
    }
    assert!(output.contains("PASS phase5e fs\n"), "{output}");
}

#[test]
fn tty_and_console_builtins() {
    pass(
        "tty and console",
        r#"
        import tty, { isatty, ReadStream, WriteStream } from 'node:tty';
        import consoleMod, { Console } from 'node:console';
        import { Writable } from 'node:stream';

        // 1. node:tty
        same('isatty sandboxed', [isatty(0), isatty(1), isatty(2), isatty(99), isatty('bad')], [false, false, false, false, false]);
        same('tty default export', tty.isatty === isatty && tty.ReadStream === ReadStream, true);
        const rs = new ReadStream(0);
        same('ReadStream', [rs.isTTY, rs.isRaw, rs.setRawMode(true) === rs, rs.isRaw], [true, false, true, true]);
        const ws = new WriteStream(1);
        same('WriteStream', [ws.isTTY, ws.getColorDepth(), ws.hasColors(), ws.getWindowSize()], [true, 1, false, [80, 24]]);

        // 2. node:console Console class with custom stdout/stderr streams
        let outText = '';
        let errText = '';
        const outStream = new Writable({
          write(chunk, _enc, cb) { outText += chunk.toString('utf8'); cb(); },
        });
        const errStream = new Writable({
          write(chunk, _enc, cb) { errText += chunk.toString('utf8'); cb(); },
        });
        const c = new Console({ stdout: outStream, stderr: errStream, groupIndentation: 2 });
        c.log('hello %s %d', 'world', 42);
        c.group('grp');
        c.info('nested');
        c.groupEnd();
        c.count('k');
        c.count('k');
        c.countReset('k');
        c.count('k');
        c.assert(false, 'boom %d', 7);
        c.warn('careful');
        c.time('op');
        c.timeLog('op', 'mid');
        c.timeEnd('op');
        c.dir({ a: 1 });
        check('console stdout lines',
          outText.includes('hello world 42\n') &&
          outText.includes('grp\n  nested\n') &&
          outText.includes('k: 1\nk: 2\nk: 1\n') &&
          outText.includes('op: ') &&
          outText.includes('{ a: 1 }\n'));
        check('console stderr lines',
          errText.includes('Assertion failed: boom 7\n') &&
          errText.includes('careful\n'));
        same('node:console exports Console', consoleMod.Console === Console && typeof consoleMod.log === 'function', true);
        "#,
    );
}

#[test]
fn virtual_tcp_redis_resp_pipelining_and_backpressure() {
    use crate::embedding::{deliver_tcp_connected, deliver_tcp_data, deliver_tcp_eof, retire_tcp_sockets};
    let main = format!(
        "import './check.js';\n{}\nfinish('redis resp');",
        r#"
        import net from 'node:net';
        import tty from 'node:tty';

        same('tty available alongside net', tty.isatty(1), false);

        const sock = net.connect({ host: 'redis.internal', port: 6379 });
        await new Promise((resolve, reject) => {
          sock.once('connect', resolve);
          sock.once('error', reject);
        });

        // Pipeline 3 RESP2 commands in a single burst (SET + INCR + GET + QUIT)
        const respCmd = (...parts) =>
          `*${parts.length}\r\n` + parts.map((p) => `$${Buffer.byteLength(p)}\r\n${p}\r\n`).join('');
        sock.write(
          respCmd('SET', 'k', 'hello-pipeline') +
          respCmd('INCR', 'n') +
          respCmd('GET', 'k') +
          respCmd('QUIT'),
        );

        // Exercise pause/resume backpressure and fragmented TCP delivery
        const chunks = [];
        let pausedOnce = false;
        const done = new Promise((resolve, reject) => {
          sock.on('data', (buf) => {
            chunks.push(buf);
            if (!pausedOnce) {
              pausedOnce = true;
              sock.pause();
              queueMicrotask(() => sock.resume());
            }
          });
          sock.on('end', () => resolve(Buffer.concat(chunks).toString('utf8')));
          sock.on('error', reject);
        });

        const wire = await done;
        same('pipelined RESP2 wire', wire, '+OK\r\n:1\r\n$14\r\nhello-pipeline\r\n+OK\r\n');
        "#
    );
    let host = VirtualIoHost::new(&[("main.js", &main)]);
    let (mut store, runtime) = start_virtual_io(host);
    crate::embedding::set_shared_memory_can_block(&mut store, false);
    let mut outcome = match crate::embedding::import_module(&mut store, runtime, "./main.js").unwrap() {
        ModuleEntry::Evaluated => Some(Ok(())),
        ModuleEntry::Threw(e) => Some(Err(e)),
        ModuleEntry::Pending => None,
    };
    let drain = runtime.get_typed_func::<(), ()>(&mut store, "func/fs_promise_drain").unwrap();
    let mut kv: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    let mut rx_buf: Vec<u8> = Vec::new();
    let mut steps = 0;
    while outcome.is_none() {
        steps += 1;
        assert!(steps < 40, "redis resp stalled");
        for (id, req) in std::mem::take(&mut store.data_mut().tcp_connects) {
            assert_eq!(req.host, "redis.internal");
            assert_eq!(req.port, 6379);
            assert!(deliver_tcp_connected(&mut store, id, None, Some(("10.0.0.5", 6379))).unwrap());
        }
        for (id, bytes) in std::mem::take(&mut store.data_mut().tcp_writes) {
            rx_buf.extend_from_slice(&bytes);
            let mut reply = Vec::new();
            let mut send_eof = false;
            loop {
                if !rx_buf.starts_with(b"*") { break; }
                let text = String::from_utf8_lossy(&rx_buf).into_owned();
                let mut parts = Vec::new();
                let mut pos = 0usize;
                let Some(nl) = text[pos..].find("\r\n") else { break };
                let count: usize = text[pos + 1..pos + nl].parse().unwrap_or(0);
                pos += nl + 2;
                let mut complete = true;
                for _ in 0..count {
                    if !text[pos..].starts_with('$') { complete = false; break; }
                    let Some(len_nl) = text[pos..].find("\r\n") else { complete = false; break };
                    let blen: usize = text[pos + 1..pos + len_nl].parse().unwrap_or(0);
                    pos += len_nl + 2;
                    if pos + blen + 2 > text.len() { complete = false; break; }
                    parts.push(text[pos..pos + blen].to_owned());
                    pos += blen + 2;
                }
                if !complete { break; }
                rx_buf.drain(..pos);
                match parts.first().map(|s| s.as_str()).unwrap_or("") {
                    "SET" => { kv.insert(parts[1].clone(), parts[2].clone()); reply.extend_from_slice(b"+OK\r\n"); }
                    "GET" => {
                        let v = &kv[&parts[1]];
                        reply.extend_from_slice(format!("${}\r\n{}\r\n", v.len(), v).as_bytes());
                    }
                    "INCR" => {
                        let cur: i64 = kv.get(&parts[1]).and_then(|v| v.parse().ok()).unwrap_or(0) + 1;
                        kv.insert(parts[1].clone(), cur.to_string());
                        reply.extend_from_slice(format!(":{cur}\r\n").as_bytes());
                    }
                    "QUIT" => { reply.extend_from_slice(b"+OK\r\n"); send_eof = true; }
                    other => panic!("unexpected RESP command: {other}"),
                }
            }
            // Deliver in fragmented 7-byte slices to stress TCP stream reassembly + pause/resume.
            for chunk in reply.chunks(7) {
                assert!(deliver_tcp_data(&mut store, id, chunk).unwrap());
            }
            if send_eof {
                assert!(deliver_tcp_eof(&mut store, id).unwrap());
            }
        }
        drain.call(&mut store, ()).unwrap();
        if let Some((_, res)) = crate::embedding::settled_module_entries(&mut store, runtime).unwrap().into_iter().next() {
            outcome = Some(res);
        }
    }
    assert_eq!(retire_tcp_sockets(&mut store, 0).unwrap(), 0);
    let output = String::from_utf8_lossy(&store.data().stdout).into_owned();
    if let Some(Err(err)) = outcome {
        panic!("redis resp failed: {err}\noutput: {output}");
    }
    assert!(output.contains("PASS redis resp\n"), "{output}");
}

#[test]
fn worker_threads_prepare_stack_trace_and_http_fetch_body_headers() {
    pass_on(
        http_options(),
        "wave3 compat",
        r#"
        import wt, {
          isMainThread, threadId, parentPort, workerData, SHARE_ENV,
          MessageChannel, BroadcastChannel, Worker,
          getEnvironmentData, setEnvironmentData,
          markAsUntransferable, isMarkedAsUntransferable, markAsUncloneable,
        } from 'node:worker_threads';
        import { createRequire } from 'node:module';
        import http from 'node:http';

        // 1. node:worker_threads surface
        same('wt identity', [isMainThread, threadId, parentPort, workerData, typeof SHARE_ENV], [true, 0, null, null, 'symbol']);
        setEnvironmentData('k', { ok: 1 });
        same('wt envData', getEnvironmentData('k'), { ok: 1 });
        const obj = {};
        same('wt untransferable default', isMarkedAsUntransferable(obj), false);
        markAsUntransferable(obj);
        markAsUncloneable(obj);
        same('wt untransferable set', isMarkedAsUntransferable(obj), true);
        const mc = new MessageChannel();
        check('wt MessageChannel', Boolean(mc.port1 && mc.port2));
        const mcMsg = await new Promise((resolve) => {
          mc.port2.onmessage = (ev) => resolve(ev.data);
          mc.port1.postMessage('port-hello');
        });
        same('wt MessageChannel message', mcMsg, 'port-hello');
        mc.port1.close();
        mc.port2.close();
        const bc1 = new BroadcastChannel('chan-a');
        const bc2 = new BroadcastChannel('chan-a');
        const bcMsg = await new Promise((resolve) => {
          bc2.onmessage = (ev) => resolve(ev.data);
          bc1.postMessage({ ping: 7 });
        });
        same('wt BroadcastChannel', bcMsg, { ping: 7 });
        bc1.close();
        bc2.close();
        let workerErr = null;
        try { new Worker('x.js'); } catch (e) { workerErr = e.code; }
        same('wt Worker denied', workerErr, 'ERR_NOT_IMPLEMENTED');

        // 2. node:module throws ERR_UNKNOWN_BUILTIN_MODULE for unknown node:* (undici probe!)
        const req = createRequire(import.meta.url);
        let unknownNodeCode = null;
        try { req('node:unknown-builtin'); } catch (e) { unknownNodeCode = e.code; }
        same('unknown node:* code', unknownNodeCode, 'ERR_UNKNOWN_BUILTIN_MODULE');
        let unknownBareCode = null;
        try { req('definitely-not-installed'); } catch (e) { unknownBareCode = e.code; }
        same('unknown bare code', unknownBareCode, 'MODULE_NOT_FOUND');

        // 3. V8 Error.prepareStackTrace + CallSite objects (depd / express / body-parser!)
        function innerFrame() {
          const orig = Error.prepareStackTrace;
          Error.prepareStackTrace = (_err, sites) => sites;
          const holder = {};
          Error.captureStackTrace(holder);
          Error.prepareStackTrace = orig;
          return holder.stack;
        }
        function outerFrame() { return innerFrame(); }
        const sites = outerFrame();
        check('prepareStackTrace returns array', Array.isArray(sites) && sites.length >= 2);
        same('CallSite inner/outer names', [sites[0].getFunctionName(), sites[1].getFunctionName()], ['innerFrame', 'outerFrame']);
        check('CallSite file/line/col', typeof sites[0].getFileName() === 'string' && sites[0].getLineNumber() > 0 && sites[0].getColumnNumber() > 0 && sites[0].isEval() === false);

        // 4. http.Server.handleFetch populates host & transfer-encoding for body-parser/express.json()
        const srv = http.createServer((req, res) => {
          const chunks = [];
          req.on('data', (c) => chunks.push(c));
          req.on('end', () => {
            res.setHeader('content-type', 'application/json');
            res.end(JSON.stringify({
              host: req.headers.host,
              te: req.headers['transfer-encoding'],
              body: Buffer.concat(chunks).toString('utf8'),
            }));
          });
        });
        const resp = await srv.handleFetch(new Request('http://space.local:8080/echo', {
          method: 'POST',
          headers: { 'content-type': 'application/json' },
          body: '{"hello":"express"}',
        }));
        same('handleFetch host + te + body', await resp.json(), {
          host: 'space.local:8080',
          te: 'chunked',
          body: '{"hello":"express"}',
        });
        "#,
        &[],
        |_| {},
    );
}

#[test]
fn virtual_fs_file_descriptors_and_file_handle() {
    let main = format!(
        "import './check.js';\n{}\nfinish('fs fds');",
        r#"
        import fs, { openSync, closeSync, fstatSync, readSync, writeSync, ftruncateSync, fsyncSync, fdatasyncSync } from 'node:fs';
        import * as fsp from 'node:fs/promises';

        // 1. Sync fd lifecycle: openSync('w+'), writeSync, fstatSync, readSync, ftruncateSync, closeSync
        const fd = openSync('/work/fd.txt', 'w+');
        check('fd is integer >= 10', Number.isInteger(fd) && fd >= 10);
        same('writeSync string', writeSync(fd, 'hello world'), 11);
        same('fstatSync size', fstatSync(fd).size, 11);
        const buf = Buffer.alloc(5);
        same('readSync at pos 6', readSync(fd, buf, 0, 5, 6), 5);
        same('readSync text', buf.toString('utf8'), 'world');
        ftruncateSync(fd, 5);
        same('fstatSync after ftruncate', fstatSync(fd).size, 5);
        fsyncSync(fd);
        fdatasyncSync(fd);
        closeSync(fd);

        let closedCode = null;
        try { fstatSync(fd); } catch (e) { closedCode = e.code; }
        same('fstatSync after close throws EBADF', closedCode, 'EBADF');

        // 2. fstatSync(readStream.fd) works while ReadStream is open (@smithy/util-stream!)
        const rsSize = await new Promise((resolve, reject) => {
          const rs = fs.createReadStream('/work/fd.txt');
          rs.on('open', (streamFd) => {
            try {
              const st = fstatSync(streamFd);
              rs.destroy();
              resolve(st.size);
            } catch (err) { reject(err); }
          });
          rs.on('error', reject);
        });
        same('fstatSync(readStream.fd)', rsSize, 5);

        // 3. fsp.open FileHandle
        const fh = await fsp.open('/work/fh.txt', 'w+');
        await fh.write('abcdef');
        same('FileHandle stat', (await fh.stat()).size, 6);
        same('FileHandle readFile', await fh.readFile('utf8'), 'abcdef');
        await fh.truncate(3);
        const rbuf = Buffer.alloc(3);
        const rres = await fh.read(rbuf, 0, 3, 0);
        same('FileHandle read after truncate', [rres.bytesRead, rbuf.toString('utf8')], [3, 'abc']);
        await fh.close();
        "#
    );
    let mut host = VirtualIoHost::new(&[("main.js", &main)]);
    host.fs_entries.insert("/work".to_owned(), VirtualFsEntry { is_dir: true, data: Vec::new() });
    let (mut store, runtime) = start_virtual_io(host);
    let mut outcome = match crate::embedding::import_module(&mut store, runtime, "./main.js").unwrap() {
        ModuleEntry::Evaluated => Some(Ok(())),
        ModuleEntry::Threw(e) => Some(Err(e)),
        ModuleEntry::Pending => None,
    };
    let drain = runtime.get_typed_func::<(), ()>(&mut store, "func/fs_promise_drain").unwrap();
    let mut steps = 0;
    while outcome.is_none() {
        steps += 1;
        assert!(steps < 20, "fs fds stalled");
        drain.call(&mut store, ()).unwrap();
        if let Some((_, res)) = crate::embedding::settled_module_entries(&mut store, runtime).unwrap().into_iter().next() {
            outcome = Some(res);
        }
    }
    let output = String::from_utf8_lossy(&store.data().stdout).into_owned();
    if let Some(Err(err)) = outcome {
        panic!("fs fds failed: {err}\noutput: {output}");
    }
    assert!(output.contains("PASS fs fds\n"), "{output}");
}

#[test]
fn v8_and_punycode_builtins() {
    pass(
        "v8 and punycode",
        r#"
        import v8, { serialize, deserialize, getHeapStatistics, startupSnapshot } from 'node:v8';
        import punycode, { encode, decode, toASCII, toUnicode, ucs2 } from 'node:punycode';

        // 1. node:v8
        same('startupSnapshot false', startupSnapshot.isBuildingSnapshot(), false);
        check('heap stats shape', typeof getHeapStatistics().total_heap_size === 'number');
        const original = {
          n: 42.5,
          b: true,
          u: undefined,
          nil: null,
          bi: 90071992547409931234n,
          d: new Date('2026-01-01T00:00:00Z'),
          buf: Buffer.from([1, 2, 3, 4]),
          map: new Map([['k', 'v']]),
          set: new Set([1, 2, 3]),
        };
        original.self = original;
        const bin = serialize(original);
        check('v8.serialize Buffer', Buffer.isBuffer(bin) && bin.length > 0);
        const restored = deserialize(bin);
        same('v8.deserialize primitives & Date & Buffer', [
          restored.n, restored.b, restored.u, restored.nil, restored.bi === 90071992547409931234n,
          restored.d.toISOString(), restored.buf.toString('hex'),
          restored.map.get('k'), restored.set.has(2), restored.self === restored,
        ], [
          42.5, true, undefined, null, true,
          '2026-01-01T00:00:00.000Z', '01020304',
          'v', true, true,
        ]);
        same('v8 default export', v8.serialize === serialize, true);

        // 2. node:punycode (RFC 3492 test vectors)
        same('punycode encode', encode('mañana'), 'maana-pta');
        same('punycode decode', decode('maana-pta'), 'mañana');
        same('punycode emoji', [encode('☃-⌘'), decode('--dqo34k')], ['--dqo34k', '☃-⌘']);
        same('punycode toASCII', toASCII('mañana.com'), 'xn--maana-pta.com');
        same('punycode toUnicode', toUnicode('xn--maana-pta.com'), 'mañana.com');
        same('punycode email', toASCII('user@münchen.de'), 'user@xn--mnchen-3ya.de');
        same('punycode ucs2', [ucs2.decode('😀'), ucs2.encode([0x1f600])], [[0x1f600], '😀']);
        same('punycode default', punycode.toASCII === toASCII, true);
        "#,
    );
}

#[test]
fn child_process_and_http2_builtins() {
    pass(
        "child_process and http2",
        r#"
        import cp, { spawn, spawnSync, exec, execSync, execFile, execFileSync, fork, ChildProcess } from 'node:child_process';
        import http2, {
          constants, getDefaultSettings, getPackedSettings, getUnpackedSettings,
          createServer, createSecureServer, connect, sensitiveHeaders,
          Http2ServerRequest, Http2ServerResponse,
        } from 'node:http2';

        // 1. node:child_process is strictly deny-by-default (EACCES)
        for (const [name, fn] of [
          ['spawn', () => spawn('echo', ['hi'])],
          ['spawnSync', () => spawnSync('echo', ['hi'])],
          ['exec', () => exec('echo hi')],
          ['execSync', () => execSync('echo hi')],
          ['execFile', () => execFile('echo')],
          ['execFileSync', () => execFileSync('echo')],
          ['fork', () => fork('worker.js')],
          ['ChildProcess', () => new ChildProcess()],
        ]) {
          let code = null;
          try { fn(); } catch (e) { code = e.code; }
          same(`child_process.${name} denied`, code, 'EACCES');
        }
        same('cp default export', cp.spawn === spawn, true);

        // 2. node:http2 constants, settings pack/unpack, and server/connect behavior
        same('http2 constants', [
          constants.HTTP2_HEADER_STATUS,
          constants.HTTP2_HEADER_METHOD,
          constants.HTTP2_HEADER_PATH,
          constants.NGHTTP2_NO_ERROR,
          constants.NGHTTP2_CANCEL,
          constants.HTTP_STATUS_OK,
        ], [':status', ':method', ':path', 0, 8, 200]);
        const packed = getPackedSettings({ headerTableSize: 8192, enablePush: false, maxFrameSize: 32768 });
        const unpacked = getUnpackedSettings(packed);
        same('http2 settings roundtrip', [unpacked.headerTableSize, unpacked.enablePush, unpacked.maxFrameSize], [8192, false, 32768]);
        check('http2 defaultSettings', getDefaultSettings().initialWindowSize === 65535);
        same('http2 sensitiveHeaders', typeof sensitiveHeaders, 'symbol');
        check('http2 exports', typeof createServer === 'function' && typeof createSecureServer === 'function' && typeof Http2ServerRequest === 'function' && typeof Http2ServerResponse === 'function' && http2.constants === constants);
        const errCode = await new Promise((resolve) => {
          const s = connect('https://example.com');
          s.on('error', (err) => resolve(err.code));
        });
        same('http2.connect emits ERR_HTTP2_UNSUPPORTED_PROTOCOL', errCode, 'ERR_HTTP2_UNSUPPORTED_PROTOCOL');
        "#,
    );
}

#[test]
fn readline_and_es5_http_subclassing() {
    pass(
        "readline and http es5",
        r#"
        import readline from 'node:readline';
        import readlineP from 'node:readline/promises';
        import http from 'node:http';
        import util from 'node:util';
        import { PassThrough, Readable } from 'node:stream';

        // 1. node:readline async iterator + CRLF/LF splitting across chunk boundaries
        const src = Readable.from(['alpha\r', '\nbeta\ngamma\rdelta', '\nepsilon']);
        const rl = readline.createInterface({ input: src, crlfDelay: Infinity });
        const lines = [];
        for await (const line of rl) lines.push(line);
        same('readline lines', lines, ['alpha', 'beta', 'gamma', 'delta', 'epsilon']);

        // 2. node:readline/promises question()
        const input = new PassThrough();
        const outChunks = [];
        const output = { write(s) { outChunks.push(s); return true; } };
        const rlp = readlineP.createInterface({ input, output });
        const ansPromise = rlp.question('name? ');
        input.write('Ada\n');
        const ans = await ansPromise;
        rlp.close();
        same('readline/promises question', [ans, outChunks.join('')], ['Ada', 'name? ']);

        // 3. ES5 util.inherits + .call(this, ...) on http.IncomingMessage & http.ServerResponse (light-my-request/fastify!)
        function SubReq(sock) { http.IncomingMessage.call(this, sock); }
        util.inherits(SubReq, http.IncomingMessage);
        function SubRes(req) { http.ServerResponse.call(this, req); }
        util.inherits(SubRes, http.ServerResponse);

        const sr = new SubReq(null);
        sr.method = 'GET';
        const sw = new SubRes(sr);
        sw.setHeader('x-sub', 'yes');
        sw.writeHead(201, { 'content-type': 'text/plain' });
        same('ES5 subclassing http', [
          sr instanceof http.IncomingMessage,
          sw instanceof http.ServerResponse,
          sw.statusCode,
          sw.getHeader('x-sub'),
        ], [true, true, 201, 'yes']);

        // 4. Node 22+ global WebSocket (checked eagerly by @supabase/supabase-js)
        same('WebSocket constants', [typeof WebSocket, WebSocket.CONNECTING, WebSocket.OPEN, WebSocket.CLOSING, WebSocket.CLOSED], ['function', 0, 1, 2, 3]);
        const ws = new WebSocket('https://demo.example/ws');
        same('WebSocket scheme normalization', [ws.url, ws.readyState], ['wss://demo.example/ws', 0]);
        const closedCode = await new Promise((resolve) => {
          ws.onclose = (ev) => resolve(ev.code);
        });
        same('WebSocket clean close without transport', [closedCode, ws.readyState], [1006, 3]);
        "#,
    );
}

#[test]
fn typescript_module_graph_and_script_with_node_compat() {
    let root = std::env::temp_dir().join(format!("offscript-ts-node-compat-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(
        root.join("helper.ts"),
        r#"
        import crypto from 'node:crypto';
        export interface DigestInfo { hex: string; len: number; }
        export function sha(input: string): DigestInfo {
          const hex = crypto.createHash('sha256').update(input).digest('hex');
          return { hex, len: hex.length };
        }
        "#,
    )
    .unwrap();
    std::fs::write(
        root.join("app.ts"),
        r#"
        import path from 'node:path';
        import type * as qsMod from 'node:querystring';
        import { createRequire } from 'node:module';
        import { sha, type DigestInfo } from './helper';
        const info: DigestInfo = sha('ts-node');
        const require = createRequire(import.meta.url);
        const qs = require('node:querystring') as typeof qsMod;
        console.log(path.join('/a', 'b'), info.hex.slice(0, 8), info.len, qs.stringify({ k: 'v' }), Buffer.from('ok').toString('hex'));
        "#,
    )
    .unwrap();
    std::fs::write(
        root.join("script.ts"),
        r#"
        const buf: Buffer = Buffer.from('script', 'utf8');
        console.log(buf.toString('hex'), process.cwd().length > 0);
        "#,
    )
    .unwrap();
    std::fs::write(
        root.join("bad.ts"),
        r#"
        import crypto from 'node:crypto';
        const wrong: number = crypto.createHash('sha256').update('x').digest('hex');
        console.log(wrong);
        "#,
    )
    .unwrap();

    // 1. Multi-file TypeScript ES module graph with node:* built-ins + import type + createRequire
    let (graph, _) = crate::modules::bundle_native_with_options(
        &root.join("app.ts"),
        crate::modules::Language::TypeScript,
        true,
    )
    .expect("TS node_compat graph")
    .expect("ES module graph");
    let linked = crate::module_bundle::compile_graph_linked_with_options(graph, node()).unwrap();
    let linked_out = crate::run_program(
        &linked.wasm,
        crate::RunOptions { stream_output: false, ..Default::default() },
    )
    .expect("TS linked graph run_program");
    assert_eq!(linked_out.trim(), "/a/b 1892370e 64 k=v 6f6b");

    // 1b. Same TypeScript ES module graph compiled as a whole-program AOT Wasm module
    let (whole_graph, _) = crate::modules::bundle_native_with_options(
        &root.join("app.ts"),
        crate::modules::Language::TypeScript,
        true,
    )
    .expect("TS node_compat whole graph")
    .expect("ES module graph");
    let whole = crate::module_bundle::compile_graph(whole_graph, node()).unwrap();
    let whole_out = crate::run_program(
        &whole.wasm,
        crate::RunOptions { stream_output: false, ..Default::default() },
    )
    .expect("TS whole graph run_program");
    assert_eq!(whole_out.trim(), "/a/b 1892370e 64 k=v 6f6b");

    // 2. Classic TypeScript script using Buffer & process globals
    let bundle = crate::modules::bundle_file_with_options(
        &root.join("script.ts"),
        crate::modules::Language::TypeScript,
        false,
        true,
    )
    .expect("TS classic script with node_compat");
    let unit = testing::units(Variant::Script, node(), &[bundle.javascript.as_str()]).remove(0);
    let (store, _, result) = testing::start(node(), &unit, true);
    let stdout = String::from_utf8_lossy(&store.data().stdout).into_owned();
    assert_eq!(result.unwrap_or_else(|e| panic!("TS script failed: {e:#}; stdout: {stdout}")), 0);
    assert_eq!(stdout.trim(), "736372697074 true");

    // 3. Genuine TypeScript type error against NODE_COMPAT_DTS is caught cleanly
    let err = crate::modules::bundle_native_with_options(
        &root.join("bad.ts"),
        crate::modules::Language::TypeScript,
        true,
    )
    .err()
    .expect("type error must fail");
    let msg = format!("{err:#}");
    assert!(msg.contains("not assignable to type 'number'"), "unexpected error: {msg}");
    assert!(!msg.contains("node_compat.d.ts"), "node_compat.d.ts itself must have zero diagnostics: {msg}");

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn aot_bundle_process_get_builtin_module_without_node_module() {
    let root = std::env::temp_dir().join(format!("offscript-aot-node-builtin-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(
        root.join("main.mjs"),
        r#"
        import path from 'node:path';
        const p2 = process.getBuiltinModule('node:path');
        console.log(path === p2, p2.join('/x', 'y'));
        "#,
    )
    .unwrap();
    let linked = crate::module_bundle::compile_linked_with_options(&root.join("main.mjs"), node()).unwrap();
    let (store, _, result) = testing::start(node(), &linked.wasm, true);
    assert_eq!(result.unwrap(), 0);
    assert_eq!(
        String::from_utf8_lossy(&store.data().stdout).trim(),
        "true /x/y"
    );

    // Also verify whole-program AOT compilation under strict --web-linking names
    let opts = crate::JavascriptOptions {
        node_compat: true,
        web_linking: crate::WebLinking::Names,
        ..Default::default()
    };
    let whole = crate::module_bundle::compile(&root.join("main.mjs"), opts).unwrap();
    let output = crate::run_program(
        &whole.wasm,
        crate::RunOptions { stream_output: false, ..Default::default() },
    )
    .unwrap();
    assert_eq!(output.trim(), "true /x/y");

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn zlib_es5_subclass_and_handle_write_sync() {
    pass(
        "zlib es5 subclass",
        r#"
        import zlib from 'node:zlib';
        import util from 'node:util';

        function SyncInflate(opts) {
          zlib.Inflate.call(this, opts);
        }
        util.inherits(SyncInflate, zlib.Inflate);

        const payload = Buffer.from('hello pngjs inflate world! '.repeat(200), 'utf8');
        const compressed = zlib.deflateSync(payload);
        // Use small chunkSize to verify multi-iteration writeSync output draining
        const inf = new SyncInflate({ chunkSize: 128 });
        check('instanceof Inflate', inf instanceof zlib.Inflate);
        check('has _handle', Boolean(inf._handle) && typeof inf._handle.writeSync === 'function');
        check('has _outBuffer', Buffer.isBuffer(inf._outBuffer) && inf._outBuffer.length === 128);
        same('_outOffset', inf._outOffset, 0);

        const parts = [];
        let availIn = compressed.length;
        let inOff = 0;
        let buf = inf._outBuffer;
        while (true) {
          const res = inf._handle.writeSync(zlib.constants.Z_FINISH, compressed, inOff, availIn, buf, 0, buf.length);
          const have = buf.length - res[1];
          if (have > 0) parts.push(Buffer.from(buf.subarray(0, have)));
          if (res[1] === 0) {
            inOff += availIn - res[0];
            availIn = res[0];
            buf = Buffer.allocUnsafe(128);
            continue;
          }
          break;
        }
        inf._handle.close();
        inf._handle = null;
        same('reconstructed matches payload', Buffer.concat(parts).equals(payload), true);
        same('closed after close()', inf._closed, true);
        "#,
    );
}

#[test]
fn phase5k_export_parity_dir_readv_writev_open_as_blob_and_call_sites() {
    let main = format!(
        "import './check.js';\n{}\nfinish('phase5k export parity');",
        r#"
            import fs, { Dir, opendirSync, readvSync, writevSync, openAsBlob, mkdtempDisposableSync, statfsSync, chmodSync } from 'node:fs';
            import fsp from 'node:fs/promises';
            import dns, { resolveSrv, lookupService } from 'node:dns';
            import dnsp from 'node:dns/promises';
            import { fileURLToPathBuffer } from 'node:url';
            import { WebSocket as HttpWS, setGlobalProxyFromEnv } from 'node:http';
            import { CLIENT_RENEG_LIMIT, convertALPNProtocols, getCACertificates } from 'node:tls';
            import { secureHeapUsed, X509Certificate, createDiffieHellman, getMacs } from 'node:crypto';
            import { getCallSites, convertProcessSignalToExitCode, transferableAbortController, transferableAbortSignal } from 'node:util';
            import { constants as modConst, SourceMap, getSourceMapsSupport, setSourceMapsSupport } from 'node:module';
            import { getuid, geteuid, getgid, getegid, getgroups, debugPort, loadEnvFile } from 'node:process';
            import { UV_FS_COPYFILE_EXCL, UV_DIRENT_DIR, PRIORITY_HIGH, defaultCoreCipherList } from 'node:constants';

            // 1. fs Dir + opendirSync + async iteration + readvSync/writevSync + openAsBlob + statfsSync + mkdtempDisposableSync
            fs.mkdirSync('/box', { recursive: true });
            fs.writeFileSync('/box/a.txt', 'alpha');
            fs.writeFileSync('/box/b.txt', 'beta');
            const dir = opendirSync('/box');
            check('dir instanceof Dir', dir instanceof Dir);
            const names = [];
            for await (const ent of dir) names.push(ent.name);
            names.sort();
            same('Dir async iter', names, ['a.txt', 'b.txt']);

            const wfd = fs.openSync('/box/vec.bin', 'w');
            const written = writevSync(wfd, [Buffer.from('hello '), Buffer.from('scatter-gather')]);
            fs.closeSync(wfd);
            same('writevSync bytes', written, 20);
            const rfd = fs.openSync('/box/vec.bin', 'r');
            const b1 = Buffer.alloc(6);
            const b2 = Buffer.alloc(14);
            const readN = readvSync(rfd, [b1, b2]);
            fs.closeSync(rfd);
            same('readvSync result', [readN, b1.toString('utf8'), b2.toString('utf8')], [20, 'hello ', 'scatter-gather']);

            const blob = await openAsBlob('/box/a.txt', { type: 'text/plain' });
            same('openAsBlob', [blob.type, await blob.text()], ['text/plain', 'alpha']);
            const sfs = statfsSync('/box');
            same('statfsSync bsize', sfs.bsize, 4096);

            const tmp = mkdtempDisposableSync('/box/tmp-');
            check('mkdtempDisposableSync exists', fs.existsSync(tmp.path));
            tmp.remove();
            same('mkdtempDisposableSync removed', fs.existsSync(tmp.path), false);

            let chmodCode = null;
            try { chmodSync('/box/a.txt', 0o644); } catch (e) { chmodCode = e.code; }
            same('chmodSync ENOSYS', chmodCode, 'ENOSYS');
            same('fsp exports', [typeof fsp.opendir, typeof fsp.chmod, typeof fsp.statfs, typeof fsp.mkdtempDisposable], ['function', 'function', 'function', 'function']);

            // 2. process.loadEnvFile over virtual FS + uid/gid/debugPort
            fs.writeFileSync('/box/.env', 'LOADED_FROM_ENV=yes_5k\n');
            loadEnvFile('/box/.env');
            same('loadEnvFile', process.env.LOADED_FROM_ENV, 'yes_5k');
            same('process ids', [getuid(), geteuid(), getgid(), getegid(), getgroups(), debugPort], [0, 0, 0, 0, [0], 9229]);

            // 3. dns + dns/promises named exports
            let srvErr = null;
            try { await dnsp.resolveSrv('_http._tcp.example.com'); } catch (e) { srvErr = e.code; }
            same('dns/promises resolveSrv ENOTIMP', srvErr, 'ENOTIMP');
            same('dns named exports', [typeof resolveSrv, typeof lookupService, typeof dns.reverse], ['function', 'function', 'function']);

            // 4. url, http, tls, crypto, util, module, constants exports
            same('fileURLToPathBuffer', fileURLToPathBuffer('file:///tmp/x.txt').toString('utf8'), '/tmp/x.txt');
            check('http WebSocket & proxy', HttpWS === WebSocket && typeof setGlobalProxyFromEnv === 'function');
            const alpnOut = {};
            convertALPNProtocols(['h2', 'http/1.1'], alpnOut);
            same('tls convertALPNProtocols', [CLIENT_RENEG_LIMIT, alpnOut.ALPNProtocols.toString('hex'), Array.isArray(getCACertificates())], [3, '02683208687474702f312e31', true]);
            same('crypto secureHeapUsed & getMacs', [secureHeapUsed().total, getMacs(), typeof X509Certificate, typeof createDiffieHellman], [0, [], 'function', 'function']);
            same('util signal exit code', [convertProcessSignalToExitCode('SIGTERM'), convertProcessSignalToExitCode('SIGINT')], [143, 130]);
            const ac = transferableAbortController();
            check('util transferableAbortSignal', transferableAbortSignal(ac.signal) === ac.signal);
            const sites = getCallSites(5);
            check('util getCallSites', Array.isArray(sites));
            setSourceMapsSupport(true);
            same('module exports', [modConst.compileCacheStatus.DISABLED, typeof SourceMap, getSourceMapsSupport().enabled], [3, 'function', true]);
            same('constants extras', [UV_FS_COPYFILE_EXCL, UV_DIRENT_DIR, PRIORITY_HIGH, typeof defaultCoreCipherList], [1, 2, -14, 'string']);
        "#
    );
    let mut host = VirtualIoHost::new(&[("main.js", &main)]);
    host.fs_entries.insert("/box".to_owned(), VirtualFsEntry { is_dir: true, data: Vec::new() });
    let (mut store, runtime) = start_virtual_io(host);
    let mut outcome = match crate::embedding::import_module(&mut store, runtime, "./main.js").unwrap() {
        ModuleEntry::Evaluated => Some(Ok(())),
        ModuleEntry::Threw(e) => Some(Err(e)),
        ModuleEntry::Pending => None,
    };
    let drain = runtime.get_typed_func::<(), ()>(&mut store, "func/fs_promise_drain").unwrap();
    let mut steps = 0;
    while outcome.is_none() {
        steps += 1;
        assert!(steps < 20, "phase5k stalled");
        drain.call(&mut store, ()).unwrap();
        if let Some((_, res)) = crate::embedding::settled_module_entries(&mut store, runtime).unwrap().into_iter().next() {
            outcome = Some(res);
        }
    }
    let output = String::from_utf8_lossy(&store.data().stdout).into_owned();
    if let Some(Err(err)) = outcome {
        panic!("phase5k failed: {err}\noutput: {output}");
    }
    assert!(output.contains("PASS phase5k export parity\n"), "{output}");
}

#[test]
fn typescript_node_compat_web_globals_and_handle_fetch() {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("offscript-ts-web-globals-{nonce}"));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(
        root.join("main.ts"),
        r#"
        import http from "node:http";
        import type { IncomingMessage, ServerResponse } from "node:http";
        import { AsyncLocalStorage } from "node:async_hooks";

        const als = new AsyncLocalStorage<{ rid: string }>();
        const server = http.createServer((req: IncomingMessage, res: ServerResponse) => {
          const rid = String(req.headers["x-rid"] ?? "none");
          als.run({ rid }, async () => {
            const t0 = performance.now();
            await new Promise<void>((resolve) => setTimeout(resolve, 1));
            res.statusCode = 200;
            res.setHeader("content-type", "application/json");
            res.setHeader("set-cookie", ["a=1", "b=2"]);
            res.end(JSON.stringify({
              rid: als.getStore()?.rid,
              uuidLen: crypto.randomUUID().length,
              okTime: performance.now() >= t0,
              url: req.url,
            }));
          });
        });

        const resp = await server.handleFetch(new Request("https://space.local/ping", {
          method: "GET",
          headers: { "x-rid": "ts-42" },
        }));
        const data = await resp.json() as { rid: string; uuidLen: number; okTime: boolean; url: string };
        const cookies = resp.headers.getSetCookie ? resp.headers.getSetCookie() : [];
        console.log(resp.status, data.rid, data.uuidLen, data.okTime, data.url, cookies.length);
        "#,
    )
    .unwrap();

    let (graph, _) = crate::modules::bundle_native_with_options(
        &root.join("main.ts"),
        crate::modules::Language::TypeScript,
        true,
    )
    .expect("TS web globals graph")
    .expect("ES module graph");
    let whole = crate::module_bundle::compile_graph(graph, node()).unwrap();
    let output = crate::run_program(
        &whole.wasm,
        crate::RunOptions { stream_output: false, ..Default::default() },
    )
    .unwrap();
    assert_eq!(output.trim(), "200 ts-42 36 true /ping 2");

    // Classic TS script with --node-compat also sees Web Platform globals (setTimeout, URL, Request, crypto, performance).
    let (js, _) = crate::checked_javascript_with_node_compat_and_hints(
        r#"
        const u = new URL("https://example.com/x");
        const id: string = crypto.randomUUID();
        const t = setTimeout(() => {}, 1);
        clearTimeout(t);
        console.log(u.pathname, id.length, typeof performance.now);
        "#,
        false,
        true,
    )
    .unwrap();
    assert!(js.contains("randomUUID"), "{js}");

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn create_require_json_over_virtual_fs() {
    let main = format!(
        "import './check.js';\n{}\nfinish('createRequire json');",
        r#"
            import { createRequire } from 'node:module';

            const req = createRequire('file:///pkg/src/index.mjs');
            const cfg = req('../data/patch.json');
            same('loaded json value', cfg, { name: 'css-tree', version: 2 });
            same('resolved json path', req.resolve('../data/patch.json'), '/pkg/data/patch.json');
            // Second require hits require.cache and returns the exact same object identity.
            check('require.cache identity', req('../data/patch.json') === cfg);
            check('cache entry metadata', req.cache['/pkg/data/patch.json']?.loaded === true);

            // Missing JSON throws MODULE_NOT_FOUND cleanly.
            let missingCode = null;
            try { req('../data/missing.json'); } catch (e) { missingCode = e.code; }
            same('missing json code', missingCode, 'MODULE_NOT_FOUND');

            // Built-ins still resolve directly without touching FS.
            same('builtin path join', req('node:path').posix.join('/a', 'b'), '/a/b');
        "#
    );
    let mut host = VirtualIoHost::new(&[("main.js", &main)]);
    host.fs_entries.insert(
        "/pkg/data/patch.json".to_owned(),
        VirtualFsEntry {
            is_dir: false,
            data: br#"{"name":"css-tree","version":2}"#.to_vec(),
        },
    );
    let (mut store, runtime) = start_virtual_io(host);
    match crate::embedding::import_module(&mut store, runtime, "./main.js").unwrap() {
        ModuleEntry::Evaluated => {}
        ModuleEntry::Threw(e) => panic!("threw: {e}"),
        ModuleEntry::Pending => panic!("unexpected pending"),
    }
    let output = String::from_utf8_lossy(&store.data().stdout).into_owned();
    assert!(output.contains("PASS createRequire json\n"), "{output}");
}

#[test]
fn http_server_handle_fetch_streaming_sse_binary_and_null_body() {
    pass(
        "http Server#handleFetch streaming/gzip/binary/null-body/ALS",
        r#"
        import http from 'node:http';
        import zlib from 'node:zlib';
        import { AsyncLocalStorage } from 'node:async_hooks';

        const als = new AsyncLocalStorage();
        const finishLog = [];

        const server = http.createServer((req, res) => {
          const rid = String(req.headers['x-rid'] || 'none');
          als.run({ rid }, async () => {
            res.on('finish', () => {
              finishLog.push(`${rid}:${res.statusCode}:${als.getStore()?.rid}`);
            });

            if (req.url === '/gz-post' && req.method === 'POST') {
              const gunzip = zlib.createGunzip();
              req.pipe(gunzip);
              const chunks = [];
              for await (const c of gunzip) chunks.push(c);
              const payload = JSON.parse(Buffer.concat(chunks).toString('utf8'));
              res.setHeader('content-type', 'application/json');
              res.setHeader('set-cookie', ['a=1; Path=/', 'b=2; HttpOnly']);
              res.statusCode = 201;
              res.end(JSON.stringify({ rid: als.getStore()?.rid, echo: payload.msg }));
              return;
            }
            if (req.url === '/sse') {
              res.writeHead(200, { 'content-type': 'text/event-stream' });
              res.flushHeaders();
              for (let i = 1; i <= 3; i++) {
                await new Promise((r) => setTimeout(r, 1));
                res.write(`data: ${i}-${als.getStore()?.rid}\n\n`);
              }
              res.end();
              return;
            }
            if (req.url === '/bin') {
              res.setHeader('content-type', 'application/octet-stream');
              res.end(Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x00, 0xff, 0xfe]));
              return;
            }
            if (req.url === '/no-content') {
              res.statusCode = 204;
              res.end();
              return;
            }
            if (req.url === '/not-modified') {
              res.statusCode = 304;
              res.end();
              return;
            }
            if (req.url === '/head-check') {
              res.statusCode = 200;
              res.setHeader('x-ok', '1');
              res.end('should-be-stripped-on-head');
              return;
            }
            res.statusCode = 404;
            res.end('miss');
          });
        });

        const gzBody = zlib.gzipSync(Buffer.from(JSON.stringify({ msg: 'zipped' })));
        const [rGz, rSse, rBin, r204, r304, rHead] = await Promise.all([
          server.handleFetch(new Request('https://space.local/gz-post', {
            method: 'POST',
            headers: { 'content-encoding': 'gzip', 'x-rid': 'gz' },
            body: gzBody,
          })),
          server.handleFetch(new Request('https://space.local/sse', { headers: { 'x-rid': 'sse' } })),
          server.handleFetch(new Request('https://space.local/bin', { headers: { 'x-rid': 'bin' } })),
          server.handleFetch(new Request('https://space.local/no-content', { method: 'DELETE', headers: { 'x-rid': '204' } })),
          server.handleFetch(new Request('https://space.local/not-modified', { headers: { 'x-rid': '304' } })),
          server.handleFetch(new Request('https://space.local/head-check', { method: 'HEAD', headers: { 'x-rid': 'head' } })),
        ]);

        same('gz status', rGz.status, 201);
        same('gz json', await rGz.json(), { rid: 'gz', echo: 'zipped' });
        same('gz multi Set-Cookie', rGz.headers.getSetCookie(), ['a=1; Path=/', 'b=2; HttpOnly']);

        const sseParts = [];
        const reader = rSse.body.getReader();
        const dec = new TextDecoder();
        while (true) {
          const { done, value } = await reader.read();
          if (done) break;
          sseParts.push(dec.decode(value));
        }
        same('sse streamed chunks', sseParts.length, 3);
        same('sse body', sseParts.join(''), 'data: 1-sse\n\ndata: 2-sse\n\ndata: 3-sse\n\n');

        same('bin hex', Buffer.from(await rBin.arrayBuffer()).toString('hex'), '89504e4700fffe');
        same('204 null body', [r204.status, await r204.text()], [204, '']);
        same('304 null body', [r304.status, await r304.text()], [304, '']);
        same('HEAD empty body + header', [rHead.status, rHead.headers.get('x-ok'), await rHead.text()], [200, '1', '']);

        await new Promise((r) => setImmediate(r));
        finishLog.sort();
        same('finish ALS isolation', finishLog, [
          '204:204:204',
          '304:304:304',
          'bin:200:bin',
          'gz:201:gz',
          'head:200:head',
          'sse:200:sse',
        ]);
        "#,
    );
}

#[test]
fn crypto_argon2_end_to_end() {
    pass(
        "crypto argon2 + argon2Sync RFC 9106",
        r#"
        import crypto, { argon2, argon2Sync } from 'node:crypto';

        // Match Node v24.22.2 / RFC 9106 test vectors byte-for-byte.
        const basic = { message: 'password', nonce: 'somesalt', parallelism: 1, tagLength: 32, memory: 64, passes: 2 };
        same('argon2d basic', argon2Sync('argon2d', basic).toString('hex'),
          'f920d95538648465abeeba6ae06ea532ed26df314aff60150237d8fe116f62cd');
        same('argon2i basic', argon2Sync('argon2i', basic).toString('hex'),
          '989da65458e8be1440ae555d0b3c8ac3a6584e0d2290b9dcc915a68a71e41c1e');
        same('argon2id basic', argon2Sync('argon2id', basic).toString('hex'),
          '16a1a498734609dd01456da406de9f3d9da93e6c86c300a12fc1465214ce4922');

        const rfc = {
          message: Buffer.alloc(32, 1),
          nonce: Buffer.alloc(16, 2),
          secret: Buffer.alloc(8, 3),
          associatedData: Buffer.alloc(12, 4),
          parallelism: 4,
          tagLength: 32,
          memory: 32,
          passes: 3,
        };
        same('argon2d rfc', argon2Sync('argon2d', rfc).toString('hex'),
          '512b391b6f1162975371d30919734294f868e3be3984f3c1a13a4db9fabe4acb');
        same('argon2i rfc', argon2Sync('argon2i', rfc).toString('hex'),
          'c814d9d1dc7f37aa13f0d77f2494bda1c8de6b016dd388d29952a4c4672b6ce8');
        same('argon2id rfc', crypto.argon2Sync('argon2id', rfc).toString('hex'),
          '0d640df58d78766c08c037a34a8b53c9d01ef0452d75b65eb52520e96b01e659');

        const asyncHex = await new Promise((resolve, reject) => {
          argon2('argon2id', rfc, (err, derived) => {
            if (err) reject(err);
            else resolve(derived.toString('hex'));
          });
        });
        same('argon2 async', asyncHex,
          '0d640df58d78766c08c037a34a8b53c9d01ef0452d75b65eb52520e96b01e659');

        // Validation errors.
        let badAlg = null;
        try { argon2Sync('argon3', basic); } catch (e) { badAlg = e.code; }
        same('bad algorithm', badAlg, 'ERR_INVALID_ARG_VALUE');
        let badMem = null;
        try { argon2Sync('argon2id', { ...basic, memory: 4 }); } catch (e) { badMem = e.code; }
        same('memory too small', badMem, 'ERR_OUT_OF_RANGE');
        "#,
    );
}

#[test]
fn zlib_zstd_end_to_end() {
    pass(
        "zlib zstd sync/async/stream/limits",
        r#"
        import zlib, {
          ZstdCompress, ZstdDecompress, createZstdCompress, createZstdDecompress,
          zstdCompress, zstdCompressSync, zstdDecompress, zstdDecompressSync, constants,
        } from 'node:zlib';
        import { Readable } from 'node:stream';
        import { pipeline } from 'node:stream/promises';

        same('zstd constants', [
          constants.ZSTD_CLEVEL_DEFAULT,
          constants.ZSTD_COMPRESS,
          constants.ZSTD_DECOMPRESS,
          constants.ZSTD_e_continue,
          constants.ZSTD_e_flush,
          constants.ZSTD_e_end,
          constants.ZSTD_c_compressionLevel,
          zlib.ZSTD_CLEVEL_DEFAULT,
        ], [3, 10, 11, 0, 1, 2, 100, 3]);

        // Wire-compatible empty & basic frames (matches Node v24.22.2).
        const emptyPacked = zstdCompressSync(Buffer.alloc(0));
        same('zstd empty hex', emptyPacked.toString('hex'), '28b52ffd2000010000');
        same('zstd empty roundtrip', zstdDecompressSync(emptyPacked).length, 0);

        const text = 'hello zstd world! '.repeat(500);
        const packed = zstdCompressSync(text, { params: { [constants.ZSTD_c_compressionLevel]: 6 } });
        same('zstd shrinks payload', packed.byteLength < text.length / 4, true);
        same('zstd sync roundtrip', zstdDecompressSync(packed).toString('utf8'), text);

        // Multi-frame concatenation.
        const multi = zstdDecompressSync(Buffer.concat([
          zstdCompressSync('part-one-'),
          zstdCompressSync('part-two'),
        ]));
        same('zstd multi-frame', multi.toString('utf8'), 'part-one-part-two');

        // Async callback APIs.
        const asyncRoundtrip = await new Promise((resolve, reject) => {
          zstdCompress('async zstd payload', (err, comp) => {
            if (err) return reject(err);
            zstdDecompress(comp, (err2, out) => {
              if (err2) return reject(err2);
              resolve(out.toString('utf8'));
            });
          });
        });
        same('zstd async', asyncRoundtrip, 'async zstd payload');

        // Streaming Transform pipeline.
        const compStream = createZstdCompress({ params: { [constants.ZSTD_c_compressionLevel]: 3 } });
        const decompStream = createZstdDecompress();
        same('stream instances', [compStream instanceof ZstdCompress, decompStream instanceof ZstdDecompress], [true, true]);
        const pieces = [];
        await pipeline(
          Readable.from(['chunk-1 ', 'chunk-2 ', 'chunk-3 '.repeat(200)]),
          compStream,
          decompStream,
          async function* (src) {
            for await (const c of src) pieces.push(c);
          },
        );
        same('zstd pipeline', Buffer.concat(pieces).toString('utf8'), 'chunk-1 chunk-2 ' + 'chunk-3 '.repeat(200));

        // Bomb guard & error handling.
        const bomb = zstdCompressSync(Buffer.alloc(2 * 1024 * 1024, 0));
        let limitCode = null;
        try { zstdDecompressSync(bomb, { maxOutputLength: 64 * 1024 }); } catch (e) { limitCode = e.code; }
        same('zstd bomb limit', limitCode, 'ERR_BUFFER_TOO_LARGE');

        let truncCode = null;
        try { zstdDecompressSync(packed.subarray(0, packed.length - 1)); } catch (e) { truncCode = e.code; }
        same('zstd truncated', truncCode, 'Z_BUF_ERROR');

        let badParamCode = null;
        try { zstdCompressSync('x', { params: { 99999: 1 } }); } catch (e) { badParamCode = e.code; }
        same('zstd bad param', badParamCode, 'ERR_ZSTD_INVALID_PARAM');
        "#,
    );
}

#[cfg(feature = "node-sqlite")]
#[test]
fn sqlite_memory_api_and_security() {
    pass(
        "sqlite :memory: CRUD/types/FTS5/JSON1/serialize/security",
        r#"
        import sqlite, { DatabaseSync, StatementSync, constants } from 'node:sqlite';
        import { isBuiltin } from 'node:module';

        same('sqlite builtin', [isBuiltin('node:sqlite'), isBuiltin('sqlite')], [true, true]);
        same('sqlite constants', [constants.SQLITE_OK, constants.SQLITE_DENY], [0, 1]);

        const db = new DatabaseSync(':memory:');
        same('open state', [db.isOpen, db.isTransaction, db.location()], [true, false, null]);

        db.exec(`
          CREATE TABLE items (
            id INTEGER PRIMARY KEY,
            name TEXT NOT NULL,
            payload BLOB,
            score REAL,
            big INTEGER
          );
          CREATE VIRTUAL TABLE docs USING fts5(title, body);
        `);

        const ins = db.prepare('INSERT INTO items (name, payload, score, big) VALUES (:name, :payload, :score, :big)');
        same('stmt instanceof', ins instanceof StatementSync, true);
        const r1 = ins.run({ name: 'alpha', payload: new Uint8Array([1, 2, 3, 255]), score: 9.25, big: 9007199254740993n });
        same('run changes', r1, { changes: 1, lastInsertRowid: 1 });
        same('expandedSQL has blob', ins.expandedSQL.includes("x'010203ff'"), true);
        ins.run({ name: 'beta', payload: null, score: -1.5, big: 42n });

        // Columns metadata (null prototype objects matching Node 24).
        const sel = db.prepare('SELECT id, name, payload, score, big FROM items ORDER BY id');
        const cols = sel.columns();
        same('columns count', cols.length, 5);
        same('col 0 meta', [cols[0].column, cols[0].database, cols[0].name, cols[0].table, cols[0].type, Object.getPrototypeOf(cols[0])],
          ['id', 'main', 'id', 'items', 'INTEGER', null]);

        // Unsafe integer throws ERR_OUT_OF_RANGE unless readBigInts is enabled.
        let rangeCode = null;
        try { sel.get(); } catch (e) { rangeCode = e.code; }
        same('unsafe int range error', rangeCode, 'ERR_OUT_OF_RANGE');

        sel.setReadBigInts(true);
        const first = sel.get();
        same('row null proto', Object.getPrototypeOf(first), null);
        same('row bigints', [typeof first.id, first.id === 1n, typeof first.big, first.big === 9007199254740993n],
          ['bigint', true, 'bigint', true]);
        same('row values', [first.name, Array.from(first.payload), first.score, first.payload instanceof Uint8Array],
          ['alpha', [1, 2, 3, 255], 9.25, true]);

        sel.setReturnArrays(true);
        const arrRows = sel.all();
        same('returnArrays', [arrRows.length, arrRows[1][0] === 2n, arrRows[1][1], arrRows[1][2], arrRows[1][4] === 42n], [2, true, 'beta', null, true]);

        // iterate() with early break resets cleanly.
        sel.setReturnArrays(false);
        const iterSeen = [];
        for (const row of sel.iterate()) {
          iterSeen.push(row.name);
          break;
        }
        same('iterate early break', iterSeen, ['alpha']);
        same('all after early break', sel.all().map((r) => r.name), ['alpha', 'beta']);

        // Named + positional combined & SQLTagStore.
        same('named + positional', db.prepare('SELECT :b as b, ?2 as a').get({ b: 'hi' }, 77).a, 77);
        const tag = db.createTagStore(16);
        same('tagStore get', tag.get`SELECT name FROM items WHERE id = ${2}`.name, 'beta');
        same('tagStore size', tag.size, 1);

        // Transactions & rollback.
        db.exec('BEGIN');
        same('in tx', db.isTransaction, true);
        db.prepare('INSERT INTO items (name) VALUES (?)').run('rolled-back');
        db.exec('ROLLBACK');
        same('after rollback', [db.isTransaction, db.prepare('SELECT COUNT(*) as c FROM items').get().c], [false, 2]);

        // FTS5 + JSON1 built in.
        db.prepare('INSERT INTO docs (title, body) VALUES (?, ?)').run('Offscript', 'Sandboxed SQLite over object storage');
        const ftsHit = db.prepare("SELECT title FROM docs WHERE docs MATCH 'object'").get();
        same('fts5 match', ftsHit.title, 'Offscript');
        same('json1 extract', db.prepare("SELECT json_extract('{\"a\":[10,20]}', '$.a[1]') as v").get().v, 20);

        // Serialize -> Deserialize round-trip.
        const snap = db.serialize();
        same('serialize header', Buffer.from(snap.subarray(0, 15)).toString('utf8'), 'SQLite format 3');
        const db2 = new DatabaseSync(':memory:');
        db2.deserialize(snap);
        same('deserialized count', db2.prepare('SELECT COUNT(*) as c FROM items').get().c, 2);
        db2.close();

        // Security invariants: loadExtension blocked, ATTACH blocked, infinite CTE interrupted,
        // and file paths on default Host denied with EACCES.
        let extErr = null;
        try { db.loadExtension('/tmp/evil.so'); } catch (e) { extErr = e.code; }
        same('loadExtension blocked', extErr, 'ERR_SQLITE_ERROR');

        let attachErr = null;
        try { db.exec("ATTACH DATABASE '/etc/passwd' AS p"); } catch (e) { attachErr = e.code; }
        same('ATTACH blocked', attachErr, 'ERR_SQLITE_ERROR');

        let cteErr = null;
        try {
          db.prepare('WITH RECURSIVE c(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM c) SELECT COUNT(*) FROM c').get();
        } catch (e) { cteErr = [e.code, e.errcode]; }
        same('infinite CTE interrupted', cteErr, ['ERR_SQLITE_ERROR', 9]);

        let deniedFs = null;
        try { new DatabaseSync('/forbidden/app.db'); } catch (e) { deniedFs = e.message.includes('EACCES'); }
        same('default host denies file sqlite', deniedFs, true);

        db.close();
        same('closed state', db.isOpen, false);
        "#,
    );
}

#[cfg(feature = "node-sqlite")]
#[test]
fn sqlite_virtual_fs_piggyback_and_page_storage() {
    // Part A: Zero-setup piggyback over Host::fs_read_file / Host::fs_write_file
    // (Host::sqlite_open returns None; ZERO host OS disk files touched!).
    let main_vfs = format!(
        "import './check.js';\n{}\nfinish('sqlite vfs piggyback');",
        r#"
        import { DatabaseSync, backup } from 'node:sqlite';
        import fs from 'node:fs';

        const db = new DatabaseSync('/work/app.db');
        same('vfs location', db.location(), '/work/app.db');
        db.exec('CREATE TABLE kv (k TEXT PRIMARY KEY, v TEXT)');
        db.prepare('INSERT INTO kv VALUES (?, ?)').run('engine', 'offscript');
        // Uncommitted transaction rolled back must not persist.
        db.exec('BEGIN');
        db.prepare('INSERT INTO kv VALUES (?, ?)').run('temp', 'nope');
        db.exec('ROLLBACK');
        const pages = await backup(db, '/work/backup.db');
        same('backup pages > 0', pages > 0, true);
        db.close();

        // Reopen from virtual FS in a brand new DatabaseSync instance!
        const db2 = new DatabaseSync('/work/app.db', { readOnly: true });
        same('persisted row', db2.prepare('SELECT k, v FROM kv').all().map((r) => [r.k, r.v]), [['engine', 'offscript']]);
        let roErr = null;
        try { db2.exec("INSERT INTO kv VALUES ('x', 'y')"); } catch (e) { roErr = e.code; }
        same('readonly rejects writes', roErr, 'ERR_SQLITE_ERROR');
        db2.close();

        // Verify backup file is also a valid SQLite database in virtual FS.
        const b = fs.readFileSync('/work/backup.db');
        same('backup sqlite header', b.subarray(0, 15).toString('utf8'), 'SQLite format 3');
        "#
    );
    let mut host_a = VirtualIoHost::new(&[("main.js", &main_vfs)]);
    host_a.fs_entries.insert("/work".to_owned(), VirtualFsEntry { is_dir: true, data: Vec::new() });
    let (mut store_a, runtime_a) = start_virtual_io(host_a);
    let mut outcome_a = match crate::embedding::import_module(&mut store_a, runtime_a, "./main.js").unwrap() {
        ModuleEntry::Evaluated => Some(Ok(())),
        ModuleEntry::Threw(e) => Some(Err(e)),
        ModuleEntry::Pending => None,
    };
    let drain_a = runtime_a.get_typed_func::<(), ()>(&mut store_a, "func/fs_promise_drain").unwrap();
    while outcome_a.is_none() {
        drain_a.call(&mut store_a, ()).unwrap();
        if let Some((_, res)) = crate::embedding::settled_module_entries(&mut store_a, runtime_a).unwrap().into_iter().next() {
            outcome_a = Some(res);
        }
    }
    let out_a = String::from_utf8_lossy(&store_a.data().stdout).into_owned();
    if let Some(Err(e)) = outcome_a {
        panic!("sqlite vfs failed: {e}\n{out_a}");
    }
    assert!(out_a.contains("PASS sqlite vfs piggyback\n"), "{out_a}");
    assert!(store_a.data().fs_entries["/work/app.db"].data.starts_with(b"SQLite format 3\0"));
    assert!(store_a.data().fs_entries["/work/backup.db"].data.starts_with(b"SQLite format 3\0"));
    assert!(!std::path::Path::new("/work/app.db").exists(), "must never touch host OS disk");

    // Part B: Custom page-level `Host::sqlite_open` returning `Box<dyn SqliteStorage>`
    // (models object-storage + local page cache embedder).
    let main_pages = format!(
        "import './check.js';\n{}\nfinish('sqlite page storage');",
        r#"
        import { DatabaseSync } from 'node:sqlite';

        const db = new DatabaseSync('/obj/tenant.db');
        db.exec('CREATE TABLE events (id INTEGER PRIMARY KEY, msg TEXT)');
        const ins = db.prepare('INSERT INTO events (msg) VALUES (?)');
        for (let i = 0; i < 20; i++) ins.run('event-' + i);
        db.close();

        const db2 = new DatabaseSync('/obj/tenant.db');
        same('page storage count', db2.prepare('SELECT COUNT(*) as c FROM events').get().c, 20);
        same('page storage row 19', db2.prepare('SELECT msg FROM events WHERE id = 20').get().msg, 'event-19');
        db2.close();
        "#
    );
    let mut host_b = VirtualIoHost::new(&[("main.js", &main_pages)]);
    let page_map = std::sync::Arc::new(std::sync::Mutex::new(HashMap::new()));
    host_b.sqlite_pages = Some(page_map.clone());
    let ops_log = host_b.sqlite_ops.clone();
    let (mut store_b, runtime_b) = start_virtual_io(host_b);
    match crate::embedding::import_module(&mut store_b, runtime_b, "./main.js").unwrap() {
        ModuleEntry::Evaluated => {}
        ModuleEntry::Threw(e) => panic!("sqlite page storage failed: {e}"),
        ModuleEntry::Pending => panic!("unexpected pending"),
    }
    let out_b = String::from_utf8_lossy(&store_b.data().stdout).into_owned();
    assert!(out_b.contains("PASS sqlite page storage\n"), "{out_b}");
    // Confirm Host::fs_* was NEVER invoked for /obj/tenant.db and page ops went directly to SqliteStorage!
    assert!(!store_b.data().fs_entries.contains_key("/obj/tenant.db"));
    assert!(page_map.lock().unwrap()["/obj/tenant.db"].starts_with(b"SQLite format 3\0"));
    let ops = ops_log.lock().unwrap();
    assert!(ops.iter().any(|&(k, _, len)| k == "write" && len == 4096), "expected 4KiB page writes: {ops:?}");
    assert!(ops.iter().any(|&(k, _, _)| k == "read"), "expected page reads: {ops:?}");
    assert!(ops.iter().any(|&(k, _, _)| k == "sync"), "expected commit syncs: {ops:?}");
}

#[test]
fn wasi_preview1_sandbox_end_to_end() {
    // Real WASI Preview 1 module compiled from WAT:
    // 1. Writes "hello from wasi\n" to fd 1 (stdout) via fd_write
    // 2. Queries args_sizes_get, environ_sizes_get, clock_time_get, random_get
    // 3. Opens "in.txt" inside preopen fd 3 (/sandbox), reads it, writes "out.txt"
    // 4. Attempts path traversal "../secret.txt" on fd 3 and verifies ENOTCAPABLE (76)
    // 5. Calls proc_exit(42)
    let wat_src = r#"
      (module
        (import "wasi_snapshot_preview1" "fd_write" (func $fd_write (param i32 i32 i32 i32) (result i32)))
        (import "wasi_snapshot_preview1" "fd_read" (func $fd_read (param i32 i32 i32 i32) (result i32)))
        (import "wasi_snapshot_preview1" "fd_close" (func $fd_close (param i32) (result i32)))
        (import "wasi_snapshot_preview1" "args_sizes_get" (func $args_sizes_get (param i32 i32) (result i32)))
        (import "wasi_snapshot_preview1" "environ_sizes_get" (func $environ_sizes_get (param i32 i32) (result i32)))
        (import "wasi_snapshot_preview1" "clock_time_get" (func $clock_time_get (param i32 i64 i32) (result i32)))
        (import "wasi_snapshot_preview1" "random_get" (func $random_get (param i32 i32) (result i32)))
        (import "wasi_snapshot_preview1" "path_open" (func $path_open (param i32 i32 i32 i32 i32 i64 i64 i32 i32) (result i32)))
        (import "wasi_snapshot_preview1" "proc_exit" (func $proc_exit (param i32)))
        (memory (export "memory") 1)
        (data (i32.const 100) "hello from wasi\n")
        (data (i32.const 200) "in.txt")
        (data (i32.const 220) "out.txt")
        (data (i32.const 240) "../secret.txt")
        (func (export "_start")
          (local $in_fd i32)
          (local $out_fd i32)
          (local $nread i32)
          (local $escape_rc i32)

          ;; 1. Write "hello from wasi\n" to stdout (fd 1).
          (i32.store (i32.const 0) (i32.const 100))
          (i32.store (i32.const 4) (i32.const 16))
          (drop (call $fd_write (i32.const 1) (i32.const 0) (i32.const 1) (i32.const 8)))

          ;; 2. Check args/env/clock/random into scratch memory [512..600].
          (drop (call $args_sizes_get (i32.const 512) (i32.const 516)))
          (drop (call $environ_sizes_get (i32.const 520) (i32.const 524)))
          (drop (call $clock_time_get (i32.const 0) (i64.const 0) (i32.const 528)))
          (drop (call $random_get (i32.const 544) (i32.const 16)))

          ;; 3. Open "in.txt" on preopen fd 3 and read into offset 1024.
          (if (i32.ne (call $path_open (i32.const 3) (i32.const 0) (i32.const 200) (i32.const 6)
                        (i32.const 0) (i64.const 2) (i64.const 0) (i32.const 0) (i32.const 300))
                      (i32.const 0))
            (then (call $proc_exit (i32.const 10))))
          (local.set $in_fd (i32.load (i32.const 300)))
          (i32.store (i32.const 0) (i32.const 1024))
          (i32.store (i32.const 4) (i32.const 64))
          (drop (call $fd_read (local.get $in_fd) (i32.const 0) (i32.const 1) (i32.const 304)))
          (local.set $nread (i32.load (i32.const 304)))
          (drop (call $fd_close (local.get $in_fd)))

          ;; 4. Create "out.txt" (oflags = CREAT|TRUNC = 9) on preopen fd 3 and write what we read.
          (if (i32.ne (call $path_open (i32.const 3) (i32.const 0) (i32.const 220) (i32.const 7)
                        (i32.const 9) (i64.const 64) (i64.const 0) (i32.const 0) (i32.const 308))
                      (i32.const 0))
            (then (call $proc_exit (i32.const 11))))
          (local.set $out_fd (i32.load (i32.const 308)))
          (i32.store (i32.const 0) (i32.const 1024))
          (i32.store (i32.const 4) (local.get $nread))
          (drop (call $fd_write (local.get $out_fd) (i32.const 0) (i32.const 1) (i32.const 312)))
          (drop (call $fd_close (local.get $out_fd)))

          ;; 5. Attempt escaping preopen jail via "../secret.txt": must return ENOTCAPABLE (76).
          (local.set $escape_rc
            (call $path_open (i32.const 3) (i32.const 0) (i32.const 240) (i32.const 13)
                  (i32.const 0) (i64.const 2) (i64.const 0) (i32.const 0) (i32.const 316)))
          (i32.store (i32.const 560) (local.get $escape_rc))

          (call $proc_exit (i32.const 42))
        )
      )
    "#;
    let wasm_bytes = wat::parse_str(wat_src).expect("valid WASI WAT");
    let hex_wasm: String = wasm_bytes.iter().map(|b| format!("{b:02x}")).collect();
    let main = format!(
        "import './check.js';\nconst WASM_HEX = '{hex_wasm}';\n{}\nfinish('wasi preview1');",
        r#"
        import { WASI } from 'node:wasi';
        import fs from 'node:fs';
        import { isBuiltin } from 'node:module';

        same('wasi builtin', [isBuiltin('node:wasi'), isBuiltin('wasi')], [true, true]);

        const wasi = new WASI({
          version: 'preview1',
          args: ['prog', '--flag'],
          env: { MODE: 'sandbox' },
          preopens: { '/sandbox': '/work/jail' },
          returnOnExit: true,
        });
        const mod = new WebAssembly.Module(Buffer.from(WASM_HEX, 'hex'));
        const instance = new WebAssembly.Instance(mod, wasi.getImportObject());
        const exitCode = wasi.start(instance);
        same('wasi exit code', exitCode, 42);

        const dv = new DataView(instance.exports.memory.buffer);
        same('args count', dv.getUint32(512, true), 2);
        same('env count', dv.getUint32(520, true), 1);
        same('clock > 0', dv.getBigUint64(528, true) > 0n, true);
        const rnd = new Uint8Array(instance.exports.memory.buffer, 544, 16);
        same('random non-zero', rnd.some((b) => b !== 0), true);
        same('traversal blocked with ENOTCAPABLE (76)', dv.getUint32(560, true), 76);

        same('wasi copied virtual file', fs.readFileSync('/work/jail/out.txt', 'utf8'), 'jailed-payload');
        "#
    );
    let mut host = VirtualIoHost::new(&[("main.js", &main)]);
    host.fs_entries.insert("/work".to_owned(), VirtualFsEntry { is_dir: true, data: Vec::new() });
    host.fs_entries.insert("/work/jail".to_owned(), VirtualFsEntry { is_dir: true, data: Vec::new() });
    host.fs_entries.insert("/work/jail/in.txt".to_owned(), VirtualFsEntry { is_dir: false, data: b"jailed-payload".to_vec() });
    host.fs_entries.insert("/work/secret.txt".to_owned(), VirtualFsEntry { is_dir: false, data: b"TOP-SECRET".to_vec() });
    let (mut store, runtime) = start_virtual_io(host);
    match crate::embedding::import_module(&mut store, runtime, "./main.js").unwrap() {
        ModuleEntry::Evaluated => {}
        ModuleEntry::Threw(e) => panic!("wasi failed: {e}"),
        ModuleEntry::Pending => panic!("unexpected pending"),
    }
    let out = String::from_utf8_lossy(&store.data().stdout).into_owned();
    assert!(out.contains("hello from wasi\n"), "missing WASI stdout: {out}");
    assert!(out.contains("PASS wasi preview1\n"), "{out}");
}
