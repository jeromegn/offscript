//! Checked compile-local oxc syntax for every backend script.
use anyhow::{Result, anyhow};
use oxc_allocator::Allocator;

pub(super) struct Script<'a>(crate::oxc_native::Script<'a>);

pub(super) fn scripts<'a>(arena: &'a Allocator, sources: &[&'a str], runtime: bool, policy:crate::WebLinking) -> Result<Vec<Script<'a>>> {
    let mut found = [false; 4];
    let mut scripts: Vec<_> = sources.iter().map(|&source| {
        let parsed = if runtime || super::is_runtime_source(source) {
            crate::oxc_native::Script::prepare_runtime(arena, source)?
        } else { crate::oxc_native::Script::prepare_whole_policy(arena, source, found,policy)? };
        let script = parsed.ok_or_else(|| anyhow!("unsupported oxc backend script syntax"))?;
        if let Some(features) = script.features { found = features; }
        Ok(Script(script))
    }).collect::<Result<_>>()?;
    // Target scripts share globals. Analyse their combined text as well, so an
    // alias or callable exported by an SDK is visible in the application script.
    if !runtime && policy==crate::WebLinking::Conservative {
        let user: Vec<_> = sources.iter().filter(|s| !super::is_runtime_source(s)).copied().collect();
        if user.len() > 1 {
            let joined = user.join(";\n");
            let arena = Allocator::default();
            let mask = crate::oxc_native::Script::prepare_whole_policy(&arena, &joined, [false;4],policy)
                .ok().flatten().map_or(crate::web_platform::ALL, |s|s.web_features);
            for script in &mut scripts { script.0.web_features |= mask; }
        }
    }
    Ok(scripts)
}

pub(super) fn runtime<'a>(arena: &'a Allocator, source: &'a str) -> Result<Script<'a>> {
    crate::oxc_native::Script::prepare_runtime(arena, source)?
        .map(Script).ok_or_else(|| anyhow!("unsupported oxc runtime script syntax"))
}

impl<'a> Script<'a> {
    pub(super) fn web_features(&self) -> u64 { self.0.web_features }
    pub(super) fn uses_http_body_api(&self) -> bool {
        self.0.features.is_some() && crate::module_bundle::uses_http_body_api(&self.0.program)
    }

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
        let error = scripts(&arena, &sources, false,crate::WebLinking::Names).err().expect("duplicate binding");
        assert!(error.is::<crate::oxc_native::Syntax>());
        let message = error.to_string();
        assert!(message.contains("earlier"), "{message}");
        assert!(!message.contains("later"), "{message}");
    }

    #[test]
    fn target_sources_share_web_alias_analysis() {
        let arena = Allocator::default();
        let scripts = scripts(&arena, &["var root = globalThis;", "var key = 'Readable' + 'Stream'; root[key];"], false,crate::WebLinking::Conservative).unwrap();
        assert_eq!(scripts.iter().fold(0,|mask,s|mask|s.web_features()), crate::web_platform::ALL);
        let scripts = super::scripts(&arena, &["function sdk(){return 1}", "print(sdk());"], false,crate::WebLinking::Conservative).unwrap();
        assert_eq!(scripts.iter().fold(0,|mask,s|mask|s.web_features()),crate::web_platform::bit(crate::web_platform::Group::Console));
    }

    #[test]
    fn syntax_errors_keep_the_native_syntax_category() {
        let arena = Allocator::default();
        let error = scripts(&arena, &["var broken = ;"], false,crate::WebLinking::Names).err().expect("syntax error");
        assert!(error.is::<crate::oxc_native::Syntax>(), "{error:#}");
    }
}
