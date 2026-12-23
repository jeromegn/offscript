//! Automatically use a companion only for a local, compiler-produced whole
//! program. Each release CLI pins the exact bytes it was built with. A CLI
//! copied on its own, or upgraded before its companions, stays self-contained.
use super::{Mode, Options, Runtime};
use offscript::standalone::StandaloneTarget;
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::Path;

const SCRIPT: Option<&str> = option_env!("OFFSCRIPT_SCRIPT_RUNNER");
const HTTP: Option<&str> = option_env!("OFFSCRIPT_HTTP_RUNNER");

pub(super) fn candidate(options: &Options) -> bool {
    SCRIPT.is_some()
        && HTTP.is_some()
        && options.standalone
        && !options.full_runner
        && options.runner.is_none()
        && !options.node_compat
        && options.mode != Some(Mode::Native)
        && StandaloneTarget::parse(options.target.as_deref().unwrap_or("baseline"))
            .is_ok_and(|target| target.is_host())
}

#[derive(Debug, PartialEq, Eq)]
enum Companion {
    Script,
    Http,
}

pub(super) fn load(runtime: Runtime, wasm: &[u8]) -> Option<Vec<u8>> {
    let (name, fingerprint) = match select(runtime, wasm)? {
        Companion::Script => ("offscript-runner-script", SCRIPT?),
        Companion::Http => ("offscript-runner-http", HTTP?),
    };
    read_verified(
        &std::env::current_exe().ok()?.with_file_name(name),
        fingerprint,
    )
}

fn read_verified(path: &Path, fingerprint: &str) -> Option<Vec<u8>> {
    let (size, expected) = fingerprint.split_once(':')?;
    let size = size.parse::<usize>().ok()?;
    let meta = path.symlink_metadata().ok()?;
    if !meta.is_file() || meta.len() != size as u64 {
        return None;
    }
    // Read once, checking the actual bytes passed to the writer. Bound the
    // read even if another process is replacing the file during an upgrade.
    let mut bytes = vec![0; size];
    std::fs::File::open(path)
        .ok()?
        .read_exact(&mut bytes)
        .ok()?;
    (format!("{:x}", Sha256::digest(&bytes)) == expected).then_some(bytes)
}

// The source check covers capabilities hidden behind callbacks. Independently
// check the final linked module so new imports default to the full host.
fn select(runtime: Runtime, wasm: &[u8]) -> Option<Companion> {
    use wasmparser::{Parser, Payload, TypeRef};
    let mut http = false;
    let mut run = false;
    let mut intl = false;
    for payload in Parser::new(0).parse_all(wasm) {
        match payload {
            Ok(Payload::ImportSection(section)) => {
                for import in section.into_imports() {
                    let import = import.ok()?;
                    intl |= import.module == "offscript:intl";
                    if !matches!(import.ty, TypeRef::Func(_))
                        || !supported_import(import.module, import.name)
                    {
                        return None;
                    }
                }
            }
            Ok(Payload::ExportSection(section)) => {
                for export in section {
                    let export = export.ok()?;
                    match export.name {
                        "offscript.crypto.host" | "fs-engine:table" => return None,
                        "wasi:cli/run@0.2.1#run" => {
                            run = export.kind == wasmparser::ExternalKind::Func
                        }
                        "offscript.http.dispatch" => {
                            http = export.kind == wasmparser::ExternalKind::Func
                        }
                        _ => {}
                    }
                }
                // Precompile validates the entire module before this check.
                if !run || http != (runtime == Runtime::Http) {
                    return None;
                }
                // The HTTP companion also implements the script entry point.
                // Reuse its locale data when a script imports Intl. A custom
                // build with extra dictionaries needs the matching full host.
                if intl
                    && cfg!(any(
                        feature = "intl-all-locales",
                        feature = "intl-segmenter-dictionaries"
                    ))
                {
                    return None;
                }
                return Some(if http || intl {
                    Companion::Http
                } else {
                    Companion::Script
                });
            }
            Err(_) => return None,
            _ => {}
        }
    }
    None
}

