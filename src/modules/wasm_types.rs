//! TypeScript declarations for a `.wasm` import, from the module's core
//! signatures. Types follow the WebAssembly JavaScript API: what
//! `new WebAssembly.Instance(...).exports` holds, not an interface (WIT or
//! otherwise) the binary does not describe.
use anyhow::{Context as _, Result, ensure};
use std::fmt::Write as _;
use wasmparser_runtime::{
    AbstractHeapType, CompositeInnerType, HeapType, Parser, Payload, RefType, UnpackedIndex, ValType, Validator,
    WasmFeatures,
    types::{CoreTypeId, EntityType, Types},
};

/// Validate a core module; its exports in section order, with their types.
fn exports(bytes: &[u8]) -> Result<(Types, Vec<(&str, EntityType)>)> {
    ensure!(bytes.starts_with(b"\0asm"), "not a WebAssembly binary");
    // The version field's upper half is the layer: 1 is a component.
    ensure!(
        bytes.get(6..8) != Some(&[1, 0]),
        "WebAssembly components are not supported; import a core module"
    );
    // The runtime's rules for author modules (web_assembly.rs, `validate`).
    let mut features = WasmFeatures::default();
    features.set(WasmFeatures::MEMORY64, false);
    features.set(WasmFeatures::LEGACY_EXCEPTIONS, true);
    let types = Validator::new_with_features(features)
        .validate_all(bytes)
        .context("invalid WebAssembly module")?;
    let mut exports = Vec::new();
    for payload in Parser::new(0).parse_all(bytes) {
        if let Payload::ExportSection(section) = payload? {
            exports.reserve(section.count() as usize);
            for export in section {
                let export = export?;
                let entity = types
                    .as_ref()
                    .entity_type_from_export(&export)
                    .context("WebAssembly export without a type")?;
                exports.push((export.name, entity));
            }
            break; // A module has one export section.
        }
    }
    Ok((types, exports))
}

/// The module's export names, unmodified, in order. A name may be any
/// Unicode string, so generated JavaScript must quote it.
pub(super) fn export_names(bytes: &[u8]) -> Result<Vec<String>> {
    // Validation has checked the export section; its types are not needed.
    Ok(exports(bytes)?.1.into_iter().map(|(name, _)| name.to_owned()).collect())
}

/// `declare module "specifier" { ... }` with one typed binding per export.
/// Bindings have generated names, exported under quoted ones, so reserved
/// words, `default` and names that are not identifiers need no special case.
#[cfg(test)]
fn declaration(specifier: &str, bytes: &[u8]) -> Result<String> {
    Ok(declare(specifier, bytes)?.0)
}

pub(super) fn declare(specifier: &str, bytes: &[u8]) -> Result<(String, Vec<String>)> {
    let (types, exports) = exports(bytes)?;
    let mut output = format!("declare module {} {{\n", serde_json::to_string(specifier)?);
    let mut names = String::new();
    // Without a `default` export TypeScript lets an ambient module's
    // namespace stand in for one; the marker makes that import an error,
    // which it is at run time.
    if !exports
        .iter()
        .any(|(name, _)| matches!(*name, "default" | "__esModule"))
    {
        output.push_str("  const _m: never;\n");
        names.push_str("_m as __esModule, ");
    }
    for (index, (name, entity)) in exports.iter().enumerate() {
        match entity {
            EntityType::Func(id) | EntityType::FuncExact(id) => function(&mut output, index, &types, *id)?,
            _ => writeln!(output, "  const _{index}: {};", object(&types, entity))?,
        }
        write!(names, "_{index} as {}, ", serde_json::to_string(name)?)?;
    }
    writeln!(output, "  export {{ {names}}};\n}}")?;
    Ok((output, exports.into_iter().map(|(name, _)| name.to_owned()).collect()))
}

