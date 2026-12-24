use offscript::modules::{Language, bundle_file, bundle_native};
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};

struct Project(PathBuf);
impl Project {
    fn new(files: &[(&str, &str)]) -> Self {
        static ID: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "offscript-modules-{}-{}",
            std::process::id(),
            ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let p = Self(root);
        for (name, source) in files {
            p.write(name, source);
        }
        p
    }
    fn write(&self, name: &str, source: &str) {
        let path = self.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, source).unwrap();
    }
    fn language(name: &str) -> Language {
        if name.ends_with(".ts") {
            Language::TypeScript
        } else {
            Language::JavaScript
        }
    }
    /// The CommonJS bundle, which HTTP programs use.
    fn bundle(&self, name: &str) -> anyhow::Result<offscript::modules::Bundle> {
        bundle_file(&self.0.join(name), Self::language(name), false)
    }
    /// The ES-module emission that script programs run on the module
    /// records; `None` for a classic script.
    fn native(
        &self,
        name: &str,
    ) -> anyhow::Result<Option<(offscript::module_bundle::Graph, Vec<PathBuf>)>> {
        bundle_native(&self.0.join(name), Self::language(name))
    }
    /// Whether script programs reject the graph (a classic script falls
    /// back to the CommonJS front end); HTTP's CommonJS bundle must agree.
    fn rejected(&self, name: &str) -> bool {
        let bundle = self.bundle(name).is_err();
        let script = match self.native(name) {
            Err(_) => true,
            Ok(Some(_)) => false,
            Ok(None) => bundle,
        };
        assert!(!script || bundle, "{name}: rejected only by the module records");
        script
    }
    /// Runs a script program as `run` does, on the module records, and
    /// checks that the CommonJS bundle prints the same when it accepts it.
    fn run(&self, name: &str) -> String {
        let output = match self.native(name).unwrap() {
            Some((graph, _)) => {
                let artifact =
                    offscript::module_bundle::compile_graph(graph, Default::default()).unwrap();
                offscript::execute_javascript(&artifact.wasm).unwrap()
            }
            None => self.run_bundle(name),
        };
        if self.bundle(name).is_ok() {
            assert_eq!(self.run_bundle(name), output, "{name} as a CommonJS bundle");
        }
        output
    }
    fn run_bundle(&self, name: &str) -> String {
        let bundle = self.bundle(name).unwrap();
        let artifact = offscript::compile_javascript(&bundle.javascript).unwrap();
        offscript::execute_javascript(&artifact.wasm).unwrap()
    }
}
impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn checked_modules_preserve_live_bindings_and_run_shared_dependencies_once() {
    let p = Project::new(&[
        (
            "counter.ts",
            "console.log('counter'); export let value=40; export function increment():void{value++;} export default function():number{return value;}",
        ),
        (
            "left.ts",
            "export {value as left, increment} from './counter.ts';",
        ),
        ("right.ts", "export {default as read} from './counter';"),
        (
            "main.ts",
            "console.log('main'); import {left,increment} from './left'; import {read} from './right'; console.log(left); increment(); console.log(left); console.log(read());",
        ),
    ]);
    assert_eq!(p.bundle("main.ts").unwrap().runtime_modules, 4);
    assert_eq!(p.native("main.ts").unwrap().unwrap().0.modules.len(), 4);
    assert_eq!(p.run("main.ts"), "counter\nmain\n40\n41\n41\n");
}

#[test]
fn javascript_modules_are_isolated_and_imports_run_before_the_body() {
    let p = Project::new(&[
        (
            "first.js",
            "const local=1; console.log('first'); export function read(){return local;}",
        ),
        (
            "second.js",
            "const local=2; console.log('second'); export {read} from './first.js'; export default local;",
        ),
        (
            "main.js",
            "console.log('main'); import two,{read} from './second.js'; import './first.js'; console.log(read()+two); console.log(this===undefined);",
        ),
    ]);
    assert_eq!(p.run("main.js"), "first\nsecond\nmain\n3\ntrue\n");
}

#[test]
fn errors_in_dependencies_and_invalid_module_links_fail_before_wasm() {
    let p = Project::new(&[
        (
            "main.ts",
            "import {answer} from './lib'; console.log(answer);",
        ),
        ("lib.ts", "export const answer:number='wrong';"),
    ]);
    for error in [
        p.bundle("main.ts").err().unwrap().to_string(),
        p.native("main.ts").err().unwrap().to_string(),
    ] {
        assert!(
            error.contains("lib.ts") && error.contains("not assignable"),
            "{error}"
        );
    }
    p.write("lib.ts", "export const answer=42;");
    for source in [
        "import {missing} from './lib'; console.log(missing);",
        "import {answer} from './lib'; answer=0;",
        "export {missing} from './lib';",
        "import * as lib from './lib'; console.log(lib.missing);",
    ] {
        for name in ["main.ts", "main.js"] {
            p.write(name, source);
            if name == "main.js" && source.contains("lib.missing") {
                // Plain JavaScript is not type checked: a missing namespace
                // property reads undefined.
                assert!(p.native(name).is_ok(), "{source}");
                continue;
            }
            assert!(p.rejected(name), "accepted {name}: {source}");
        }
    }
}

#[test]
fn runtime_cycles_run_on_the_module_records_and_type_only_cycles_are_erased() {
    let p = Project::new(&[
        (
            "main.ts",
            "import {answer, early} from './other'; export const value=1; export function hoisted():string{return 'hoisted';} console.log('main', early, answer());",
        ),
        (
            "other.ts",
            "import {value, hoisted} from './main'; export const early=hoisted(); let seen='none'; try { seen=String(value); } catch (e) { seen=(e as Error).constructor.name; } console.log('other', seen); export function answer():number{return value+41;}",
        ),
    ]);
    // The dependency runs first and sees the importer's hoisted function
    // but not its uninitialized binding.
    assert_eq!(p.run("main.ts"), "other ReferenceError\nmain hoisted 42\n");
    // HTTP programs use the CommonJS bundle, which still rejects cycles.
    let error = p.bundle("main.ts").err().unwrap().to_string();
    assert!(error.contains("cycle"), "{error}");
    p.write("main.ts","import type {Other} from './other'; export type Main={other?:Other}; console.log('only main');");
    p.write("other.ts","import type {Main} from './main'; export type Other={main?:Main}; console.log('must not run');");
    assert_eq!(p.bundle("main.ts").unwrap().runtime_modules, 1);
    assert_eq!(p.native("main.ts").unwrap().unwrap().0.modules.len(), 1);
    assert_eq!(p.run("main.ts"), "only main\n");
}

#[test]
fn type_queries_follow_checked_files_but_jsdoc_never_loads_modules() {
    let p = Project::new(&[
        ("main.js", "/** @type {typeof import('./not-shipped.js').handler} */\nexport const x = 42; console.log(x);"),
        ("lib.ts", "console.log('must not run'); export type Item = { id: number }; export const value = 42;"),
        ("main.ts", "export const x: import('./lib.ts').Item = { id: 42 };\nconst n: typeof import('./lib').value = 42; console.log(x.id, n);"),
    ]);
    assert_eq!(p.run("main.js"), "42\n");
    assert_eq!(p.run("main.ts"), "42 42\n");
    assert_eq!(p.native("main.ts").unwrap().unwrap().0.modules.len(), 1);
    assert_eq!(p.bundle("main.ts").unwrap().runtime_modules, 1);
    for source in [
        "export const x: import('./lib').Item = { id: 'wrong' };",
        "export const x: typeof import('./lib').value = 0;",
        "export type X = import('./missing').Item;",
    ] {
        p.write("main.ts", source);
        assert!(p.rejected("main.ts"), "{source}");
    }
}

#[test]
fn unsupported_module_forms_and_ambiguous_paths_are_diagnostics() {
    let p = Project::new(&[
        ("main.ts", ""),
        ("lib.ts", "export const value=1;"),
        ("lib.js", "export const value=2;"),
    ]);
    for source in [
        "import {value} from './lib'; console.log(value);",
        "import {value} from 'package'; console.log(value);",
        "import './missing.js';",
        "export {}; console.log(arguments);",
        "export {}; const f=()=>arguments;",
        "export {}; import('./missing.ts');",
        "import data from './lib.ts' with {type: 'json'}; console.log(data);",
        // A classic script keeps script semantics, so it cannot import().
        "import('./lib.ts');",
    ] {
        p.write("main.ts", source);
        assert!(p.rejected("main.ts"), "accepted {source}");
    }
}