fn supported_import(module: &str, name: &str) -> bool {
    match module {
        "wasi_snapshot_preview1" => matches!(name, "fd_write" | "proc_exit"),
        "wasi:io/poll@0.2.1" => name == "poll",
        "wasi:clocks/monotonic-clock@0.2.1" => name == "subscribe-duration",
        "offscript:weak" => matches!(
            name,
            "sentinel" | "publish" | "pop_slot" | "pop_cell" | "collect" | "ref"
        ),
        "offscript:js" => matches!(
            name,
            "script_source"
                | "stack_capture"
                | "stack_format"
                | "now"
                | "random"
                | "log"
                | "log2"
                | "log10"
                | "exp"
                | "cbrt"
                | "atan2"
                | "sin"
                | "cos"
                | "tan"
                | "asin"
                | "acos"
                | "atan"
                | "expm1"
                | "log1p"
                | "sinh"
                | "cosh"
                | "tanh"
                | "asinh"
                | "acosh"
                | "atanh"
                | "pow"
                | "sqrt"
                | "hypot"
                | "local_zone_push"
                | "local_zone_select"
                | "local_offset"
                | "local_period_start"
                | "local_period_end"
                | "local_abbreviation"
        ),
        "offscript:temporal" => matches!(
            name,
            "tz_get"
                | "tz_name"
                | "tz_primary"
                | "tz_offset"
                | "tz_candidates"
                | "tz_transition"
                | "now_ns"
                | "system_time_zone"
        ),
        "offscript:intl" => matches!(
            name,
            "data_len" | "data_read" | "data_checksum" | "locale_op"
        ),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_final_module_before_using_compact_host() {
        let guest = |items: &str| {
            wat::parse_str(format!(
            r#"(module {items} (func (export "wasi:cli/run@0.2.1#run") (result i32) i32.const 0))"#
        )).unwrap()
        };
        let script = guest(r#"(import "offscript:weak" "collect" (func))"#);
        assert_eq!(select(Runtime::Script, &script), Some(Companion::Script));
        assert_eq!(select(Runtime::Http, &script), None);
        let http = guest(r#"(func (export "offscript.http.dispatch"))"#);
        assert_eq!(select(Runtime::Http, &http), Some(Companion::Http));
        assert_eq!(select(Runtime::Script, &http), None);
        let intl = guest(r#"(import "offscript:intl" "data_read" (func))"#);
        let extended = cfg!(any(
            feature = "intl-all-locales",
            feature = "intl-segmenter-dictionaries"
        ));
        assert_eq!(
            select(Runtime::Script, &intl),
            (!extended).then_some(Companion::Http)
        );
        for items in [
            r#"(import "offscript:intl" "unknown" (func))"#,
            r#"(import "offscript:js" "unknown" (func))"#,
            r#"(import "offscript:js" "random" (global i32))"#,
            r#"(import "offscript:engines" "load" (func))"#,
            r#"(func (export "offscript.crypto.host"))"#,
            r#"(table (export "fs-engine:table") 1 funcref)"#,
        ] {
            assert_eq!(select(Runtime::Script, &guest(items)), None, "{items}");
        }
        assert_eq!(
            select(Runtime::Script, &wat::parse_str("(module)").unwrap()),
            None
        );
        assert_eq!(select(Runtime::Script, b"bad header"), None);
    }

    #[test]
    fn full_runner_only_applies_to_default_executable_output() {
        let parse = |args: &[&str]| Options::parse("compile", args.iter().map(|s| s.to_string()));
        let options = parse(&["--full-runner", "app.ts"]).unwrap();
        assert!(options.full_runner);
        assert!(!candidate(&options));
        assert!(parse(&["--full-runner", "--wasm", "app.ts"]).is_err());
        assert!(parse(&["--full-runner", "--runner", "program", "app.ts"]).is_err());
    }
}
