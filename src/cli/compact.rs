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
        && (PINS.is_some()
            || options.runner.is_some()
            || StandaloneTarget::parse(options.target.as_deref().unwrap_or("baseline"))
                .is_ok_and(|target| !target.is_host()))
}

#[derive(Debug, PartialEq, Eq)]
enum Companion {
    Script,
    Http,
    HttpCrypto,
    Node,
}

pub(super) struct NativeRunner {
    pub bytes: Vec<u8>,
    pub node_compat: bool,
}

pub(super) fn load(
    runtime: Runtime,
    node_compat: bool,
    wasm: &[u8],
    cli: &Path,
    target: &StandaloneTarget,
    local: bool,
) -> Option<NativeRunner> {
    let host = select(runtime, node_compat, wasm)?;
    let record;
    let pins = if local {
        PINS?.rsplit_once('/')?.1
    } else {
        // The target CLI may be hundreds of MiB. Read only through its
        // record and leave the rest on disk when using a pinned runtime.
        record = target_pins(std::fs::File::open(cli).ok()?, target.triple())?;
        &record
    };
    let read = |host| {
        let (file, pin) = pinned(pins, host)?;
        read_verified(&cli.with_file_name(file), pin)
    };
    let node_compat = host == Companion::Node;
    let bytes = match host {
        // The HTTP runner also implements the script entry point.
        Companion::Script => read(Companion::Script).or_else(|| read(Companion::Http)),
        host => read(host),
    }?;
    Some(NativeRunner { bytes, node_compat })
}

/// A runner's file name and pin. The oldest CLIs have no Node.js runner, and
/// later ones none for HTTP with Web Crypto. The full CLI replaces either.
fn pinned(pins: &str, host: Companion) -> Option<(&'static str, &str)> {
    let pins: Vec<_> = pins.split_terminator(';').collect();
    let (script, http, http_crypto, node) = match pins[..] {
        [script, http] => (script, http, None, None),
        [script, http, node] => (script, http, None, Some(node)),
        [script, http, http_crypto, node] => (script, http, Some(http_crypto), Some(node)),
        _ => return None,
    };
    Some(match host {
        Companion::Script => ("offscript-runner-script", script),
        Companion::Http => ("offscript-runner-http", http),
        Companion::HttpCrypto => ("offscript-runner-http-crypto", http_crypto?),
        Companion::Node => ("offscript-runner-node", node?),
    })
}