#[test]
fn namespaces_top_level_await_dynamic_import_and_import_meta_run_on_the_module_records() {
    let p = Project::new(&[
        (
            "lib.ts",
            "console.log('lib'); export const value: number = 1; export function twice(n: number): number { return n * 2; }",
        ),
        ("again.ts", "export * as lib from './lib.ts'; export const tag: string = 'again';"),
        (
            "late.ts",
            "console.log('late'); export const ready: string = await Promise.resolve('ready');",
        ),
        (
            "main.ts",
            "import * as lib from './lib.ts';\n\
             import {lib as same, tag} from './again';\n\
             console.log(Object.keys(lib).join(), lib.twice(lib.value), same === lib, tag);\n\
             const value = await Promise.resolve(3);\n\
             const late = await import('./late.ts');\n\
             console.log(value, late.ready, (await import('./lib')) === lib);\n\
             console.log(import.meta.url.startsWith('file://'), import.meta.url.endsWith('/main.ts'));\n\
             const name = './late.ts';\n\
             import(name).then(m => { console.log(m === late); });\n",
        ),
    ]);
    assert_eq!(
        p.run("main.ts"),
        "lib\ntwice,value 2 true again\nlate\n3 ready true\ntrue true\ntrue\n"
    );
    // Only the module records support these; HTTP's CommonJS bundle does not.
    for source in [
        "import * as lib from './lib.ts'; console.log(lib);",
        "export * as lib from './lib.ts';",
        "export {}; import('./lib.ts');",
        "export {}; await Promise.resolve(1);",
        "export {}; console.log(import.meta.url);",
    ] {
        p.write("main.ts", source);
        assert!(p.bundle("main.ts").is_err(), "the CommonJS bundle accepted {source}");
        assert!(p.native("main.ts").unwrap().is_some(), "{source}");
    }
    // The same in plain JavaScript, including a cycle through namespaces.
    p.write("a.js", "import * as b from './b.js'; export const a = 'a'; console.log(b.read());");
    p.write("b.js", "import * as a from './a.js'; export function read() { return a.a + Object.keys(a).length; } console.log('b', typeof a);");
    assert_eq!(p.run("a.js"), "b object\na1\n");
}

#[test]
fn importer_waits_for_implicit_top_level_disposal() {
    // No explicit await anywhere in the graph. The declaration alone must
    // select asynchronous module evaluation and delay the dependent body.
    let p = Project::new(&[
        (
            "resource.mjs",
            r#"
                export const events = [];
                await using handle = {
                    [Symbol.asyncDispose]() {
                        return Promise.resolve().then(() => events.push('disposed'));
                    }
                };
                events.push('body');
            "#,
        ),
        (
            "main.mjs",
            "import * as resource from './resource.mjs'; console.log(resource.events.join(','));",
        ),
    ]);
    let main = p.0.join("main.mjs");
    let expected = "body,disposed\n";
    let whole = offscript::module_bundle::compile(&main, Default::default()).unwrap();
    assert_eq!(offscript::execute_javascript(&whole.wasm).unwrap(), expected);
    let entry = offscript::units::compile_module_entry(&main).unwrap();
    let options = offscript::RunOptions { stream_output: false, ..Default::default() };
    assert_eq!(offscript::run_program(&entry.wasm, options).unwrap(), expected);
}

#[test]
fn reexports_resolution_and_unicode_module_paths() {
    let p = Project::new(&[
        (
            "lib/café.ts",
            "console.log('loaded'); export let value=1; export function add():void{value++;}",
        ),
        ("lib/index.ts", "export * from './café.js';"),
        (
            "main.ts",
            "const label='é';\nimport {value,add} from\n/* retained trivia */ './lib';\nadd(); console.log(label+value);",
        ),
    ]);
    assert_eq!(p.run("main.ts"), "loaded\né2\n");
    p.write("main.ts","const label='é';\nimport {value,add} from\n/* retained trivia */ './lib';\nconst invalid: number = 'wrong';");
    let error = p.bundle("main.ts").err().unwrap().to_string();
    assert!(error.contains("main.ts:4:"), "{error}");
}

#[cfg(unix)]
#[test]
fn symlink_aliases_share_a_single_module_instance() {
    let p = Project::new(&[
        ("lib.js", "console.log('once'); export const value={n:1};"),
        (
            "main.js",
            "import {value as a} from './lib.js'; import {value as b} from './alias.js'; console.log(a===b);",
        ),
    ]);
    std::os::unix::fs::symlink("lib.js", p.0.join("alias.js")).unwrap();
    let bundle = p.bundle("main.js").unwrap();
    assert_eq!(bundle.sources.len(), 2);
    assert_eq!(p.native("main.js").unwrap().unwrap().1.len(), 2);
    assert_eq!(p.run("main.js"), "once\ntrue\n");
}

#[test]
fn classes_are_local_to_their_modules_and_generator_declarations_are_hoisted() {
    let p = Project::new(&[
        (
            "a.js",
            "export class Same { value(){return 1;} } const first=values().next().value; export function* values(){yield 4;} export {first};",
        ),
        ("b.js", "export class Same { value(){return 2;} }"),
        (
            "main.js",
            "import {Same as A,first} from './a.js'; import {Same as B} from './b.js'; console.log(new A().value()+new B().value()+first); console.log(typeof Same); const o={require:2,exports:3,arguments:4}; console.log(o.require+o.exports+o.arguments);",
        ),
    ]);
    assert_eq!(p.run("main.js"), "7\nundefined\n9\n");
}

/// A count in the numeric locals report of a compiled module.
fn reported(wat: &str, field: &str) -> usize {
    wat.split(&format!("{field}: "))
        .nth(1)
        .and_then(|rest| rest.split([',', ' ']).next())
        .and_then(|count| count.trim().parse().ok())
        .unwrap_or_else(|| panic!("no {field} in the numeric locals report"))
}

/// Compile a TypeScript program with and without its type hints and require
/// identical output. Returns the output and how many functions the hints
/// gave a typed entry, so tests also show that the guarded code runs.
fn hinted_and_plain(p: &Project, name: &str) -> (String, usize) {
    let (output, functions, _) = hinted_calls_and_plain(p, name);
    (output, functions)
}

/// `hinted_and_plain`, also returning the number of typed call sites.
fn hinted_calls_and_plain(p: &Project, name: &str) -> (String, usize, usize) {
    let bundle = p.bundle(name).unwrap();
    assert!(!bundle.hints.is_empty(), "no hints for {name}");
    let hinted = offscript::compile_javascript_with_hints(
        &bundle.javascript,
        Default::default(),
        &bundle.hints,
    )
    .unwrap();
    let plain = offscript::compile_javascript(&bundle.javascript).unwrap();
    let functions = reported(&hinted.wat, "hinted_functions");
    let calls = reported(&hinted.wat, "typed_calls");
    assert_eq!(reported(&plain.wat, "hinted_functions"), 0, "plain build used hints");
    let output = offscript::execute_javascript(&hinted.wasm).unwrap();
    assert_eq!(output, offscript::execute_javascript(&plain.wasm).unwrap());
    (output, functions, calls)
}

