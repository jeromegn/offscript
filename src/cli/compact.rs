//! Select a native host for a closed program, using the fingerprints pinned
//! in the destination CLI. A CLI copied without these files still works.
use super::{Options, Runtime};
use offscript::standalone::StandaloneTarget;
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::Path;

const PINS: Option<&str> = option_env!("OFFSCRIPT_HOST_PINS");

pub(super) fn candidate(options: &Options) -> bool {
    options.standalone
        && !options.node_compat
        && (PINS.is_some()
            || options.runner.is_some()
            || StandaloneTarget::parse(options.target.as_deref().unwrap_or("baseline"))
                .is_ok_and(|target| !target.is_host()))
}

#[derive(Debug, PartialEq, Eq)]
enum Companion {
    Script,
    Http,
}

pub(super) fn load(
    runtime: Runtime,
    wasm: &[u8],
    cli: &Path,
    target: &StandaloneTarget,
    local: bool,
) -> Option<Vec<u8>> {
    let host = select(runtime, wasm)?;
    let record;
    let pins = if local {
        PINS?.rsplit_once('/')?.1
    } else {
        // The target CLI may be hundreds of MiB. Read only through its
        // record and leave the rest on disk when using a pinned runtime.
        record = target_pins(std::fs::File::open(cli).ok()?, target.triple())?;
        &record
    };
    let (script, rest) = pins.split_once(';')?;
    let (http, _) = rest.split_once(';')?;
    if host == Companion::Script
        && let Some(bytes) = read_verified(&cli.with_file_name("offscript-runner-script"), script)
    {
        return Some(bytes);
    }
    // The HTTP runtime can also run scripts if the smaller host is absent.
    read_verified(&cli.with_file_name("offscript-runner-http"), http)
}

fn target_pins(mut file: impl Read, triple: &str) -> Option<String> {
    let tag = format!("OFFSCRIPT_HOSTS_V1/{}/{triple}/", env!("CARGO_PKG_VERSION"));
    let finder = memchr::memmem::Finder::new(tag.as_bytes());
    // Each pin is a decimal file length, a colon, 64 hex digits and a ';'.
    // Preserve one record across reads, including a split tag.
    let overlap = tag.len() + 2 * (20 + 1 + 64 + 1);
    let mut buf = vec![0; 128 * 1024];
    let mut kept = 0;
    loop {
        let n = file.read(&mut buf[kept..]).ok()?;
        let end = kept + n;
        if let Some(at) = finder.find(&buf[..end]) {
            let data = &buf[at + tag.len()..end];
            if let Some(last) = memchr::memchr_iter(b';', data).nth(1) {
                return std::str::from_utf8(&data[..=last]).ok().map(str::to_owned);
            }
        }
        if n == 0 {
            return None;
        }
        kept = overlap.min(end);
        buf.copy_within(end - kept..end, 0);
    }
}

fn read_verified(path: &Path, fingerprint: &str) -> Option<Vec<u8>> {
    let (size, expected) = fingerprint.split_once(':')?;
    let size = size.parse::<usize>().ok()?;
    if size == 0 || size > 512 << 20 || expected.len() != 64 {
        return None;
    }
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
    fn target_runtime_pins_are_bound_to_version_and_platform() {
        let tag = format!(
            "OFFSCRIPT_HOSTS_V1/{}/test-target/",
            env!("CARGO_PKG_VERSION")
        );
        let mut cli = vec![0; 128 * 1024 - 3];
        cli.extend_from_slice(tag.as_bytes());
        cli.extend_from_slice(b"12:a;34:b;other data");
        assert_eq!(
            target_pins(&cli[..], "test-target").as_deref(),
            Some("12:a;34:b;")
        );
        assert!(target_pins(&cli[..], "other-target").is_none());
        assert!(target_pins(&cli[..cli.len() - 11], "test-target").is_none());
    }

    #[test]
    fn choose_runtime_for_explicit_and_cross_platform_builds() {
        let parse = |args: &[&str]| Options::parse("compile", args.iter().map(|s| s.to_string()));
        assert!(candidate(
            &parse(&["--runner", "program", "app.ts"]).unwrap()
        ));
        assert!(!candidate(
            &parse(&["--node", "--runner", "program", "app.ts"]).unwrap()
        ));
        assert!(!candidate(&parse(&["--wasm", "app.ts"]).unwrap()));
        assert!(parse(&["--gc-heap-mib", "8", "app.ts"]).is_err());
        assert!(
            parse(&[
                "--runtime",
                "http",
                "--gc-heap-mib",
                "8",
                "--wasm",
                "app.ts"
            ])
            .is_err()
        );
        let options = parse(&["--runtime", "http", "--gc-heap-mib", "8", "app.ts"]).unwrap();
        assert_eq!(options.heap, 8 << 20);
    }
}