fn function(output: &mut String, index: usize, types: &Types, id: CoreTypeId) -> Result<()> {
    let ty = types[id].unwrap_func();
    // Such a function exists but throws a TypeError on every call.
    if ty.params().iter().chain(ty.results()).any(|&ty| opaque(ty)) {
        writeln!(output, "  const _{index}: WebAssembly.UncallableFunction;")?;
        return Ok(());
    }
    write!(output, "  function _{index}(")?;
    for (i, &param) in ty.params().iter().enumerate() {
        write!(
            output,
            "{}p{i}: {}",
            if i == 0 { "" } else { ", " },
            value(types, param)
        )?;
    }
    output.push_str("): ");
    match ty.results() {
        [] => output.push_str("void"),
        [result] => output.push_str(value(types, *result)),
        results => {
            for (i, &result) in results.iter().enumerate() {
                write!(output, "{}{}", if i == 0 { "[" } else { ", " }, value(types, result))?;
            }
            output.push(']');
        }
    }
    output.push_str(";\n");
    Ok(())
}

/// The API object of an export that is not a function.
fn object(types: &Types, entity: &EntityType) -> String {
    match entity {
        EntityType::Memory(memory) if memory.shared => "WebAssembly.Memory<SharedArrayBuffer>".into(),
        EntityType::Memory(_) => "WebAssembly.Memory".into(),
        EntityType::Table(table) => {
            format!("WebAssembly.Table<{}>", value(types, ValType::Ref(table.element_type)))
        }
        EntityType::Global(global) => {
            let ty = match global.content_type {
                ValType::I32 => "WebAssembly.Global<\"i32\">".into(),
                ValType::I64 => "WebAssembly.Global<\"i64\">".into(),
                ValType::F32 => "WebAssembly.Global<\"f32\">".into(),
                ValType::F64 => "WebAssembly.Global<\"f64\">".into(),
                ValType::V128 => "WebAssembly.Global<\"v128\">".into(),
                ty @ ValType::Ref(_) => format!("WebAssembly.GlobalValue<{}>", value(types, ty)),
            };
            if global.mutable { ty } else { format!("Readonly<{ty}>") }
        }
        EntityType::Tag(_) => "WebAssembly.Tag".into(),
        EntityType::Func(_) | EntityType::FuncExact(_) => unreachable!("functions have declarations"),
    }
}

/// Values the JavaScript API refuses to convert in either direction.
fn opaque(ty: ValType) -> bool {
    use AbstractHeapType::{Cont, Exn, NoCont, NoExn};
    match ty {
        ValType::V128 => true,
        ValType::Ref(ty) => {
            matches!(
                ty.heap_type(),
                HeapType::Abstract {
                    ty: Exn | NoExn | Cont | NoCont,
                    ..
                }
            )
        }
        _ => false,
    }
}

/// The JavaScript type of a value, as a parameter and as a result.
fn value(types: &Types, ty: ValType) -> &'static str {
    match ty {
        ValType::I32 | ValType::F32 | ValType::F64 => "number",
        ValType::I64 => "bigint",
        ValType::V128 => "never",
        ValType::Ref(ty) => reference(types, ty),
    }
}

fn reference(types: &Types, ty: RefType) -> &'static str {
    use AbstractHeapType as H;
    let (null, non_null) = match ty.heap_type() {
        HeapType::Abstract { ty, .. } => match ty {
            H::Func => ("Function | null", "Function"),
            // Any JavaScript value; only null is the null reference.
            H::Extern | H::Any => ("unknown", "{} | undefined"),
            H::Eq => ("object | number | null", "object | number"),
            H::Struct | H::Array => ("object | null", "object"),
            H::I31 => ("number | null", "number"),
            H::None | H::NoExtern | H::NoFunc => ("null", "never"),
            H::Exn | H::NoExn | H::Cont | H::NoCont => ("never", "never"),
        },
        HeapType::Concrete(index) | HeapType::Exact(index) => match index {
            UnpackedIndex::Id(id) if matches!(types[id].composite_type.inner, CompositeInnerType::Func(_)) => {
                ("Function | null", "Function")
            }
            _ => ("object | null", "object"),
        },
    };
    if ty.is_nullable() { null } else { non_null }
}