#[test]
fn type_hints_that_do_not_hold_leave_behavior_unchanged() {
    // Each line passes values that contradict a `number` parameter: through
    // `any`, an assertion, an out-of-bounds read, an untyped caller, an
    // object with valueOf, JSON.parse, and a bivariant method parameter.
    let p = Project::new(&[(
        "main.ts",
        r#"
function add(x: number, y: number): number { return x + y; }
function scale(v: number, k: number): number { let r = v * k; r = r + v; return r - k; }
function count(n: number): number { let t = 0; for (let i = 0; i < n; i++) { t += i; } return t; }
function shift(x: number): number { x = x + 1; return x * 2; }
function index(values: number[], at: number): number { return values[at]! + at; }
const s: any = "a";
console.log(add(1, 2), add(s, 1), add("2" as unknown as number, 3));
const arr: number[] = [1];
console.log(add(arr[5]!, 1), index([4, 5, 6], 1), index([4, 5, 6], 1.5), index([4], "0" as any));
const untyped: any = add;
let calls = 0;
console.log(untyped({ valueOf() { calls++; return 5; } }, 1), calls, untyped(), untyped(1n as any, 2n));
const parsed = JSON.parse('{"a":"x","b":4}') as { a: number; b: number };
console.log(add(parsed.a, 1), add(parsed.b, 1));
console.log(scale(s, 2), scale(3, 2), scale(true as any, 2), scale(null as any, 2));
console.log(count(3), count("3" as any), count(undefined as any), count(2.5));
console.log(shift(1), shift("1" as any), shift([] as any));
console.log(add(-0, -0), 1 / add(-0, -0), add(NaN, 1), add(1e308, 1e308), add(0.1, 0.2));
class Base { take(v: number | string): string { return "base " + v; } }
class Child extends Base { take(v: number): string { return "child " + (v * 2); } }
const base: Base = new Child();
console.log(base.take("q"), base.take(4));
"#,
    )]);
    let (output, functions) = hinted_and_plain(&p, "main.ts");
    assert_eq!(
        output,
        "3 a1 23\nNaN 6 NaN 40\n6 1 NaN 3n\nx1 5\nNaN 7 1 -2\n3 3 0 3\n4 22 2\n-0 -Infinity NaN Infinity 0.30000000000000004\nchild NaN child 8\n"
    );
    assert!(functions >= 4, "{functions} typed entries");
}

#[test]
fn hinted_field_arithmetic_keeps_untyped_behavior() {
    // nbody-style updates of `number` fields in a hinted function: field
    // reads feed operators as split pairs and accumulators are pair locals
    // in the guarded specialization. Strings, getters, deleted fields, a
    // string `dt` and BigInt bodies contradict the declared types.
    let p = Project::new(&[(
        "main.ts",
        r#"
interface Body { x: number; v: number; m: number }
const bodies: Body[] = [{ x: 1, v: 0.5, m: 2 }, { x: 4, v: -1, m: 3 }, { x: 9, v: 2, m: 1 }];
function step(dt: number): number {
  let e = 0;
  for (let i = 0; i < bodies.length; i++) {
    const a = bodies[i]!;
    let vi = a.v;
    for (let j = i + 1; j < bodies.length; j++) {
      const b = bodies[j]!;
      const dx = a.x - b.x;
      const f = dx * b.m * dt;
      vi -= f;
      b.v += dx * a.m * dt;
      e += dx * dx;
    }
    a.v = vi;
    a.x += dt * vi;
  }
  return e;
}
const show = () => bodies.map((b) => b.x + ":" + b.v).join(" ");
const out: string[] = [];
for (let k = 0; k < 3; k++) out.push(String(step(0.5)));
console.log(out.join(" "), show());
const odd: any = bodies;
odd[1].x = "7";
console.log(String(step(0.25)), show());
odd.push({ get x() { return 2; }, set x(_: number) {}, v: 1, m: 1 });
delete odd[0].m;
console.log(String(step(1)), show());
console.log(String(step("2" as any)), show());
odd.length = 0;
odd.push({ x: 3n, v: 1n, m: 2n }, { x: 1n, v: 0n, m: 1n });
try { step(1n as any); } catch (e) { console.log((e as Error).constructor.name, show()); }
"#,
    )]);
    let (output, functions) = hinted_and_plain(&p, "main.ts");
    assert_eq!(
        output,
        "98 16.625 139.90625 4:-7 4.1875:1.625 2.4375:9.125\n\
         32.2578125 2.71484375:-5.140625 7-0.25390625:-1.015625 5.76953125:13.328125\n\
         NaN NaN:NaN 7-0.25390625NaN:NaN NaN:NaN 2:NaN\n\
         NaN NaN:NaN 7-0.25390625NaNNaN:NaN NaN:NaN 2:NaN\n\
         TypeError 3:1 1:4\n"
    );
    assert!(functions >= 1, "{functions} typed entries");
}

#[test]
fn hinted_inline_fast_paths_keep_untyped_behavior() {
    // The typed copy of a hinted function takes pair arithmetic, pair
    // boxes, property reads and stores and dense Array element reads
    // inline (src/addition_pairs.rs, src/lookups.rs). Undefined, holes,
    // inherited elements, numeric arrays, accessors, frozen objects,
    // strings and BigInts contradict the declared types.
    let p = Project::new(&[(
        "main.ts",
        r#"
interface P { x: number; v: number; m: number }
const items: P[] = [{ x: 1, v: 0, m: 2 }, { x: 2, v: 1, m: 3 }, { x: 3, v: -1, m: 1 }];
function walk(dt: number): number {
  let total = 0;
  for (let i = 0; i < items.length; i++) {
    const a = items[i]!;
    let va = a.v;
    for (let j = i + 1; j < items.length; j++) {
      const b = items[j]!;
      const dx = a.x - b.x;
      const f = dx * b.m * dt;
      va -= f;
      b.v += dx * a.m * dt;
      total += dx * dx * dt;
    }
    a.v = va;
    a.x += dt * va;
  }
  return total;
}
const show = () => Array.from(items, (p: any) => (p === undefined ? "-" : typeof p === "object" ? p.x + ":" + p.v : String(p))).join(",");
const out: string[] = [];
for (const dt of [0.5, 0.75, -0, NaN, 1]) out.push(walk(dt) + " " + show());
console.log(out.join(" | "));
const odd: any = items;
const reset = (...values: any[]) => { odd.length = 0; odd.push(...values); };
const attempt = (dt: any) => { try { console.log(walk(dt), show()); } catch (e) { console.log((e as Error).constructor.name, show()); } };
odd[1] = undefined;
attempt(0.5);
odd[1] = { x: 2, v: 0, m: 1 };
delete odd[2];
attempt(0.5);
(Object.prototype as any)[2] = { x: 9, v: 9, m: 9 };
attempt(0.5);
delete (Object.prototype as any)[2];
reset({ x: 1.5, v: 2.5, m: 1 }, { x: 0, v: 1, m: 2 });
attempt(0.5);
reset(1.5, 2.5);
attempt(0.5);
reset({ get x() { return 4; }, set x(_: number) {}, v: "s", m: 2 }, { x: 1, v: 2, m: 3 });
attempt(2);
reset({ x: 1n, v: 2n, m: 1n }, { x: 3n, v: 1n, m: 1n });
attempt(1n);
reset({ x: 1, v: 1, m: 1 }, Object.freeze({ x: 2, v: 2, m: 2 }));
attempt(0.5);
reset({ x: 1, v: 1, m: 1 }, { x: 2, v: 2, m: 2 });
attempt("0.5");
"#,
    )]);
    let (output, functions) = hinted_and_plain(&p, "main.ts");
    assert_eq!(output, "3 2.25:2.5,2.25:0.5,0.75:-4.5 | 3.375 3.28125:1.375,1.78125:-0.625,1.59375:1.125 | 0 3.28125:1.375,1.78125:-0.625,1.59375:1.125 | NaN NaN:NaN,NaN:NaN,NaN:NaN | NaN NaN:NaN,NaN:NaN,NaN:NaN\nTypeError NaN:NaN,-,NaN:NaN\nTypeError NaN:NaN,2:NaN,-\nNaN NaN:NaN,NaN:NaN,NaN:NaN\n1.125 2:1,0.875:1.75\nTypeError 1.5,2.5\n18 4:NaN,29:14\nTypeError 1:2,3:-1\nTypeError 1:1,2:2\n0.5 2:2,2.75:1.5\n");
    assert!(functions >= 1, "{functions} typed entries");
    let bundle = p.bundle("main.ts").unwrap();
    let hinted = offscript::compile_javascript_with_hints(&bundle.javascript, Default::default(), &bundle.hints).unwrap();
    assert!(reported(&hinted.wat, "inline_pair_calls") > 0, "no inline fast paths");
}

