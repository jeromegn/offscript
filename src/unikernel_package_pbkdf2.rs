//! Link the optional PBKDF2 marker in a standalone core Wasm module.
//! A stock runtime runs the original function and the application's fallback.

use anyhow::{Context, Result, ensure};
use std::borrow::Cow;
use wasm_encoder::{
    EntityType, ImportSection, Module, SectionId,
    reencode::{self, Reencode},
};
use wasmparser::ValType::I32;

use super::WasmShape;

const MODULE: &str = "offscript_crypto_v1";
const NAME: &str = "ocv1_pbkdf2_sha256";
pub(super) const MARKER: &str = "offscript_crypto_v1.ocv1_pbkdf2_sha256";

pub(super) fn link<'a>(wasm: Cow<'a, [u8]>, shape: &mut WasmShape) -> Result<Cow<'a, [u8]>> {
    let Some((marker, ty)) = shape.pbkdf2 else {
        return Ok(wasm);
    };
    let imported = shape.func_imports.len() as u32;
    ensure!(
        marker >= imported,
        "PBKDF2 marker must be defined in the unit"
    );
    ensure!(
        !shape.func_imports.iter().any(|(_, name, ..)| name == NAME),
        "PBKDF2 marker conflicts with an existing import"
    );
    let mut module = Module::new();
    let mut linker = Link {
        imported,
        marker,
        ty,
        defined: 0,
    };
    linker
        .parse_core_module(&mut module, wasmparser::Parser::new(0), &wasm)
        .context("linking guest PBKDF2")?;
    // Slot 0 re-exports the same guest function to the app.
    shape
        .func_imports
        .push((MODULE.into(), NAME.into(), vec![I32; 7], vec![I32]));
    Ok(Cow::Owned(module.finish()))
}

struct Link {
    imported: u32,
    marker: u32,
    ty: u32,
    defined: u32,
}

type Error = reencode::Error<core::convert::Infallible>;

impl Reencode for Link {
    type Error = core::convert::Infallible;

    // The new import goes after all existing imports. Shift references to
    // definitions consistently in calls, exports, elements, start and names.
    fn function_index(&mut self, idx: u32) -> Result<u32, Error> {
        Ok(if idx < self.imported {
            idx
        } else {
            idx.saturating_add(1)
        })
    }

    fn parse_import_section(
        &mut self,
        imports: &mut ImportSection,
        reader: wasmparser::ImportSectionReader<'_>,
    ) -> Result<(), Error> {
        reencode::utils::parse_import_section(self, imports, reader)?;
        imports.import(MODULE, NAME, EntityType::Function(self.ty));
        Ok(())
    }

    fn intersperse_section_hook(
        &mut self,
        module: &mut Module,
        after: Option<SectionId>,
        before: Option<SectionId>,
    ) -> Result<(), Error> {
        if after == Some(SectionId::Type) && before == Some(SectionId::Function) {
            let mut imports = ImportSection::new();
            imports.import(MODULE, NAME, EntityType::Function(self.ty));
            module.section(&imports);
        }
        Ok(())
    }

    fn parse_function_body(
        &mut self,
        code: &mut wasm_encoder::CodeSection,
        body: wasmparser::FunctionBody<'_>,
    ) -> Result<(), Error> {
        let old = self.imported + self.defined;
        self.defined += 1;
        if old != self.marker {
            return reencode::utils::parse_function_body(self, code, body);
        }
        let mut f = wasm_encoder::Function::new([]);
        for i in 0..7 {
            f.instructions().local_get(i);
        }
        f.instructions().call(self.imported).end();
        code.function(&f);
        Ok(())
    }
}