fn target_pins(mut file: impl Read, triple: &str) -> Option<String> {
    const PREFIX: &[u8] = b"OFFSCRIPT_HOSTS_V";
    let target = format!("/{}/{triple}/", env!("CARGO_PKG_VERSION"));
    let finder = memchr::memmem::Finder::new(PREFIX);
    // Each pin is a decimal file length, a colon, 64 hex digits and a ';'.
    // Preserve one record across reads, including a split tag.
    let max_pins = 4 * (20 + 1 + 64 + 1);
    let overlap = PREFIX.len() + 1 + target.len() + max_pins;
    let mut buf = vec![0; 128 * 1024];
    let mut kept = 0;
    loop {
        let n = file.read(&mut buf[kept..]).ok()?;
        let end = kept + n;
        for at in finder.find_iter(&buf[..end]) {
            let record = &buf[at + PREFIX.len()..end];
            let count = match record.first() {
                Some(b'1') => 2, // script, HTTP
                Some(b'2') => 3, // script, HTTP, Node.js
                Some(b'3') => 4, // script, HTTP, HTTP with Web Crypto, Node.js
                _ => continue,
            };
            let Some(data) = record[1..].strip_prefix(target.as_bytes()) else {
                continue;
            };
            let data = &data[..max_pins.min(data.len())];
            if let Some(last) = memchr::memchr_iter(b';', data).nth(count - 1) {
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
fn select(runtime: Runtime, node_compat: bool, wasm: &[u8]) -> Option<Companion> {
    use wasmparser::{Parser, Payload, TypeRef};
    if node_compat && runtime != Runtime::Script {
        return None;
    }
    let mut http = false;
    let mut crypto = false;
    let mut needs_node = false;
    let mut run = false;
    let mut intl = false;
    for payload in Parser::new(0).parse_all(wasm) {
        match payload {
            Ok(Payload::ImportSection(section)) => {
                for import in section.into_imports() {
                    let import = import.ok()?;
                    intl |= import.module == "offscript:intl";
                    if !matches!(import.ty, TypeRef::Func(_)) {
                        return None;
                    }
                    if node_compat && node_import(import.module, import.name) {
                        needs_node = true;
                    } else if !supported_import(import.module, import.name) {
                        return None;
                    }
                }
            }
            Ok(Payload::ExportSection(section)) => {
                for export in section {
                    let export = export.ok()?;
                    match export.name {
                        "offscript.crypto.host" if node_compat => needs_node = true,
                        // Any app that might reach `crypto` links it. The
                        // runner installs its host for HTTP programs only.
                        "offscript.crypto.host" if runtime == Runtime::Http => crypto = true,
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
                // --node can be a no-op after whole-program linking. Only
                // require its larger host when a Node capability survived.
                return Some(if needs_node {
                    Companion::Node
                } else if crypto {
                    Companion::HttpCrypto
                } else if http || intl {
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

fn node_import(module: &str, name: &str) -> bool {
    match module {
        "offscript:node" => matches!(
            name,
            "text"
                | "take"
                | "hrtime"
                | "write_std"
                | "zlib_oneshot"
                | "zlib_create"
                | "zlib_push"
                | "zlib_close"
                | "zlib_crc32"
                | "zlib_bind"
                | "crypto_bind"
                | "crypto_call"
                | "io_bind"
                | "tcp_start"
                | "tcp_ctl"
                | "fs_call"
        ),
        "offscript:compression" => matches!(name, "create" | "process"),
        "offscript:fetch" => matches!(
            name,
            "integrity"
                | "start"
                | "buffered"
                | "event"
                | "local"
                | "limit"
                | "snapshot"
                | "base"
                | "registry"
                | "blob"
                | "upload"
        ),
        _ => false,
    }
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
        assert_eq!(
            select(Runtime::Script, false, &script),
            Some(Companion::Script)
        );
        assert_eq!(
            select(Runtime::Script, true, &script),
            Some(Companion::Script)
        );
        assert_eq!(select(Runtime::Http, false, &script), None);
        let http = guest(r#"(func (export "offscript.http.dispatch"))"#);
        assert_eq!(select(Runtime::Http, false, &http), Some(Companion::Http));
        assert_eq!(select(Runtime::Http, true, &http), None);
        let crypto = guest(
            r#"(func (export "offscript.http.dispatch")) (func (export "offscript.crypto.host"))"#,
        );
        assert_eq!(
            select(Runtime::Http, false, &crypto),
            Some(Companion::HttpCrypto)
        );
        assert_eq!(select(Runtime::Http, true, &crypto), None);
        assert_eq!(select(Runtime::Script, false, &http), None);
        let intl = guest(r#"(import "offscript:intl" "data_read" (func))"#);
        let extended = cfg!(any(
            feature = "intl-all-locales",
            feature = "intl-segmenter-dictionaries"
        ));
        assert_eq!(
            select(Runtime::Script, false, &intl),
            (!extended).then_some(Companion::Http)
        );
        // Locale data does not replace the Web Crypto host, or the reverse.
        let both = guest(
            r#"(import "offscript:intl" "data_read" (func)) (func (export "offscript.http.dispatch")) (func (export "offscript.crypto.host"))"#,
        );
        assert_eq!(
            select(Runtime::Http, false, &both),
            (!extended).then_some(Companion::HttpCrypto)
        );
        for items in [
            r#"(import "offscript:node" "text" (func))"#,
            r#"(import "offscript:node" "fs_call" (func))"#,
            r#"(import "offscript:node" "crypto_call" (func))"#,
            r#"(import "offscript:fetch" "start" (func))"#,
            r#"(import "offscript:fetch" "upload" (func))"#,
            r#"(import "offscript:fetch" "upload" (func)) (import "offscript:node" "text" (func))"#,
            r#"(import "offscript:compression" "process" (func))"#,
            r#"(func (export "offscript.crypto.host"))"#,
        ] {
            let wasm = guest(items);
            assert_eq!(select(Runtime::Script, false, &wasm), None, "{items}");
            assert_eq!(
                select(Runtime::Script, true, &wasm),
                Some(Companion::Node),
                "{items}"
            );
        }
        for items in [
            r#"(import "offscript:intl" "unknown" (func))"#,
            r#"(import "offscript:js" "unknown" (func))"#,
            r#"(import "offscript:js" "random" (global i32))"#,
            r#"(import "offscript:engines" "load" (func))"#,
            r#"(import "offscript:node" "future" (func))"#,
            r#"(import "offscript:fetch" "future" (func))"#,
            r#"(import "offscript:node" "text" (global i32))"#,
            r#"(import "offscript:node" "text" (func)) (import "offscript:fetch" "future" (func))"#,
            r#"(table (export "fs-engine:table") 1 funcref)"#,
        ] {
            assert_eq!(
                select(Runtime::Script, false, &guest(items)),
                None,
                "{items}"
            );
            assert_eq!(
                select(Runtime::Script, true, &guest(items)),
                None,
                "{items}"
            );
        }
        assert_eq!(
            select(Runtime::Script, false, &wat::parse_str("(module)").unwrap()),
            None
        );
        assert_eq!(select(Runtime::Script, false, b"bad header"), None);
    }

    #[test]
    fn target_runtime_pins_are_bound_to_version_and_platform() {
        for (version, pins) in [
            (1, "12:a;34:b;"),
            (2, "12:a;34:b;56:c;"),
            (3, "12:a;34:b;56:c;78:d;"),
        ] {
            let tag = format!(
                "OFFSCRIPT_HOSTS_V{version}/{}/test-target/",
                env!("CARGO_PKG_VERSION")
            );
            for split in [3, tag.len() + pins.len() - 1] {
                let mut cli = vec![0; 128 * 1024 - split];
                cli.extend_from_slice(tag.as_bytes());
                cli.extend_from_slice(pins.as_bytes());
                assert!(target_pins(&cli[..cli.len() - 1], "test-target").is_none());
                cli.extend_from_slice(b"other data");
                assert_eq!(target_pins(&cli[..], "test-target").as_deref(), Some(pins));
                assert!(target_pins(&cli[..], "other-target").is_none());
            }
        }
        // The longest record still fits in the search window.
        let pin = format!("{}:{};", u64::MAX, "f".repeat(64));
        let pins = pin.repeat(4);
        let cli = format!(
            "OFFSCRIPT_HOSTS_V3/{}/test-target/{pins}{pin}",
            env!("CARGO_PKG_VERSION")
        );
        assert_eq!(target_pins(cli.as_bytes(), "test-target"), Some(pins));
        let unknown = cli.replace("HOSTS_V3", "HOSTS_V4");
        assert!(target_pins(unknown.as_bytes(), "test-target").is_none());
    }

    #[test]
    fn older_clis_lack_some_runners() {
        use Companion::*;
        let pin = |pins, host| {
            pinned(pins, host).map(|(file, pin)| (file.strip_prefix("offscript-runner-").unwrap(), pin))
        };
        for pins in ["1:a;2:b;", "1:a;2:b;3:c;", "1:a;2:b;3:c;4:d;"] {
            assert_eq!(pin(pins, Script), Some(("script", "1:a")));
            assert_eq!(pin(pins, Http), Some(("http", "2:b")));
        }
        assert_eq!(pin("1:a;2:b;", Node), None);
        assert_eq!(pin("1:a;2:b;", HttpCrypto), None);
        // The third pin was Node.js before HTTP with Web Crypto had its own.
        assert_eq!(pin("1:a;2:b;3:c;", Node), Some(("node", "3:c")));
        assert_eq!(pin("1:a;2:b;3:c;", HttpCrypto), None);
        assert_eq!(
            pin("1:a;2:b;3:c;4:d;", HttpCrypto),
            Some(("http-crypto", "3:c"))
        );
        assert_eq!(pin("1:a;2:b;3:c;4:d;", Node), Some(("node", "4:d")));
        assert_eq!(pin("1:a;", Script), None);
        assert_eq!(pin("1:a;2:b;3:c;4:d;5:e;", Script), None);
    }

    #[test]
    fn choose_runtime_for_explicit_and_cross_platform_builds() {
        let parse = |args: &[&str]| Options::parse("compile", args.iter().map(|s| s.to_string()));
        assert!(candidate(
            &parse(&["--runner", "program", "app.ts"]).unwrap()
        ));
        assert!(candidate(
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