#[test]
fn typed_programs_inline_small_methods_exactly() {
    // In a program with type hints, small functions without a typed copy
    // (methods, whose parameters are objects) take the inline fast paths
    // throughout (src/numeric_locals.rs `inline_everywhere`). Strings,
    // accessors, missing fields, BigInts, frozen objects, proxies, valueOf,
    // inherited fields and foreign receivers contradict the declared types.
    let p = Project::new(&[(
        "main.ts",
        r#"
class Vec {
  x: number; y: number;
  constructor(x: number, y: number) { this.x = x; this.y = y; }
  add(o: Vec): Vec { return new Vec(this.x + o.x, this.y * o.y); }
  scaleInto(o: Vec, k: Vec): void { o.x = this.x * k.x; o.y -= k.y; }
  norm(): number { return this.x * this.x + this.y * this.y; }
}
function run(n: number): string {
  let acc = new Vec(1, 1);
  const step = new Vec(0.5, 2);
  for (let i = 0; i < n; i++) acc = acc.add(step);
  return acc.x + "," + acc.y + "," + acc.norm();
}
const show = (v: any) => String(v.x) + "/" + String(v.y);
console.log(run(3));
const base = new Vec(2, 3);
const odd: any[] = [
  { x: "1", y: "2" },
  { get x() { return 4; }, y: 1 },
  { y: 5 },
  { x: 1n, y: 2n },
  Object.freeze({ x: 1, y: 2 }),
  new Proxy({ x: 3, y: 4 }, {}),
  { x: { valueOf() { return 7; } }, y: [3] },
];
for (const o of odd) {
  try { console.log(show(base.add(o)), String(base.norm())); } catch (e) { console.log((e as Error).constructor.name); }
}
for (const o of odd) {
  const target: any = { x: 0, y: 10 };
  try { base.scaleInto(target, o); console.log(show(target)); } catch (e) { console.log((e as Error).constructor.name, show(target)); }
}
const strange: any = Object.create({ x: 9 });
strange.y = 1;
console.log(show(base.add(strange)), (Vec.prototype.norm as any).call({ x: "3", y: 4 }));
"#,
    )]);
    let (output, _) = hinted_and_plain(&p, "main.ts");
    assert_eq!(output, "2.5,8,70.25\n21/6 13\n6/3 13\nNaN/15 13\nTypeError\n3/6 13\n5/12 13\n9/9 13\n2/8\n8/9\nNaN/5\nTypeError 0/10\n2/8\n6/6\n14/7\n11/3 25\n");
    let bundle = p.bundle("main.ts").unwrap();
    let hinted = offscript::compile_javascript_with_hints(&bundle.javascript, Default::default(), &bundle.hints).unwrap();
    assert!(reported(&hinted.wat, "inline_pair_calls") > 0, "no inline fast paths");
}

#[test]
fn type_hints_follow_functions_across_typed_and_untyped_modules() {
    let p = Project::new(&[
        (
            "math.ts",
            "export function mix(a: number, b: number): number { const m = a * 0.5 + b; return m * m; }\nexport const half = (x: number): number => x / 2;\nexport class Meter { constructor(public at: number) {} step(by: number): number { this.at = this.at + by; return this.at; } }",
        ),
        (
            "untyped.js",
            "import {mix, half, Meter} from './math.ts'; export function run(){ const m = new Meter('m'); return [mix('1', 2), half('8'), m.step(1), m.step('x'), mix(2, 3)].join(','); }",
        ),
        (
            "main.ts",
            "import {run} from './untyped.js'; import {mix, half, Meter} from './math.ts'; enum E { A = 1, B = 2 } function e(v: E): number { return v + 3; }\nconsole.log(run()); console.log(mix(1, 2), half(9), new Meter(1).step(2), e(E.B));",
        ),
    ]);
    let (output, functions) = hinted_and_plain(&p, "main.ts");
    assert_eq!(output, "6.25,4,m1,m1x,16\n6.25 4.5 3 5\n");
    assert!(functions >= 2, "{functions} typed entries");
}

#[test]
fn typed_calls_keep_receivers_exceptions_and_untyped_callers_intact() {
    // Typed calls skip the execution-context protocol only where it is
    // unobservable: arrow and method receivers, exceptions, constructors,
    // defaults, `arguments`, closures, `super`, generators, reassigned and
    // bound callees, and calls from the runtime must all behave as before.
    let p = Project::new(&[(
        "main.ts",
        r#"
function mix(a: number, b: number): number { return a * 0.5 + b; }
function fib(n: number): number { return n < 2 ? n : fib(n - 1) + fib(n - 2); }
function thrower(x: number): number { if (x > 2) { throw new Error("big " + x); } return x * 2; }
function defaulted(x: number = 5): number { return x * 3; }
function viaArguments(x: number): number { return x + arguments.length; }
function maker(k: number): (x: number) => number { return (x: number): number => x * k; }
class Counter {
    total = 0;
    step = (by: number): number => { this.total = this.total + by * 2; return this.total; };
    add(by: number): number { this.total = this.total + by; return this.total; }
}
class Base { scale(v: number): number { return v * 10; } }
class Derived extends Base { scale(v: number): number { return super.scale(v) + 1; } }
function* gen(n: number) { yield n * 2; }
function run(n: number): string {
    const out: (number | string)[] = [];
    for (let i = 0; i < n; i++) { out.push(mix(i, i + 1)); }
    out.push(fib(15));
    try { thrower(1); thrower(5); } catch (e) { out.push(String(e)); }
    out.push(thrower(2));
    out.push(defaulted(), defaulted(2), defaulted(undefined));
    out.push(viaArguments(1), (viaArguments as any)(1, 2, 3));
    const triple = maker(3);
    out.push(triple(4), maker(0.5)(3));
    const c = new Counter();
    out.push(c.add(2), c.step(3), c.add(1));
    const detached = c.step;
    out.push(detached(1), c.total);
    out.push(new Derived().scale(2), new Base().scale(2));
    out.push(gen(4).next().value as number);
    let f = mix;
    out.push(f(2, 2));
    f = ((a: number, b: number): number => a - b) as typeof mix;
    out.push(f(2, 2));
    const viaNew: any = new (mix as any)(1, 2);
    out.push(typeof viaNew, viaNew instanceof (mix as any) ? "instance" : "not");
    const loose: any = mix;
    out.push(loose("a", 1), loose(), loose({ valueOf() { return 4; } }, 1));
    const bound = mix.bind(null, 10);
    out.push(bound(1));
    out.push([1, 2, 3].map((x: number): number => mix(x, x)).join("/"));
    return out.join(",");
}
console.log(run(3));
console.log(run(1));
"#,
    )]);
    let (output, functions, calls) = hinted_calls_and_plain(&p, "main.ts");
    assert!(calls >= 3, "{calls} typed call sites");
    // The expected output is QuickJS's for the emitted JavaScript.
    let tail = "610,Error: big 5,4,15,6,15,2,4,12,1.5,2,8,9,11,11,21,20,8,3,0,object,instance,NaN,NaN,3,6,1.5/3/4.5";
    assert_eq!(output, format!("1,2.5,4,{tail}\n1,{tail}\n"));
    assert!(functions >= 3, "{functions} typed entries");
}

#[test]
fn type_hints_skip_parameter_shapes_they_cannot_read_directly() {
    // Defaults (including ones reading earlier parameters), rest, patterns,
    // optional, more than four, reassigned, captured and shadowed parameters,
    // and TypeScript's `this` parameter, each with values that contradict
    // their types.
    let p = Project::new(&[(
        "main.ts",
        r#"
function later(a: number, b: number = a * 2): number { return a + b; }
function rest(a: number, ...more: number[]): number { return a + more.length; }
function pattern({ x }: { x: number }, y: number): number { return x * y; }
function pair([p, q]: [number, number], s: number): number { return (p + q) * s; }
function optional(a: number, b?: number): number { return b === undefined ? a : a + b; }
function five(a: number, b: number, c: number, d: number, e: number): number { return a + b + c + d + e; }
function reassign(a: number): number { a = a * 2; if (a > 10) { a = 0; } return a + 1; }
function captured(a: number): () => number { return () => a * 3; }
function shadow(a: number): number { { const a = 7; return a; } }
function sloppyThis(this: { k: number } | void, a: number): number { return a + (this ? (this as { k: number }).k : 0); }
const out: (number | string)[] = [];
out.push(later(1), later(1, 5), later("1" as any));
out.push(rest(1), rest(1, 2, 3), rest("1" as any, 2));
out.push(pattern({ x: 2 }, 3), pattern({ x: "2" as any }, 3));
out.push(pair([1, 2], 3), pair([1, "2" as any], 3));
out.push(optional(1), optional(1, 2), optional("1" as any, 2));
out.push(five(1, 2, 3, 4, 5), five(1, 2, 3, 4, "5" as any));
out.push(reassign(3), reassign(6), reassign("3" as any));
out.push(captured(2)(), captured("2" as any)());
out.push(shadow(1));
out.push(sloppyThis(1), sloppyThis.call({ k: 4 }, 1));
for (let i = 0; i < 3; i++) { out.push(later(i), five(i, i, i, i, i), reassign(i)); }
console.log(out.join(","));
"#,
    )]);
    let (output, _) = hinted_and_plain(&p, "main.ts");
    // QuickJS's output for the emitted JavaScript.
    assert_eq!(
        output,
        "3,6,12,1,3,11,6,6,9,36,1,3,12,15,105,7,1,7,6,6,7,1,5,0,0,1,3,5,3,6,10,5\n"
    );
}

