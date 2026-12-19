use super::{Directory, fs};
use std::process::Command;

fn failure(dir: &Directory, args: &[&str]) -> String {
    let out = dir.call(args);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(out.stdout.is_empty(), "{out:?}");
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(
        !stderr.contains("wasm backtrace") && !stderr.contains("thrown Wasm exception"),
        "{stderr}"
    );
    stderr
}

#[test]
fn uncaught_errors_keep_program_output_and_javascript_frames() {
    let dir = Directory::new();
    let program = "function fail() {\n  throw new TypeError('diagnostic check');\n}\nconsole.log('error encountered normal output');\nfail();\n";
    for name in ["app.js", "app.mjs"] {
        fs::write(dir.0.join(name), program).unwrap();
        let out = dir.call(&["run", name]);
        assert_eq!(out.status.code(), Some(1));
        assert_eq!(out.stdout, b"error encountered normal output\n");
        let text = String::from_utf8(out.stderr).unwrap();
        assert_eq!(
            text.matches("Uncaught TypeError: diagnostic check").count(),
            1,
            "{text}"
        );
        assert!(text.contains(&format!("{name}:2:9")), "{text}");
        assert!(!text.contains("wasm backtrace"), "{text}");
    }
    let out = Command::new(env!("CARGO_BIN_EXE_offscript"))
        .current_dir(&dir.0)
        .env("OFFSCRIPT_WASM_BACKTRACE", "1")
        .args(["run", "app.mjs"])
        .output()
        .unwrap();
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr.contains("Uncaught TypeError: diagnostic check")
            && stderr.contains("thrown Wasm exception"),
        "{stderr}"
    );
}

#[test]
fn thrown_values_do_not_invoke_user_code_and_diagnostics_are_bounded() {
    let dir = Directory::new();
    let file = dir.0.join("oops.js");
    for (source, expected) in [
        ("throw null", "Uncaught null"),
        ("throw undefined", "Uncaught undefined"),
        ("throw 'oops'", "Uncaught oops"),
        (
            "throw { get message() { console.log('getter'); throw 1; }, toString() { console.log('toString'); } }",
            "[Getter]",
        ),
        (
            "throw new Proxy({}, {get() { console.log('trap'); throw 1 }})",
            "Proxy",
        ),
        ("throw 'z'.repeat(50000)", "[truncated]"),
    ] {
        fs::write(&file, source).unwrap();
        let text = failure(&dir, &["run", "oops.js"]);
        assert!(text.contains(expected) && text.len() < 17 * 1024, "{text}");
    }
}

#[test]
fn dependency_hints_use_installable_names_only() {
    let dir = Directory::new();
    let file = dir.0.join("service.mjs");
    for (spec, hint) in [
        ("hono", "npm install hono"),
        ("@acme/example/utils", "npm install @acme/example`"),
        ("node:fs", "--node"),
        ("./missing.js", "relative to the importing module"),
        ("unsafe;echo", "Cannot find module"),
        ("--unwanted", "Cannot find module"),
    ] {
        fs::write(&file, format!("import {spec:?}")).unwrap();
        let error = failure(&dir, &["run", "service.mjs"]);
        assert!(error.contains(hint), "{error}");
        if !hint.starts_with("npm") {
            assert!(!error.contains("npm install"), "{error}");
        }
    }
    fs::write(
        dir.0.join("api.ts"),
        "import { Hono } from 'hono'; export default new Hono();",
    )
    .unwrap();
    #[cfg(feature = "http")]
    assert!(failure(&dir, &["serve", "api.ts"]).contains("npm install hono"));
    assert!(failure(&dir, &["run", "api.ts"]).contains("npm install hono"));
}

#[test]
fn source_locations_and_excerpts_for_entry_errors() {
    let dir = Directory::new();
    fs::write(dir.0.join("broken.js"), "const a = 1;\r\nlet hmm = ;\n").unwrap();
    let js = failure(&dir, &["run", "broken.js"]);
    assert!(
        js.contains("broken.js:2:11") && js.contains("2 | let hmm = ;") && js.contains('^'),
        "{js}"
    );
    let inline = failure(&dir, &["-e", "let hmm = ;"]);
    assert!(
        inline.contains("[eval]:1:11") && inline.contains("1 | let hmm = ;"),
        "{inline}"
    );
    fs::write(
        dir.0.join("bad.ts"),
        "const a = 1;\r\nconst s = '🚀'; const b: number = 'no';",
    )
    .unwrap();
    let ts = failure(&dir, &["run", "bad.ts"]);
    assert!(
        ts.contains("bad.ts:2:23") && ts.contains("not assignable") && ts.contains("2 | const s ="),
        "{ts}"
    );
}
