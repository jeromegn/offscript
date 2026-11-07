//! Checked compile-local oxc syntax for every backend script.
use anyhow::{Result, anyhow};
use oxc_allocator::Allocator;

pub(super) struct Script<'a>(crate::oxc_native::Script<'a>);

pub(super) fn scripts<'a>(arena: &'a Allocator, sources: &[&'a str], runtime: bool) -> Result<Vec<Script<'a>>> {
    let mut found = [false; 4];
    sources.iter().map(|&source| {
        let parsed = if runtime || super::is_runtime_source(source) {
            crate::oxc_native::Script::prepare_runtime(arena, source)?
        } else { crate::oxc_native::Script::prepare_whole(arena, source, found)? };
        let script = parsed.ok_or_else(|| anyhow!("unsupported oxc backend script syntax"))?;
        if let Some(features) = script.features { found = features; }
        Ok(Script(script))
    }).collect()
}

pub(super) fn runtime<'a>(arena: &'a Allocator, source: &'a str) -> Result<Script<'a>> {
    crate::oxc_native::Script::prepare_runtime(arena, source)?
        .map(Script).ok_or_else(|| anyhow!("unsupported oxc runtime script syntax"))
}

impl<'a> Script<'a> {
    pub(super) fn features(&self) -> [bool; 4] { self.0.features.unwrap_or([false; 4]) }

    pub(super) fn attach_hints(&self, hints: &crate::type_hints::TypeHints) -> std::collections::HashMap<usize, crate::type_hints::FunctionHint> {
        crate::type_hints::attach_oxc(&self.0.program, hints)
    }

    pub(super) fn uses_with(&self) -> bool { self.0.uses_with() }

    pub(super) fn uses_async_iteration(&self) -> bool {
        crate::syntax_support::uses_async_iteration_oxc(&self.0.program)
    }

    pub(super) fn translate(&mut self, translator: &mut jawsm::WasmTranslator, arena: &'a Allocator) -> Result<()> {
        self.0.translate(translator, arena)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostic_order_stops_at_the_first_source() {
        let arena = Allocator::default();
        let sources = ["let earlier; let earlier;", "var later = ;"];
        let error = scripts(&arena, &sources, false).err().expect("duplicate binding");
        assert!(error.is::<crate::oxc_native::Syntax>());
        let message = error.to_string();
        assert!(message.contains("earlier"), "{message}");
        assert!(!message.contains("later"), "{message}");
    }

    #[test]
    fn syntax_errors_keep_the_native_syntax_category() {
        let arena = Allocator::default();
        let error = scripts(&arena, &["var broken = ;"], false).err().expect("syntax error");
        assert!(error.is::<crate::oxc_native::Syntax>(), "{error:#}");
    }
}