#[test]
fn hinted_functions_print_their_source_text() {
    // `add` gets an inline typed entry, `sum` a separate typed function that
    // `add`'s typed call site reaches, and `maker`'s arrow is created on both
    // the typed and the generic path. Each prints the emitted JavaScript's
    // slice, with its arity, as it does without hints (docs/function-tostring.md).
    let p = Project::new(&[(
        "main.ts",
        r#"
function add(x: number, y: number): number { return x + y; }
function sum(n: number): number {
    let t = 0;
    for (let i = 0; i < n; i++) { t = add(t, i); }
    return t;
}
function maker(k: number): (v: number) => number {
    const inner = (v: number): number => v * k;
    return inner;
}
const loose: any = "s";
console.log(add(1, 2), sum(10), add(loose, 1), maker(3)(4));
console.log(add.toString());
console.log(String(sum));
console.log(maker(2).toString(), maker(loose).toString());
console.log(add.length, sum.length, maker.length, maker(1).length);
"#,
    )]);
    let (output, functions, calls) = hinted_calls_and_plain(&p, "main.ts");
    assert!(functions >= 3 && calls >= 1, "{functions} typed functions, {calls} typed calls");
    assert_eq!(
        output,
        "3 45 s1 12\n\
         function add(x, y) { return x + y; }\n\
         function sum(n) {\n    let t = 0;\n    for (let i = 0; i < n; i++) {\n        t = add(t, i);\n    }\n    return t;\n}\n\
         (v) => v * k (v) => v * k\n\
         2 1 1 1\n"
    );
}

#[test]
fn typed_array_hints_keep_every_element_access_exact() {
    // Element reads become Numbers with `undefined` as NaN only where the
    // value is converted with ToNumber anyway. Out-of-bounds, non-integer
    // and -0 indices, NaN elements, a subclass overriding `length`, a
    // resized and a detached buffer mid-loop, other element kinds, a
    // prototype getter on an index, and values that are not typed arrays
    // (an Array, an object with valueOf, a BigInt64Array, a DataView, a
    // Proxy) all behave as without hints.
    let p = Project::new(&[(
        "main.ts",
        r#"
function total(x: Float64Array, n: number): number {
    let s = 0;
    for (let i = 0; i < n; i++) { s = s + x[i]!; }
    return s;
}
function scaled(dst: Float64Array, src: Float64Array, k: number): void {
    for (let i = 0; i < dst.length; i++) { dst[i]! = src[i]! * k; }
}
function probe(x: Float64Array, i: number): string {
    const v = x[i];
    const w = x[i]!;
    return [v === undefined, typeof x[i], w * 2, "s" + x[i], x[i]! > -1, x[i]! | 0, -x[i]!, x[i] ? "t" : "f"].join(" ");
}
function shrink(x: Float64Array, n: number): number {
    let s = 0;
    for (let i = 0; i < n; i++) {
        if (i === 2) { (x.buffer as any).resize(16); }
        s = s + x[i]!;
        x[i]! = s;
    }
    return s;
}
function detach(x: Float64Array, n: number): number {
    let s = 0;
    for (let i = 0; i < n; i++) {
        if (i === 1) { (x.buffer as any).transfer(); }
        s = s + (x[i]! + 1);
        x[i]! = 7;
    }
    return s;
}
function mix(x: Float32Array, y: Uint32Array, z: Int16Array, n: number): number {
    let s = 0;
    for (let i = 0; i < n; i++) { z[i]! = y[i]! + x[i]!; s = s + z[i]! + y[i]!; }
    return s;
}
const out: string[] = [];
const a = new Float64Array([1.5, 2.5, NaN, -0, 4]);
out.push(String(total(a, 5)), String(total(a, 6)), String(total(a, 2)));
for (const i of [0, 2, 3, 4, 5, -1, 1.5, -0, NaN, Infinity, 2 ** 32]) out.push(probe(a, i));
class Sub extends Float64Array { get length(): number { return 2; } }
const sub = new Sub([1, 2, 3]);
out.push(String(total(sub, 3)));
const b = new Float64Array(5);
scaled(b, a, 2); out.push(Array.from(b).join(","));
scaled(sub, a, 3); out.push(Array.from(sub).join(","));
out.push(String(total([1, 2, "3"] as any, 3)), String(total({ length: 2, 0: 1, 1: { valueOf() { out.push("valueOf"); return 5; } } } as any, 2)));
try { total(new BigInt64Array([1n, 2n]) as any, 2); } catch (e) { out.push((e as Error).constructor.name); }
out.push(String(total(new DataView(new ArrayBuffer(16)) as any, 2)));
const logged = new Proxy(new Float64Array([9, 8]), { get(t, k, r) { out.push("get " + String(k)); return Reflect.get(t, k); } });
out.push(String(total(logged as any, 2)));
Object.defineProperty(Float64Array.prototype, "7", { get() { out.push("proto getter"); return 100; }, configurable: true });
out.push(String(total(a, 8)));
delete (Float64Array.prototype as any)[7];
const grow = new Float64Array(new (ArrayBuffer as any)(32, { maxByteLength: 64 }));
grow.set([1, 2, 3, 4]);
out.push(String(shrink(grow, 4)), Array.from(grow).join(","));
out.push(String(detach(new Float64Array([1, 2, 3]), 3)));
const f = new Float32Array([0.1, 1e40, -2]);
const u = new Uint32Array([4294967295, 1, 2]);
const z = new Int16Array(3);
out.push(String(mix(f, u, z, 4)), Array.from(z).join(","));
out.push(String(total(new Uint8ClampedArray([255, 1]) as any, 2)), String(total(new Int8Array([-1, -128]) as any, 3)));
console.log(out.join("\n"));
"#,
    )]);
    let bundle = p.bundle("main.ts").unwrap();
    let hinted = offscript::compile_javascript_with_hints(
        &bundle.javascript,
        Default::default(),
        &bundle.hints,
    )
    .unwrap();
    assert_eq!(reported(&hinted.wat, "hinted_functions"), 5);
    assert!(reported(&hinted.wat, "element_accesses") >= 10);
    let (output, _) = hinted_and_plain(&p, "main.ts");
    // QuickJS's output for the emitted JavaScript.
    assert_eq!(
        output,
        "NaN\n\
         NaN\n\
         4\n\
         false number 3 s1.5 true 1 -1.5 t\n\
         false number NaN sNaN false 0 NaN f\n\
         false number 0 s0 true 0 0 f\n\
         false number 8 s4 true 4 -4 t\n\
         true undefined NaN sundefined false 0 NaN f\n\
         true undefined NaN sundefined false 0 NaN f\n\
         true undefined NaN sundefined false 0 NaN f\n\
         false number 3 s1.5 true 1 -1.5 t\n\
         true undefined NaN sundefined false 0 NaN f\n\
         true undefined NaN sundefined false 0 NaN f\n\
         true undefined NaN sundefined false 0 NaN f\n\
         6\n\
         3,5,NaN,0,8\n\
         4.5,7.5,3\n\
         valueOf\n\
         33\n\
         6\n\
         TypeError\n\
         NaN\n\
         get 0\n\
         get 1\n\
         17\n\
         NaN\n\
         NaN\n\
         1,3\n\
         NaN\n\
         NaN\n\
         -1,0,0\n\
         256\n\
         NaN\n"
    );
}

