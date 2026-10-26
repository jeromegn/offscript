use ferroscript::modules::{Language, bundle_file};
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
            "ferroscript-modules-{}-{}",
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
    fn bundle(&self, name: &str) -> anyhow::Result<ferroscript::modules::Bundle> {
        bundle_file(
            &self.0.join(name),
            if name.ends_with(".ts") {
                Language::TypeScript
            } else {
                Language::JavaScript
            },
            false,
        )
    }
    fn run(&self, name: &str) -> String {
        let bundle = self.bundle(name).unwrap();
        let artifact = ferroscript::compile_javascript(&bundle.javascript).unwrap();
        ferroscript::execute_javascript(&artifact.wasm).unwrap()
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
    let error = p.bundle("main.ts").err().unwrap().to_string();
    assert!(
        error.contains("lib.ts") && error.contains("not assignable"),
        "{error}"
    );
    p.write("lib.ts", "export const answer=42;");
    for source in [
        "import {missing} from './lib'; console.log(missing);",
        "import {answer} from './lib'; answer=0;",
        "export {missing} from './lib';",
    ] {
        for name in ["main.ts", "main.js"] {
            p.write(name, source);
            assert!(p.bundle(name).is_err(), "accepted {name}: {source}");
        }
    }
}

#[test]
fn runtime_cycles_are_rejected_but_type_only_cycles_are_erased() {
    let p = Project::new(&[
        (
            "main.ts",
            "import {answer} from './other'; export const value=1; console.log(answer);",
        ),
        (
            "other.ts",
            "import {value} from './main'; export const answer=value;",
        ),
    ]);
    let error = p.bundle("main.ts").err().unwrap().to_string();
    assert!(error.contains("cycle"), "{error}");
    p.write("main.ts","import type {Other} from './other'; export type Main={other?:Other}; console.log('only main');");
    p.write("other.ts","import type {Main} from './main'; export type Other={main?:Main}; console.log('must not run');");
    assert_eq!(p.bundle("main.ts").unwrap().runtime_modules, 1);
    assert_eq!(p.run("main.ts"), "only main\n");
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
        "import * as lib from './lib.ts'; console.log(lib);",
        "export * as lib from './lib.ts';",
        "export {}; import('./lib.ts');",
        "export {}; await Promise.resolve(1);",
        "export {}; console.log(import.meta);",
        "export {}; console.log(arguments);",
        "export {}; const f=()=>arguments;",
        "import('./lib.ts');",
    ] {
        p.write("main.ts", source);
        assert!(p.bundle("main.ts").is_err(), "accepted {source}");
    }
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
