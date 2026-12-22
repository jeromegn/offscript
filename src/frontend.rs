use anyhow::{Context as _, Result, bail, ensure};
use std::sync::{Arc, Mutex};
use tsrs_ast::{Diagnostic, SourceFile};
use tsrs_compiler::{
    Context, EmitOptions, Program, ProgramOptions, new_compiler_host, new_program,
};
use tsrs_core::{CompilerOptions, ModuleKind, P, ScriptTarget, Tristate};

pub(crate) mod library_cache;

pub struct Checked {
    pub program: &'static Program,
    pub context: Context,
    pub file: P<SourceFile>,
}

pub(crate) fn diagnostic_message(d: P<Diagnostic>) -> String {
    let mut bytes = Vec::new();
    tsrs_compiler::diagnosticwriter::write_flattened_diagnostic_message(&mut bytes, d, "\n");
    String::from_utf8(bytes).expect("TypeScript diagnostics are UTF-8")
}

const NATIVE_DECLARATIONS: &str = "declare const console: { log(value: unknown): void };";

pub fn check(source: &str) -> Result<Checked> {
    check_with_host(source, NATIVE_DECLARATIONS, false)
}

pub fn check_with_host(source: &str, host_types: &str, checked_indexes: bool) -> Result<Checked> {
    // The target API accepts arbitrary ambient types. Only the two fixed
    // declaration sets can reuse the standard library's validation.
    let builtin = matches!(
        host_types,
        NATIVE_DECLARATIONS | crate::target::SCRIPT_DECLARATIONS
    );
    check_with_host_files(
        source,
        &[("/host.d.ts", host_types)],
        checked_indexes,
        builtin,
    )
}

#[expect(
    clippy::field_reassign_with_default,
    reason = "CompilerOptions has private fields, preventing external struct-update initialization"
)]
pub fn check_with_host_files(
    source: &str,
    host_files: &[(&str, &str)],
    checked_indexes: bool,
    builtin: bool,
) -> Result<Checked> {
    for directive in ["@ts-ignore", "@ts-nocheck", "@ts-expect-error"] {
        ensure!(
            !source.contains(directive),
            "diagnostic suppression {directive} is unsupported"
        );
    }
    let fs = tsrs_vfs::vfstest::from_map(
        std::iter::once(("/input.ts", source)).chain(host_files.iter().copied()),
        true,
    );
    let host = new_compiler_host(
        "/",
        Arc::new(tsrs_vfs::bundled::wrap_fs(fs)),
        &tsrs_vfs::bundled::lib_path(),
        None,
        None,
        None,
    );
    let host = library_cache::wrap(host);
    let mut options = CompilerOptions::default();
    options.strict = Tristate::True;
    // Native indexing has a mandatory, stronger bounds proof in bounds.rs.
    // Let ordinary x[i] syntax reach that proof; unsafe reads still fail before
    // Wasm emission. Other indexed representations are rejected by the IR.
    options.no_unchecked_indexed_access = if checked_indexes {
        Tristate::True
    } else {
        Tristate::False
    };
    options.exact_optional_property_types = Tristate::True;
    options.no_emit_on_error = Tristate::True;
    options.target = ScriptTarget::ES2024;
    options.module = ModuleKind::ES_NEXT;
    options.lib = Some(vec!["lib.es2024.d.ts".into()]);
    let mut root_files = Vec::with_capacity(1 + host_files.len());
    root_files.push("/input.ts".into());
    for (name, _) in host_files {
        root_files.push((*name).into());
    }
    let config = tsrs_tsoptions::new_parsed_command_line(
        P::new(options),
        root_files,
        vec![],
        Default::default(),
    );
    let mut options = ProgramOptions::new(P::new(config), host);
    options.single_threaded = Tristate::True;
    let context = Context::default();
    let program = new_program(&context, options).map_err(anyhow::Error::msg)?;
    let file = program
        .get_source_file("/input.ts")
        .expect("virtual input file");
    let checked = Checked {
        program,
        context,
        file,
    };
    let diagnostics = checked.diagnostics(builtin);
    if !diagnostics.is_empty() {
        bail!(
            "TypeScript {} rejected the program:\n{}",
            crate::typescript_version(),
            diagnostics
                .into_iter()
                .map(|d| {
                    let text = diagnostic_message(d);
                    if let Some(file) = d.file()
                        && file.file_name() == "/input.ts"
                        && let Some(pos) = d.pos()
                    {
                        // Reuse the checker's line map across diagnostics.
                        let pos = file.text().floor_char_boundary(pos as usize) as u32;
                        let (line, column) =
                            tsrs_scanner::get_ecma_line_and_utf16_character_of_position(
                                &*file, pos,
                            );
                        format!("{text} at line {}, col {}", line + 1, column + 1)
                    } else {
                        text
                    }
                })
                .collect::<Vec<_>>()
                .join("\n")
        );
    }
    Ok(checked)
}