#[test]
fn typed_array_facts_stay_off_where_they_rewrite_nothing() {
    // `at` has no loop and `run` only passes its array on: neither takes
    // the typed-array guard, so both keep their typed functions and typed
    // calls (the guard would cost every call and gain nothing). `sum`
    // reads elements in a loop and takes it.
    let p = Project::new(&[(
        "main.ts",
        r#"
function at(a: Float64Array, i: number): number { return a[i]! * 2; }
function run(f: Float64Array, n: number): number {
    let s = 0;
    for (let i = 0; i < n; i++) { s = s + at(f, i & 3); }
    return s;
}
function sum(f: Float64Array, n: number): number {
    let s = 0;
    for (let i = 0; i < n; i++) { s = s + f[i]!; }
    return s;
}
const f = new Float64Array([1, 2, 3, 4]);
console.log(run(f, 10), sum(f, 4), sum(f, 5), at([1, 2] as any, 1));
"#,
    )]);
    let bundle = p.bundle("main.ts").unwrap();
    let hinted = offscript::compile_javascript_with_hints(
        &bundle.javascript,
        Default::default(),
        &bundle.hints,
    )
    .unwrap();
    assert_eq!(reported(&hinted.wat, "typed_functions"), 2, "at and run");
    assert!(reported(&hinted.wat, "element_accesses") >= 1, "sum");
    let (output, _) = hinted_and_plain(&p, "main.ts");
    assert_eq!(output, "46 10 NaN 4\n");
}

#[test]
fn typed_array_hints_read_and_write_shared_views() {
    // A view of a SharedArrayBuffer is a typed array with Number elements:
    // the guard passes and the element helpers take their shared path.
    let p = Project::new(&[(
        "main.ts",
        r#"
function total(x: Float64Array, n: number): number {
    let s = 0;
    for (let i = 0; i < n; i++) { s = s + x[i]!; }
    return s;
}
function scaled(dst: Float64Array, src: Float64Array, k: number): void {
    for (let i = 0; i < dst.length; i++) { dst[i]! = src[i]! * k; }
}
function wrap(x: Int8Array, n: number): number {
    let s = 0;
    for (let i = 0; i < n; i++) { x[i]! = x[i]! + 100; s = s + x[i]!; }
    return s;
}
const shared = new Float64Array(new SharedArrayBuffer(32));
shared.set([1.5, 2.5, 3.5]);
const copy = new Float64Array(new SharedArrayBuffer(32));
scaled(copy, shared, 2);
const bytes = new Int8Array(new SharedArrayBuffer(4));
bytes.set([1, 50, -100, 127]);
console.log(total(shared, 4), total(shared, 5), Array.from(copy).join(), wrap(bytes, 4), Array.from(bytes).join());
"#,
    )]);
    let bundle = p.bundle("main.ts").unwrap();
    let hinted = offscript::compile_javascript_with_hints(
        &bundle.javascript,
        Default::default(),
        &bundle.hints,
    )
    .unwrap();
    assert_eq!(reported(&hinted.wat, "hinted_functions"), 3);
    let (output, _) = hinted_and_plain(&p, "main.ts");
    // QuickJS's output for the emitted JavaScript.
    assert_eq!(output, "7.5 NaN 3,5,7,0 -34 101,-106,0,-29\n");
}

#[test]
fn const_snapshot_hints_hold_or_fall_back() {
    // `const data = this.data` and `const k = this.scale` at the top of a
    // method carry their types: the guard runs after the last snapshot
    // before the first loop (`later`'s follows an `if`). A field that is an
    // Array, a string, a Proxy, a getter or a BigInt64Array, a snapshot
    // returned as is, declared in a nested block or captured by a closure
    // all behave as without hints.
    let p = Project::new(&[(
        "main.ts",
        r#"
class Field {
    data: Float64Array; scale: number; label: string;
    constructor(data: Float64Array, scale: number) { this.data = data; this.scale = scale; this.label = "f"; }
    total(): number {
        const data = this.data, scale = this.scale, length = data.length;
        let s = 0;
        for (let i = 0; i < length; i++) { s = s + data[i]! * scale; }
        return s;
    }
    smooth(): void {
        const d = this.data;
        const k = this.scale;
        let last = d[0]!;
        for (let i = 1; i < d.length; i++) { last = (last + d[i]!) * k; d[i]! = last; }
    }
    first(): number | undefined {
        const d = this.data;
        let v = d[0];
        for (let i = 0; i < 2; i++) { v = d[i + 10]; }
        return v;
    }
    later(): number {
        if (this.label === "skip") { return -1; }
        const d = this.data;
        let s = 0;
        for (let i = 0; i < d.length; i++) { s = s + d[i]!; }
        return s;
    }
    nested(): number {
        let s = 0;
        {
            const d = this.data;
            for (let i = 0; i < d.length; i++) { s = s + d[i]!; }
        }
        return s;
    }
    captured(): () => number {
        const d = this.data;
        let s = 0;
        for (let i = 0; i < d.length; i++) { s = s + d[i]!; }
        return () => s + d.length;
    }
}
const out: string[] = [];
const good = new Field(new Float64Array([1, 2, 3, 4]), 2);
out.push(String(good.total()), String(good.first()), String(good.later()), String(good.nested()), String(good.captured()()));
good.smooth(); out.push(Array.from(good.data).join());
const array = new Field([1, 2, "3"] as any, 2);
out.push(String(array.total()), String(array.first()), String(array.later()), String(array.nested()));
array.smooth(); out.push(String((array.data as any).join()));
const text = new Field(new Float64Array([1, 2]), "3" as any);
out.push(String(text.total()));
text.smooth(); out.push(Array.from(text.data).join());
const proxied = new Field(new Proxy(new Float64Array([5, 6]), { get(t, k) { out.push("get " + String(k)); return Reflect.get(t, k); } }) as any, 1);
out.push(String(proxied.total()));
const getter = new Field(new Float64Array([1]), 1);
Object.defineProperty(getter, "data", { get() { out.push("data getter"); return new Float64Array([7, 8]); } });
out.push(String(getter.total()), String(getter.later()));
const big = new Field(new BigInt64Array([1n, 2n]) as any, 1);
try { big.total(); } catch (e) { out.push((e as Error).constructor.name); }
console.log(out.join("\n"));
"#,
    )]);
    let bundle = p.bundle("main.ts").unwrap();
    let hinted = offscript::compile_javascript_with_hints(
        &bundle.javascript,
        Default::default(),
        &bundle.hints,
    )
    .unwrap();
    assert_eq!(reported(&hinted.wat, "hinted_functions"), 3, "total, smooth and later");
    assert!(reported(&hinted.wat, "element_accesses") >= 4);
    let (output, _) = hinted_and_plain(&p, "main.ts");
    // QuickJS's output for the emitted JavaScript.
    assert_eq!(
        output,
        "20\n\
         undefined\n\
         10\n\
         10\n\
         14\n\
         1,6,18,44\n\
         12\n\
         undefined\n\
         33\n\
         33\n\
         1,6,126\n\
         9\n\
         1,9\n\
         get length\n\
         get 0\n\
         get 1\n\
         11\n\
         data getter\n\
         data getter\n\
         15\n\
         15\n\
         TypeError\n"
    );
}

#[test]
fn loop_free_typed_array_functions_with_several_accesses_take_the_fact() {
    // Six element reads and three writes without a loop earn the guard back.
    // Short, non-typed-array and other-kind arguments behave as without hints.
    let p = Project::new(&[(
        "main.ts",
        r#"
function add(out: Float64Array, a: Float64Array, b: Float64Array): Float64Array {
    out[0] = a[0]! + b[0]!;
    out[1] = a[1]! + b[1]!;
    out[2] = a[2]! + b[2]!;
    return out;
}
const a = new Float64Array([1, 2, 3]), b = new Float64Array([0.5, 0.5, 0.5]);
const results: string[] = [];
results.push(Array.from(add(new Float64Array(3), a, b)).join());
results.push(Array.from(add(new Float64Array(2), a, b)).join());
results.push(Array.from(add(new Float64Array(3), new Float64Array(1), b)).join());
results.push((add([0, 0, 0] as any, a, b) as any).join());
results.push((add([0, 0, 0] as any, ["x", "y", "z"] as any, b) as any).join());
results.push(Array.from(add(new Int8Array(3) as any, new Float32Array([1.5, 200, -1]) as any, b)).join());
console.log(results.join(" | "));
"#,
    )]);
    let bundle = p.bundle("main.ts").unwrap();
    let hinted = offscript::compile_javascript_with_hints(
        &bundle.javascript,
        Default::default(),
        &bundle.hints,
    )
    .unwrap();
    assert!(reported(&hinted.wat, "element_accesses") >= 9);
    let (output, _) = hinted_and_plain(&p, "main.ts");
    // QuickJS's output for the emitted JavaScript.
    assert_eq!(output, "1.5,2.5,3.5 | 1.5,2.5 | 0.5,NaN,NaN | 1.5,2.5,3.5 | x0.5,y0.5,z0.5 | 2,-56,0\n");
}

