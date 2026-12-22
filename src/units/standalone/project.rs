//! Type-check original project files before passing the browser's JS bundle
//! to Tier 0. The bundler resolves packages. Only local code and Offscript's
//! declarations enter the TS program, so installed sources stay out of it.
use anyhow::{Context as _, Result, bail, ensure};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use tsrs_ast::SourceFileParseOptions;
use tsrs_compiler::{Context, ProgramOptions, new_compiler_host, new_program};
use tsrs_core::{
    CompilerOptions, JsxEmit, ModuleDetectionKind, ModuleKind, P, ScriptKind, ScriptTarget,
    Tristate,
};

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Mode {
    Script,
    Node,
    Http,
}

#[derive(Deserialize)]
struct Project {
    mode: Mode,
    entry: String,
    upstream: Option<String>,
    files: BTreeMap<String, String>,
    javascript: String,
}

#[expect(
    clippy::field_reassign_with_default,
    reason = "CompilerOptions has private fields"
)]
pub(super) fn check(payload: &[u8]) -> Result<String> {
    let Project {
        mode,
        entry,
        upstream,
        files,
        javascript,
    } = serde_json::from_slice(payload)?;
    let entry = format!("/work/{entry}");
    let mut inputs = BTreeMap::new();
    let mut local_declarations = false;
    let mut externals = BTreeSet::new();
    // The ordered input visits every parent path before its children.
    for (path, text) in files {
        if path.split('/').any(|s| s == "node_modules") {
            continue;
        }
        let kind = tsrs_core::get_script_kind_from_file_name(&path);
        if kind == ScriptKind::Unknown {
            continue; // Non-code fixtures are for the guest only.
        }
        let path = format!("/work/{path}");
        ensure!(
            !path.contains(['\\', '\0'])
                && !path[1..].split('/').any(|s| matches!(s, "" | "." | ".."))
                && !path
                    .match_indices('/')
                    .any(|(i, _)| inputs.contains_key(&path[..i])),
            "Invalid project path {path:?}"
        );
        if matches!(kind, ScriptKind::TS | ScriptKind::TSX) {
            local_declarations |= tsrs_core::tspath::is_declaration_file_name(&path);
            for directive in ["@ts-ignore", "@ts-nocheck", "@ts-expect-error"] {
                ensure!(
                    !text.contains(directive),
                    "{path}: diagnostic suppression {directive} is unsupported"
                );
            }
            // Include type-only imports that the bundler can erase entirely.
            if text.contains("import") || text.contains("from") {
                let file = tsrs_parser::parse_source_file(
                    SourceFileParseOptions {
                        file_name: path.clone(),
                        ..Default::default()
                    },
                    &text,
                    kind,
                );
                for name in file.imports().iter().map(|n| n.text()) {
                    if !tsrs_core::tspath::is_external_module_name_relative(name)
                        && !name.starts_with("node:")
                        && !(mode == Mode::Node && tsrs_core::is_unprefixed_node_core_module(name))
                    {
                        externals.insert(name);
                    }
                }
            }
        }
        inputs.insert(path, text);
    }
    ensure!(inputs.contains_key(&entry), "Missing entry file {entry}");
    let mut declarations = crate::target::SCRIPT_DECLARATIONS.to_owned();
    declarations.push_str("\ninterface ImportMeta { url: string }\n");
    match mode {
        Mode::Node => {
            declarations.push_str(crate::node_compat::NODE_WEB_GLOBALS_DTS);
            declarations.push_str("\ndeclare function require(id: string): any;\n");
        }
        Mode::Http => declarations.push_str(include_str!("../../http/host.d.ts")),
        Mode::Script => {}
    }
    // As in modules::checked_emit, npm imports have type any. Local imports
    // must resolve to actual files and Node built-ins keep their signatures.
    for name in &externals {
        declarations.push_str("\ndeclare module ");
        declarations.push_str(&serde_json::to_string(name)?);
        declarations.push(';');
    }
    let mut roots = vec![entry.clone(), "/host.d.ts".into()];
    // The virtual HTTP service is an independent entry point. Its caller
    // uses fetch, so no static import leads the checker to this module.
    if let Some(upstream) = upstream {
        let path = format!("/work/{upstream}");
        ensure!(inputs.contains_key(&path), "Missing upstream file {path}");
        roots.push(path);
    }
    inputs.insert("/host.d.ts".into(), declarations);
    if mode == Mode::Node {
        roots.push("/node.d.ts".into());
        inputs.insert(
            "/node.d.ts".into(),
            crate::node_compat::NODE_COMPAT_DTS.to_owned(),
        );
    }
    let fs = tsrs_vfs::vfstest::from_map(inputs, true);
    let host = new_compiler_host(
        "/work",
        Arc::new(tsrs_vfs::bundled::wrap_fs(fs)),
        &tsrs_vfs::bundled::lib_path(),
        None,
        None,
        None,
    );
    let host = crate::frontend::library_cache::wrap(host);
    let mut options = CompilerOptions::default();
    options.strict = Tristate::True;
    if !externals.is_empty() {
        options.no_implicit_any = Tristate::False;
    }
    options.no_unchecked_indexed_access = Tristate::True;
    options.exact_optional_property_types = Tristate::True;
    options.no_emit = Tristate::True;
    options.allow_importing_ts_extensions = Tristate::True;
    options.resolve_json_module = Tristate::True;
    options.allow_js = Tristate::True;
    options.jsx = JsxEmit::PRESERVE;
    options.module = ModuleKind::ES_NEXT;
    options.module_detection = ModuleDetectionKind::Force;
    options.target = ScriptTarget::ES2024;
    options.lib = Some(vec!["lib.es2024.d.ts".into()]);
    let config =
        tsrs_tsoptions::new_parsed_command_line(P::new(options), roots, vec![], Default::default());
    let mut options = ProgramOptions::new(P::new(config), host);
    options.single_threaded = Tristate::True;
    let context = Context::default();
    let program = new_program(&context, options).map_err(anyhow::Error::msg)?;
    let checked = crate::frontend::Checked {
        program,
        context,
        file: program
            .get_source_file(&entry)
            .context("Missing project entry")?,
    };
    // Even a .ts module can augment a built-in via declare global.
    let errors = checked.diagnostics(!local_declarations);
    if !errors.is_empty() {
        let messages = errors
            .into_iter()
            .take(12)
            .map(|d| {
                let text = crate::frontend::diagnostic_message(d);
                if let Some(file) = d.file()
                    && let Some(pos) = d.pos()
                {
                    let path = file.file_name().trim_start_matches("/work/");
                    let pos = file.text().floor_char_boundary(pos as usize) as u32;
                    let (line, col) =
                        tsrs_scanner::get_ecma_line_and_utf16_character_of_position(&*file, pos);
                    format!("{path}:{}:{}: {text}", line + 1, col + 1)
                } else {
                    text
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        bail!(
            "TypeScript {} rejected the project:\n{messages}",
            crate::typescript_version()
        );
    }
    Ok(javascript)
}
