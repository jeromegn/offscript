//! Render errors only after the command fails. The guest has already formatted
//! uncaught values with its side-effect-free inspector, including JS frames.
use super::{Options, Runtime};
use std::{borrow::Cow, fmt::Write, fs, io::Read, path::Path};

pub(super) fn report(error: anyhow::Error, options: &Options) -> anyhow::Error {
    if std::env::var_os("OFFSCRIPT_WASM_BACKTRACE").as_deref() == Some(std::ffi::OsStr::new("1")) {
        return error;
    }
    let mut text = format!("{error:#}");
    let entry = options.input.as_deref().unwrap_or(Path::new("[eval]"));
    let first = text.lines().next().unwrap_or_default();
    if first.starts_with("Uncaught ") {
        let mut hint = None;
        // Built-in errors created by the runtime have an enumerable
        // constructor. Keep the original error and JS frames, and leave
        // arbitrary user-thrown strings and objects untouched.
        if let Some(spec) = first
            .strip_prefix("Uncaught TypeError: Cannot find module ")
            .and_then(|s| s.strip_suffix(" { constructor: [class TypeError] }"))
        {
            hint = import_hint(spec, options);
            let at = first.len() - " { constructor: [class TypeError] }".len();
            text.replace_range(at..first.len(), "");
        } else if let Some(name) = first
            .strip_prefix("Uncaught ReferenceError: ")
            .and_then(|s| s.strip_suffix(" { constructor: [class ReferenceError] }"))
        {
            if !options.node_compat
                && options.runtime == Runtime::Script
                && matches!(
                    name,
                    "require" | "process" | "Buffer" | "__filename" | "__dirname"
                )
            {
                hint = Some("Use --node for Node.js globals.".to_owned());
            }
            let at = first.len() - " { constructor: [class ReferenceError] }".len();
            text.replace_range(at..first.len(), "");
        }
        if !text.contains("\n    at ") {
            let _ = write!(text, "\n  in {}", entry.display());
        }
        if let Some(hint) = hint {
            let _ = write!(text, "\n  hint: {hint}");
        }
    } else if let Some((_, spec)) = first.rsplit_once("cannot find package ")
        && let Ok(spec) = serde_json::from_str::<String>(spec)
        && let Some(hint) = import_hint(&spec, options)
    {
        let _ = write!(text, "\n  hint: {hint}");
    } else if first.contains("JavaScript parse: ") || first.contains("rejected the program:") {
        if let Some(message) = source_error(&text, options, entry) {
            return anyhow::Error::msg(message);
        }
    } else if text.contains("error while executing at wasm backtrace:") {
        // Older Wasm artifacts may lack the dedicated exception channel.
        // Preserve traps such as exhausted fuel instead of hiding their cause.
        let reason = text
            .rsplit_once(": wasm trap: ")
            .map(|(_, reason)| reason)
            .or_else(|| text.rsplit_once(": ").map(|(_, reason)| reason)
                .filter(|reason| reason.starts_with("offscript serve ")))
            .or_else(|| {
                text.ends_with("thrown Wasm exception")
                    .then_some("uncaught exception")
            })
            .unwrap_or("Wasm execution failed");
        return anyhow::anyhow!(
            "{reason} in {}\n  hint: Set OFFSCRIPT_WASM_BACKTRACE=1 for engine details.",
            entry.display()
        );
    } else {
        return error;
    }
    anyhow::Error::msg(text)
}

fn import_hint(spec: &str, options: &Options) -> Option<String> {
    if offscript::node_compat::is_builtin(spec) {
        return if options.runtime == Runtime::Http {
            Some("The HTTP runtime does not provide Node.js built-ins.".into())
        } else {
            (!options.node_compat).then(|| "Use --node to enable Node.js built-ins.".into())
        };
    }
    if spec.starts_with("./") || spec.starts_with("../") || spec.starts_with('/') {
        return Some("Check the path and file extension relative to the importing module.".into());
    }
    // Only suggest registry package names, never paste a raw specifier,
    // URL, CLI option or package subpath into a shell command.
    let mut parts = spec.split('/');
    let first = parts.next()?;
    let valid = |s: &str| {
        s.starts_with(|c: char| c.is_ascii_alphanumeric())
            && s.bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
    };
    let name = if let Some(scope) = first.strip_prefix('@') {
        let part = parts.next()?;
        if !valid(scope) || !valid(part) {
            return None;
        }
        &spec[..first.len() + 1 + part.len()]
    } else if valid(first) {
        first
    } else {
        return None;
    };
    if name.len() > 214 {
        return None;
    }
    Some(format!(
        "Check that {name} is installed in this project. For npm, run `npm install {name}`."
    ))
}

// Source paths in errors can come from guest-controlled messages. Only
// read the CLI entry itself, never a path extracted from an exception.
fn source_error(text: &str, options: &Options, entry: &Path) -> Option<String> {
    let (prefix, body) = if let Some((origin, message)) = text.split_once("JavaScript parse: ") {
        if !matches!(origin, "" | "SyntaxError: ") {
            let path = Path::new(origin.strip_suffix(": ")?);
            if path != entry && path != fs::canonicalize(entry).ok()? {
                return None;
            }
        }
        ("SyntaxError", message)
    } else {
        // Preserve enclosing errors (notably --mode native's guidance)
        // instead of replacing them with a nested checker diagnostic.
        let checked = text.strip_prefix("TypeScript ")?;
        ("TypeScript", checked.split_once("rejected the program:\n")?.1)
    };
    let (message, position) = body.split_once(" at line ")?;
    let (coords, rest) = position.split_once('\n').unwrap_or((position, ""));
    let (line, column) = coords.split_once(", col ")?;
    let line = line.parse::<usize>().ok()?;
    let column = column.parse::<usize>().ok()?;
    let mut out = format!(
        "{prefix}: {message}\n  at {}:{line}:{column}",
        entry.display()
    );
    if let Some(row) = source_line(options, entry, line) {
        let _ = write!(out, "\n  {line} | {row}");
        let mut units = 1;
        let mut pad = String::new();
        for ch in row.chars() {
            if units >= column {
                break;
            }
            if ch == '\t' {
                pad.push('\t');
            } else {
                pad.extend(std::iter::repeat_n(' ', ch.len_utf16()));
            }
            units += ch.len_utf16();
        }
        if units == column {
            let _ = write!(out, "\n  {} | {pad}^", " ".repeat(line.to_string().len()));
        }
    }
    if !rest.is_empty() {
        let _ = write!(out, "\n{rest}");
    }
    Some(out)
}

fn source_line(options: &Options, entry: &Path, line: usize) -> Option<String> {
    const LIMIT: u64 = 256 * 1024;
    let source: Cow<'_, str> = if let Some(source) = options.eval.as_deref() {
        Cow::Borrowed(source)
    } else {
        let meta = fs::metadata(entry).ok()?;
        if !meta.is_file() || meta.len() > LIMIT {
            return None;
        }
        let mut source = String::new();
        fs::File::open(entry)
            .ok()?
            .take(LIMIT)
            .read_to_string(&mut source)
            .ok()?;
        Cow::Owned(source)
    };
    let mut lines = source.as_ref();
    for _ in 1..line {
        let (prev, next) = lines.split_once(['\r', '\n', '\u{2028}', '\u{2029}'])?;
        lines = if lines[prev.len()..].starts_with("\r\n") {
            &next[1..]
        } else {
            next
        };
    }
    let row = lines.split(['\r', '\n', '\u{2028}', '\u{2029}']).next()?;
    (row.len() <= 180 && !row.chars().any(|c| c != '\t' && c.is_control())).then(|| row.to_owned())
}