#[test]
fn const_typed_array_locals_take_facts_unless_replaced() {
    // `const p = new Float64Array(3)` locals (the `new` lowering branches
    // before the loop) take the fact; with the global replaced, the
    // constructed values are Arrays and the generic body runs.
    let p = Project::new(&[(
        "main.ts",
        r#"
function step(n: number): string {
    const p = new Float64Array(3), v = new Float64Array([1, 2, 3]), t = new Float64Array(3);
    for (let i = 0; i < n; i++) {
        p[0] = p[0]! + v[0]! * 0.5; p[1] = p[1]! + v[1]! * 0.5; p[2] = p[2]! + v[2]! * 0.5;
        t[0] = t[0]! + p[0]!; t[1] = t[1]! + p[1]!; t[2] = t[2]! + p[2]!;
    }
    return Array.from(t).join() + ";" + Array.from(p).join();
}
const before = step(4);
const original = Float64Array;
(globalThis as any).Float64Array = function (init: any) { return Array.isArray(init) ? init.map(String) : [0, 0, 0]; };
const replaced = step(2);
(globalThis as any).Float64Array = original;
console.log(before + " | " + replaced + " | " + step(1));
"#,
    )]);
    let bundle = p.bundle("main.ts").unwrap();
    let hinted = offscript::compile_javascript_with_hints(
        &bundle.javascript,
        Default::default(),
        &bundle.hints,
    )
    .unwrap();
    assert!(reported(&hinted.wat, "element_accesses") >= 12);
    let (output, _) = hinted_and_plain(&p, "main.ts");
    // QuickJS's output for the emitted JavaScript.
    assert_eq!(output, "5,10,15;2,4,6 | 1.5,3,4.5;1,2,3 | 0.5,1,1.5;0.5,1,1.5\n");
}

