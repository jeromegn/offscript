use anyhow::{Result, bail, ensure};
use std::sync::{Arc, Mutex};
use tsrs_ast::SourceFile;
use tsrs_compiler::{
    Context, EmitOptions, Program, ProgramOptions, new_compiler_host, new_program,
};
use tsrs_core::{CompilerOptions, ModuleKind, P, ScriptTarget, Tristate};

pub struct Checked {
    pub program: &'static Program,
    pub context: Context,
    pub file: P<SourceFile>,
}

pub fn check(source: &str) -> Result<Checked> {
    check_with_host(
        source,
        "declare const console: { log(value: unknown): void };",
        false,
    )
}

pub fn check_with_host(source: &str, host_types: &str, checked_indexes: bool) -> Result<Checked> {
    check_with_host_files(source, &[("/host.d.ts", host_types)], checked_indexes)
}

#[expect(
    clippy::field_reassign_with_default,
    reason = "CompilerOptions has private fields, preventing external struct-update initialization"
)]
pub fn check_with_host_files(
    source: &str,
    host_files: &[(&str, &str)],
    checked_indexes: bool,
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
    let program = new_program(options);
    let context = Context::default();
    let file = program
        .get_source_file("/input.ts")
        .expect("virtual input file");
    let checked = Checked {
        program,
        context,
        file,
    };
    let context = &checked.context;
    let mut diagnostics = program.get_syntactic_diagnostics(context, None);
    diagnostics.extend(program.get_program_diagnostics());
    diagnostics.extend(program.get_global_diagnostics(context));
    diagnostics.extend(program.get_semantic_diagnostics(context, None));
    if !diagnostics.is_empty() {
        bail!(
            "TypeScript {} rejected the program:\n{}",
            crate::typescript_version(),
            diagnostics
                .into_iter()
                .map(|d| {
                    let text = tsrs_compiler::diagnosticwriter::flatten_diagnostic_message(d, "\n");
                    if let Some(file) = d.file()
                        && file.file_name() == "/input.ts"
                        && let Some(pos) = d.pos()
                    {
                        // Reuse the checker's line map across diagnostics.
                        let pos = file.text().floor_char_boundary(pos as usize) as u32;
                        let (line, column) = tsrs_scanner::get_ecma_line_and_utf16_character_of_position(&*file, pos);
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
        // SAFETY: this private owner only creates standalone programs. Its checker
        // handles have been dropped and no AST pointers escape compile_in_region.
        // The surrounding region is still entered until after this destructor runs.
        unsafe { tsrs_compiler::free_unshared_program(self.program) };
    }
}

impl Checked {
    pub fn javascript(&self) -> Result<String> {
        let output = Mutex::new(String::new());
        let write = |name: &str, text: &str, _: &mut tsrs_compiler::WriteFileData| {
            if name.ends_with(".js") {
                output.lock().unwrap().push_str(text);
            }
            Ok(())
        };
        let result = self.program.emit(
            &self.context,
            &EmitOptions {
                target_source_files: Some(vec![self.file]),
                write_file: Some(&write),
                ..Default::default()
            },
        );
        ensure!(
            !result.emit_skipped && result.diagnostics.is_empty(),
            "TypeScript emit failed"
        );
        Ok(output.into_inner().unwrap())
    }
}