impl Drop for Checked {
    fn drop(&mut self) {
        // SAFETY: each standalone program owns its processed-file set and mapper.
        // Cached libraries share only bound source files in separate regions
        // retained by the compiler host. Checker handles have been dropped and
        // the program's own region is still entered here.
        unsafe { tsrs_compiler::free_unshared_program(self.program) };
    }
}

impl Checked {
    /// The checker binds every source before global diagnostics. Use that
    /// existing tree, including normalized identifiers and hoisted names, to
    /// decide whether the built-in declaration files can have changed meaning.
    fn independent_of_declarations(&self, file: P<SourceFile>) -> bool {
        if !file.module_augmentations().is_empty()
            || !file.ambient_module_names().is_empty()
            || file.global_exports().is_some()
            || !file.referenced_files().is_empty()
            || !file.type_reference_directives().is_empty()
            || !file.lib_reference_directives().is_empty()
        {
            return false;
        }
        if tsrs_ast::is_external_module(file) {
            return true;
        }
        // tsrs creates local tables lazily. A bound file with no table has
        // no names to merge (common for lib files containing only references).
        let Some(globals) = file.locals() else {
            return file.is_bound();
        };
        // A script can silently augment a built-in type. For example, adding
        // index: string to Array<T> breaks RegExpMatchArray in lib.es5.d.ts.
        // Probe the smaller table without allocating a snapshot of its keys.
        self.program.get_source_files().iter().all(|lib| {
            if !lib.is_declaration_file() {
                return true;
            }
            let Some(names) = lib.locals() else {
                return lib.is_bound();
            };
            let (small, large) = if names.len() < globals.len() {
                (names, globals)
            } else {
                (globals, names)
            };
            !(0..small.len()).any(|i| large.has(small.entry(i).0))
        })
    }

    /// A custom host or project-provided .d.ts always requires a full check.
    /// On the fast path, signatures still participate in checking every use.
    pub(crate) fn diagnostics(&self, builtin_declarations: bool) -> Vec<P<Diagnostic>> {
        let program = self.program;
        let ctx = &self.context;
        let mut diagnostics = program.get_syntactic_diagnostics(ctx, None);
        diagnostics.extend(program.get_program_diagnostics());
        diagnostics.extend(program.get_global_diagnostics(ctx));
        let inputs = program
            .get_source_files()
            .iter()
            .copied()
            .filter(|f| !f.is_declaration_file());
        if builtin_declarations
            && diagnostics.is_empty()
            && inputs
                .clone()
                .all(|file| self.independent_of_declarations(file))
        {
            for file in inputs {
                diagnostics.extend(program.get_semantic_diagnostics(ctx, Some(file)));
            }
            if diagnostics.len() > 1 {
                return tsrs_compiler::sort_and_deduplicate_diagnostics(&diagnostics);
            }
        } else {
            diagnostics.extend(program.get_semantic_diagnostics(ctx, None));
        }
        diagnostics
    }

    pub fn javascript(&self) -> Result<String> {
        let output = Mutex::new(String::new());
        let write = |name: &str, text: &str, _: &mut tsrs_compiler::WriteFileData| {
            if name.ends_with(".js") {
                output.lock().unwrap().push_str(text);
            }
            Ok(())
        };
        let result = self
            .program
            .emit(
                &self.context,
                &EmitOptions {
                    target_source_files: Some(vec![self.file]),
                    write_file: Some(&write),
                    ..Default::default()
                },
            )
            .context("TypeScript emit canceled")?;
        ensure!(
            !result.emit_skipped && result.diagnostics.is_empty(),
            "TypeScript emit failed"
        );
        Ok(output.into_inner().unwrap())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::target::{SCRIPT_DECLARATIONS, on_compiler_thread};

    #[test]
    fn ordinary_scripts_check_library_uses_without_rechecking_declarations() -> Result<()> {
        on_compiler_thread("declaration-check", |_| {
            for source in ["console.log(1);", "const n: number = [1, 2].length;"] {
                let checked = check_with_host(source, SCRIPT_DECLARATIONS, true)?;
                assert!(checked.independent_of_declarations(checked.file));
                checked.javascript()?;
            }
            let err = check_with_host("const n: number = ['x'].pop();", SCRIPT_DECLARATIONS, true)
                .err()
                .expect("return type of an ES library method is still checked");
            assert!(err.to_string().contains("not assignable"), "{err}");
            Ok(())
        })
    }

    #[test]
    fn declaration_merges_and_custom_hosts_still_report_library_errors() -> Result<()> {
        on_compiler_thread("declaration-check", |_| {
            for source in [
                "interface Array<T> { index: string }",
                r"interface Arr\u0061y<T> { index: string }",
                "export {}; declare global { interface Array<T> { index: string } }",
            ] {
                let err = check_with_host(source, SCRIPT_DECLARATIONS, true)
                    .err()
                    .expect("the conflicting declaration is in lib.es5.d.ts");
                assert!(err.to_string().contains("RegExpMatchArray"), "{err}");
            }
            let err = check_with_host("1;", "declare const foo: MissingType;", true)
                .err()
                .expect("unused host declarations are still checked");
            assert!(err.to_string().contains("MissingType"), "{err}");
            Ok(())
        })
    }
}