/// A project with packages in `node_modules`: a scoped ESM package with
/// conditional and pattern `"exports"`, a package found through `"module"`
/// and `"main"`, and a CommonJS package that requires a relative file, a
/// JSON file and another package.
fn packages(p: &Project) {
    p.write(
        "node_modules/@acme/esm/package.json",
        r#"{"name":"@acme/esm","type":"module","exports":{".":{"types":"./index.d.ts","require":"./index.cjs","import":"./index.js"},"./tools/*":{"import":"./tools/*.js"},"./private/*":null}}"#,
    );
    p.write("node_modules/@acme/esm/index.js", "import { shout } from '@acme/esm/tools/text'; export const greet = (n) => shout('hello ' + n); export default 'esm-default';");
    p.write("node_modules/@acme/esm/index.cjs", "throw new Error('the require condition must not be chosen');");
    p.write("node_modules/@acme/esm/tools/text.js", "export function shout(s) { return s.toUpperCase(); }");
    p.write("node_modules/@acme/esm/private/secret.js", "export default 1;");
    p.write("node_modules/fields/package.json", r#"{"main":"./main.js","module":"./module.mjs"}"#);
    p.write("node_modules/fields/module.mjs", "export const which = 'module field';");
    p.write("node_modules/fields/main.js", "exports.which = 'main field';");
    p.write("node_modules/cjs/package.json", r#"{"name":"cjs","main":"lib"}"#);
    p.write(
        "node_modules/cjs/lib/index.js",
        "'use strict';\nconst helper = require('./helper');\nconst data = require('../data.json');\nconst dep = require('dep');\nlet optional; try { optional = require('not-installed'); } catch (e) { optional = e.code; }\nexports.add = (a, b) => helper.twice(a) + b;\nexports.version = data.version;\nexports.dep = dep;\nexports.optional = optional;\nexports.self = this === module.exports && typeof __filename === 'string' && __dirname.endsWith('lib');\n",
    );
    p.write("node_modules/cjs/lib/helper.js", "module.exports = { twice(n) { return n * 2; } };");
    p.write("node_modules/cjs/data.json", r#"{"version":"1.2.3"}"#);
    p.write("node_modules/dep/index.js", "module.exports = function dep() { return 'dep'; };");
}

#[test]
fn http_modules_select_web_packages_and_only_define_unbound_node_env_reads() {
    let p = Project::new(&[
        ("main.js", "import {mode, literal, local, inner} from 'pkg';\nexport function user() { return process.env.NODE_ENV; }\nconsole.log(mode, literal, local({env:{NODE_ENV:'local'}}), inner, typeof process);"),
        ("node_modules/pkg/package.json", r#"{"type":"module","exports":{"node":"./node.js","worker":"./worker.js","default":"./other.js"}}"#),
        ("node_modules/pkg/node.js", "export const mode = process.env.NODE_ENV, literal = '', inner = ''; export function local() {}"),
        ("node_modules/pkg/worker.js", r#"
            export { inner } from 'nested';
            export const mode = process.env.NODE_ENV;
            export const literal = 'process.env.NODE_ENV';
            export function local(process) { return process.env.NODE_ENV; }
            export function untouched() { process.env.NODE_ENV = 'new'; delete process.env.NODE_ENV; }
        "#),
        ("node_modules/nested/package.json", r#"{"exports":{"browser":"./browser.cjs","node":"./node.cjs"}}"#),
        ("node_modules/nested/browser.cjs", "exports.inner = process.env.NODE_ENV;"),
    ]);
    let (graph, _) = offscript::modules::bundle_native_http(&p.0.join("main.js"), Language::JavaScript).unwrap().unwrap();
    assert!(graph.modules[0].1.contains("process.env.NODE_ENV"));
    let (_, worker) = graph.modules.iter().find(|(key, _)| key.ends_with("worker.js")).unwrap();
    assert!(worker.contains("process.env.NODE_ENV = 'new'; delete process.env.NODE_ENV;"));
    let artifact = offscript::module_bundle::compile_graph(graph, Default::default()).unwrap();
    assert_eq!(offscript::execute_javascript(&artifact.wasm).unwrap(), "production process.env.NODE_ENV local production undefined\n");
    let (script, _) = p.native("main.js").unwrap().unwrap();
    assert!(script.modules.iter().any(|(key, src)| key.ends_with("node.js") && src.contains("process.env.NODE_ENV")));
}

#[test]
fn commonjs_reexports_follow_conditional_entries_and_generated_barrels() {
    let p = Project::new(&[
        ("main.ts", r#"
            import lib, { active, other, native } from 'branch';
            import { answer, render } from 'facade';
            import * as ns from 'facade';
            console.log(active, other, native, answer, render(), 'ignored' in ns, 'default' in ns);
            lib.active = 99;
            console.log(active);
        "#),
        ("node_modules/branch/index.js", r#"
            if (true) module.exports = require('./prod');
            else module.exports = require('./dev');
            try { module.exports.native = require('./addon.node') }
            catch (e) { module.exports.native = e.code; }
        "#),
        ("node_modules/branch/prod.js", "exports.active = 42;"),
        ("node_modules/branch/dev.js", "exports.active = -1; exports.other = 11;"),
        ("node_modules/branch/addon.node", "invalid addon data"),
        ("node_modules/facade/package.json", r#"{"main":"./index.mjs"}"#),
        ("node_modules/facade/index.mjs", "export * from './index.js'"),
        ("node_modules/facade/index.js", "module.exports = require('./barrel');"),
        ("node_modules/facade/barrel.js", r#"
            var api = require('./api');
            exports.render = () => 'ok';
            Object.keys(api).forEach(function (k) {
                if (k !== 'default' && !Object.prototype.hasOwnProperty.call(exports, k)) exports[k] = api[k];
            });
            function unused(require) { module.exports = require('./ignored'); }
        "#),
        ("node_modules/facade/api.js", "exports['answer'] = 42; exports.render = () => 'shadowed';"),
        ("node_modules/facade/ignored.js", "exports.ignored = true;"),
    ]);
    let expected = "42 undefined MODULE_NOT_FOUND 42 ok false false\n42\n";
    assert_eq!(p.run("main.ts"), expected);
    // The dynamic file loader must discover the same names before the
    // dependencies have been loaded, including repeated forwarding.
    fs::copy(p.0.join("main.ts"), p.0.join("main.mjs")).unwrap();
    let entry = offscript::units::compile_module_entry(&p.0.join("main.mjs")).unwrap();
    let options = offscript::RunOptions { stream_output: false, ..Default::default() };
    assert_eq!(offscript::run_program(&entry.wasm, options).unwrap(), expected);
}

#[test]
fn checked_typescript_imports_esm_and_commonjs_packages_from_node_modules() {
    let p = Project::new(&[
        ("util.ts", "export function label(s: string): string { return '[' + s + ']'; }"),
        (
            "main.ts",
            "import { greet } from '@acme/esm';\n\
             import esmDefault from '@acme/esm';\n\
             import { shout } from '@acme/esm/tools/text';\n\
             import { which } from 'fields';\n\
             import cjs, { add, version } from 'cjs';\n\
             import { label } from './util';\n\
             const sum: number = add(2, 3);\n\
             console.log(label(greet('ts')), esmDefault, shout('x'));\n\
             console.log(which, sum, version, cjs.dep(), cjs.optional, cjs.self, cjs.add === add);\n",
        ),
    ]);
    packages(&p);
    let (graph, sources) = p.native("main.ts").unwrap().unwrap();
    assert!(sources.iter().any(|s| s.ends_with("node_modules/cjs/lib/helper.js")), "{sources:?}");
    let artifact = offscript::module_bundle::compile_graph(graph, Default::default()).unwrap();
    assert_eq!(
        offscript::execute_javascript(&artifact.wasm).unwrap(),
        "[HELLO TS] esm-default X\nmodule field 7 1.2.3 dep MODULE_NOT_FOUND true true\n"
    );
    // Types are still checked where they are known; package imports are `any`.
    p.write("main.ts", "import { add } from 'cjs';\nconst n: number = 'wrong';\nconsole.log(add, n);\n");
    assert!(p.native("main.ts").is_err());
    // Unexported subpaths, missing packages, and the CommonJS bundle (HTTP)
    // reject package imports.
    for source in [
        "import secret from '@acme/esm/private/secret'; console.log(secret);",
        "import missing from 'not-installed'; console.log(missing);",
    ] {
        p.write("main.ts", source);
        let error = format!("{:#}", p.native("main.ts").err().unwrap());
        assert!(error.contains("not defined by \"exports\"") || error.contains("cannot find package"), "{error}");
    }
    p.write("main.ts", "import { add } from 'cjs'; console.log(add(1, 1));");
    assert!(p.bundle("main.ts").is_err());
}

#[test]
fn javascript_module_graphs_resolve_packages_and_extensionless_files() {
    let p = Project::new(&[
        ("lib/index.js", "export const fromIndex = 'index';"),
        ("tools.js", "export const tool = 'tool';"),
        ("legacy.cjs", "module.exports = { legacy: require('./lib/data.json').n + 1 };"),
        ("lib/data.json", r#"{"n": 41}"#),
        (
            "main.mjs",
            "import { fromIndex } from './lib';\n\
             import { tool } from './tools';\n\
             import legacy from './legacy.cjs';\n\
             import { greet } from '@acme/esm';\n\
             import { add, version } from 'cjs';\n\
             console.log(fromIndex, tool, legacy.legacy, greet('js'), add(1, 1), version);\n",
        ),
    ]);
    packages(&p);
    let expected = "index tool 42 HELLO JS 3 1.2.3\n";
    // Bundled whole, as `compile` does.
    let artifact = offscript::module_bundle::compile(&p.0.join("main.mjs"), Default::default()).unwrap();
    assert_eq!(offscript::execute_javascript(&artifact.wasm).unwrap(), expected);
    // Loaded at run time by the CLI host, as `run` does.
    let entry = offscript::units::compile_module_entry_with_options(&p.0.join("main.mjs"), Default::default()).unwrap();
    let options = offscript::RunOptions { stream_output: false, ..Default::default() };
    assert_eq!(offscript::run_program(&entry.wasm, options).unwrap(), expected);
}

/// `run --node-compat` has the host's real filesystem: node:fs and
/// node:fs/promises round-trip files, and CommonJS packages require
/// built-ins.
#[test]
fn node_compat_runs_have_real_filesystem_access() {
    let p = Project::new(&[]);
    p.write("node_modules/reader/index.js", "const fs = require('fs'); const path = require('node:path');\nmodule.exports = (dir) => fs.readFileSync(path.join(dir, 'out.txt'), 'utf8');\n");
    let dir = serde_json_string(&p.0.to_string_lossy());
    p.write(
        "main.mjs",
        &format!(
            "import fs from 'node:fs';\n\
             import fsp from 'node:fs/promises';\n\
             import read from 'reader';\n\
             const dir = {dir};\n\
             fs.writeFileSync(dir + '/out.txt', 'hello');\n\
             fs.appendFileSync(dir + '/out.txt', ' world');\n\
             fs.mkdirSync(dir + '/sub/deep', {{ recursive: true }});\n\
             await fsp.writeFile(dir + '/sub/deep/p.txt', 'promised');\n\
             const listed = fs.readdirSync(dir + '/sub').join();\n\
             const promised = await fsp.readFile(dir + '/sub/deep/p.txt', 'utf8');\n\
             const size = fs.statSync(dir + '/out.txt').size;\n\
             let missing; try {{ fs.readFileSync(dir + '/missing'); }} catch (e) {{ missing = e.code; }}\n\
             fs.renameSync(dir + '/sub/deep/p.txt', dir + '/moved.txt');\n\
             fs.rmSync(dir + '/sub', {{ recursive: true }});\n\
             console.log(fs.readFileSync(dir + '/out.txt', 'utf8'), read(dir), listed, promised, size, missing, fs.existsSync(dir + '/sub'), fs.readFileSync(dir + '/moved.txt', 'utf8'));\n"
        ),
    );
    let options = offscript::JavascriptOptions { node_compat: true, ..Default::default() };
    let entry = offscript::units::compile_module_entry_with_options(&p.0.join("main.mjs"), options).unwrap();
    let run = offscript::RunOptions { stream_output: false, ..Default::default() };
    assert_eq!(
        offscript::run_program(&entry.wasm, run).unwrap(),
        "hello world hello world deep promised 11 ENOENT false promised\n"
    );
    assert_eq!(fs::read_to_string(p.0.join("out.txt")).unwrap(), "hello world");
}

#[test]
fn node_create_require_resolves_packages_and_preserves_sync_evaluation() {
    let p = Project::new(&[]);
    p.write("node_modules/pkg/package.json", r#"{"exports":{"import":"./esm.mjs","require":"./cjs.cjs"}}"#);
    p.write("node_modules/pkg/esm.mjs", "export default 'wrong condition';");
    p.write("node_modules/pkg/cjs.cjs", r#"
        globalThis.count++;
        exports.partial = 42;
        if (globalThis.useOptional) require('./unused');
        module.exports = { value: require('./dep') };
    "#);
    p.write("node_modules/pkg/dep.js", "module.exports = require('./cjs.cjs').partial;");
    p.write("node_modules/pkg/unused.js", "throw new Error('unused dependency ran');");
    p.write("async.mjs", "globalThis.asyncRan = true; await 0;");
    p.write("async-parent.mjs", "import './async.mjs';");
    p.write("main.mjs", r#"
        import mod from 'node:module';
        const require = mod.createRequire(import.meta.url);
        globalThis.count = 0;
        const path = require.resolve('pkg');
        console.log(count, path.endsWith('/pkg/cjs.cjs'));
        const pkg = require('pkg');
        console.log(pkg.value, require('pkg') === pkg, require.cache[path].exports === pkg, count);
        try { require('./async-parent.mjs'); } catch (e) { console.log(e.code, !!globalThis.asyncRan); }
        try { require('missing-pkg'); } catch (e) { console.log(e.code); }
    "#);
    let options = offscript::JavascriptOptions { node_compat: true, ..Default::default() };
    let entry = offscript::units::compile_module_entry_with_options(&p.0.join("main.mjs"), options).unwrap();
    let run = offscript::RunOptions { stream_output: false, ..Default::default() };
    assert_eq!(
        offscript::run_program(&entry.wasm, run).unwrap(),
        "0 true\n42 true true 1\nERR_REQUIRE_ASYNC_MODULE false\nMODULE_NOT_FOUND\n"
    );
}

fn serde_json_string(text: &str) -> String {
    let mut out = String::from("'");
    for c in text.chars() {
        match c {
            '\'' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            c => out.push(c),
        }
    }
    out.push('\'');
    out
}