#[cfg(test)]
mod tests {
    use super::{declaration, export_names};
    use crate::modules::{Language, bundle_file, bundle_native, bundle_native_http};
    use std::path::PathBuf;

    const MATH: &str = r#"(module
        (func (export "add") (param i32 i32) (result i32) (i32.add (local.get 0) (local.get 1)))
        (func (export "wide") (param i64) (result i64) (local.get 0))
        (func (export "nothing"))
        (func (export "pair") (result i32 i64) (i32.const 1) (i64.const 2))
        (func (export "vector") (result v128) (v128.const i64x2 0 0))
        (func (export "echo") (param externref) (result externref) (local.get 0))
        (func (export "default") (result f64) (f64.const 1.5))
        (func (export "odd name\"\n\u{2028}") (result f32) (f32.const 2))
        (func (export "__proto__"))
        (memory (export "memory") 1)
        (table (export "table") 1 funcref)
        (global (export "constant") i32 (i32.const 7))
        (global (export "counter") (mut i64) (i64.const 7)))"#;

    #[test]
    fn declarations_follow_core_signatures() {
        let bytes = wat::parse_str(MATH).unwrap();
        assert_eq!(
            export_names(&bytes).unwrap(),
            [
                "add",
                "wide",
                "nothing",
                "pair",
                "vector",
                "echo",
                "default",
                "odd name\"\n\u{2028}",
                "__proto__",
                "memory",
                "table",
                "constant",
                "counter"
            ]
        );
        assert_eq!(
            declaration("x", &bytes).unwrap(),
            "declare module \"x\" {\n\
            \x20 function _0(p0: number, p1: number): number;\n\
            \x20 function _1(p0: bigint): bigint;\n\
            \x20 function _2(): void;\n\
            \x20 function _3(): [number, bigint];\n\
            \x20 const _4: WebAssembly.UncallableFunction;\n\
            \x20 function _5(p0: unknown): unknown;\n\
            \x20 function _6(): number;\n\
            \x20 function _7(): number;\n\
            \x20 function _8(): void;\n\
            \x20 const _9: WebAssembly.Memory;\n\
            \x20 const _10: WebAssembly.Table<Function | null>;\n\
            \x20 const _11: Readonly<WebAssembly.Global<\"i32\">>;\n\
            \x20 const _12: WebAssembly.Global<\"i64\">;\n\
            \x20 export { _0 as \"add\", _1 as \"wide\", _2 as \"nothing\", _3 as \"pair\", _4 as \"vector\", \
            _5 as \"echo\", _6 as \"default\", _7 as \"odd name\\\"\\n\u{2028}\", _8 as \"__proto__\", \
            _9 as \"memory\", _10 as \"table\", _11 as \"constant\", _12 as \"counter\", };\n}\n"
        );
    }

    #[test]
    fn imported_exports_and_reference_types() {
        let bytes = wat::parse_str(
            r#"(module
                (type $callback (func (param i32)))
                (type $point (struct (field i32)))
                (import "env" "f" (func $f (param i64)))
                (import "env" "g" (global $g (mut externref)))
                (import "env" "m" (memory $m 1 2 shared))
                (tag (export "tag") (param i32))
                (func (export "refs") (param (ref $callback) (ref null $point) (ref extern) i31ref nullref))
                (func (export "caught") (param exnref))
                (export "f" (func $f)) (export "g" (global $g)) (export "m" (memory $m)))"#,
        )
        .unwrap();
        let text = declaration("x", &bytes).unwrap();
        for expected in [
            ": WebAssembly.Tag;",
            "(p0: Function, p1: object | null, p2: {} | undefined, p3: number | null, p4: null): void;",
            ": WebAssembly.UncallableFunction;",
            "(p0: bigint): void;",
            ": WebAssembly.GlobalValue<unknown>;",
            ": WebAssembly.Memory<SharedArrayBuffer>;",
            "_m as __esModule, ",
        ] {
            assert!(text.contains(expected), "{expected}: {text}");
        }
    }

    #[test]
    fn malformed_modules_and_components_are_rejected() {
        let error = |bytes: &[u8]| format!("{:#}", export_names(bytes).unwrap_err());
        assert!(error(b"").contains("not a WebAssembly binary"));
        assert!(error(b"\0asm\x01\0\0\0\x07\xff").contains("invalid WebAssembly module"));
        assert!(error(b"\0asm\x0d\0\x01\0").contains("components are not supported"));
        // Well-formed sections, but the body leaves the wrong type.
        let mistyped = wat::parse_str("(module (func (export \"f\") (result i32) (i64.const 1)))").unwrap();
        assert!(error(&mistyped).contains("type mismatch"), "{}", error(&mistyped));
        assert!(export_names(b"\0asm\x01\0\0\0").unwrap().is_empty());
    }

    struct Project(PathBuf);
    impl Drop for Project {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    impl Project {
        fn new() -> Self {
            static ID: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            let id = ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let root = std::env::temp_dir().join(format!("offscript-wasm-types-{}-{id}", std::process::id()));
            let package = root.join("node_modules/pkg");
            std::fs::create_dir_all(&package).unwrap();
            let math = wat::parse_str(MATH).unwrap();
            std::fs::write(root.join("math.wasm"), &math).unwrap();
            std::fs::write(package.join("math.wasm"), &math).unwrap();
            std::fs::write(package.join("package.json"), r#"{"exports":{"./math":"./math.wasm"}}"#).unwrap();
            std::fs::write(root.join("package.json"), r##"{"imports":{"#math":"./math.wasm"}}"##).unwrap();
            Self(root)
        }
        fn write(&self, name: &str, source: &str) -> PathBuf {
            let path = self.0.join(name);
            std::fs::write(&path, source).unwrap();
            path
        }
        fn error(&self, source: &str) -> String {
            let path = self.write("main.ts", source);
            format!("{:#}", bundle_native(&path, Language::TypeScript).err().expect(source))
        }
    }

    const VALID: &str = r#"
        import type { Nothing } from './types.d.ts';
        import half, { add, wide, nothing, pair, echo, memory, table, constant, counter, "odd name\"\n\u2028" as odd } from 'SPECIFIER';
        import * as all from 'SPECIFIER';
        const sum: number = add(1, 2) + half() + odd() + constant.value + all.add(1, 2);
        const big: bigint = wide(1n) + pair()[1] + counter.value;
        counter.value = 2n;
        const none: Nothing = nothing();
        const text = echo('x');
        const bytes = new Uint8Array(memory.buffer);
        const entry: Function | null = table.get(0);
        console.log(sum, big, none, typeof text, bytes.length, entry);
    "#;

    #[test]
    fn valid_uses_check_for_every_kind_of_specifier() {
        let project = Project::new();
        // A local .d.ts turns library checking on, which then covers the
        // generated declarations too.
        project.write("types.d.ts", "export type Nothing = void;");
        for (specifier, key) in [
            ("./math.wasm", "math.wasm"),
            ("#math", "math.wasm"),
            ("pkg/math", "node_modules/pkg/math.wasm"),
        ] {
            let path = project.write("main.ts", &VALID.replace("SPECIFIER", specifier));
            for bundle in [
                bundle_native(&path, Language::TypeScript),
                bundle_native_http(&path, Language::TypeScript),
            ] {
                let (graph, sources) = bundle.unwrap_or_else(|e| panic!("{specifier}: {e:#}")).unwrap();
                assert!(graph.edges.values().any(|k| k == key), "{specifier}: {:?}", graph.edges);
                assert!(sources.iter().any(|p| p.ends_with(key)), "{sources:?}");
            }
        }
    }

    #[test]
    fn wrong_uses_are_reported_against_the_wasm_file() {
        let project = Project::new();
        for (source, expected) in [
            ("import { ad } from './math.wasm'; ad();", "has no exported member"),
            (
                "import { add } from './math.wasm'; add('1', 2);",
                "'string' is not assignable to parameter of type 'number'",
            ),
            (
                "import { add } from './math.wasm'; add(1n, 2);",
                "'bigint' is not assignable to parameter of type 'number'",
            ),
            (
                "import { wide } from './math.wasm'; wide(1);",
                "'number' is not assignable to parameter of type 'bigint'",
            ),
            (
                "import { add } from './math.wasm'; add(1);",
                "Expected 2 arguments, but got 1",
            ),
            (
                "import { pair } from './math.wasm'; const [a, b]: [number, number] = pair();",
                "'bigint' is not assignable to type 'number'",
            ),
            (
                "import { nothing } from './math.wasm'; const n: number = nothing();",
                "'void' is not assignable to type 'number'",
            ),
            ("import { vector } from './math.wasm'; vector();", "UncallableFunction"),
            (
                "import { constant } from './math.wasm'; constant.value = 1;",
                "read-only",
            ),
            (
                "import { add } from 'pkg/math'; add();",
                "Expected 2 arguments, but got 0",
            ),
            // Typed Wasm imports do not relax implicit any.
            (
                "import './math.wasm'; export function f(x) { return x; }",
                "implicitly has an 'any' type",
            ),
        ] {
            let error = project.error(source);
            assert!(error.contains(expected), "{source}: {error}");
            assert!(error.contains("main.ts:1:"), "{source}: {error}");
            assert!(!error.contains(crate::modules::EXTERNAL_PREFIX), "{source}: {error}");
        }
        assert!(
            project
                .error("import { ad } from './math.wasm'; ad();")
                .contains("math.wasm")
        );
        // JavaScript's import names are checked too, though not its calls.
        let path = project.write("main.js", "import { ad } from './math.wasm'; ad();");
        let error = format!("{:#}", bundle_native(&path, Language::JavaScript).err().unwrap());
        assert!(error.contains("has no exported member"), "{error}");
    }

    #[test]
    fn a_module_without_a_default_export_has_none() {
        let project = Project::new();
        let bytes = wat::parse_str("(module (func (export \"f\")))").unwrap();
        std::fs::write(project.0.join("plain.wasm"), bytes).unwrap();
        let error = project.error("import plain from './plain.wasm'; console.log(plain);");
        assert!(error.contains("default export"), "{error}");
    }

    #[test]
    fn unreadable_modules_name_their_path() {
        let project = Project::new();
        project.write("bad.wasm", "not wasm");
        let error = project.error("import { f } from './bad.wasm'; f();");
        assert!(
            error.contains("bad.wasm") && error.contains("not a WebAssembly binary"),
            "{error}"
        );
        let error = project.error("import { f } from './missing.wasm'; f();");
        assert!(error.contains("does not exist"), "{error}");
        let path = project.write("main.ts", "import './math.wasm';");
        let error = format!("{:#}", bundle_file(&path, Language::TypeScript, false).err().unwrap());
        assert!(error.contains("native module graph"), "{error}");
    }

    #[test]
    fn type_only_imports_leave_no_runtime_module() {
        let project = Project::new();
        for import in ["import type { add }", "import { add }"] {
            let source = format!(
                "{import} from './math.wasm'; export const f: typeof add = (a, b) => a - b; console.log(f(3, 1));"
            );
            let path = project.write("main.ts", &source);
            let (graph, sources) = bundle_native(&path, Language::TypeScript).unwrap().unwrap();
            assert_eq!(graph.modules.len(), 1, "{import}");
            assert!(graph.edges.is_empty(), "{import}: {:?}", graph.edges);
            // Still an input: its signatures decided whether this compiles.
            assert!(sources.iter().any(|p| p.ends_with("math.wasm")), "{sources:?}");
        }
    }
}
