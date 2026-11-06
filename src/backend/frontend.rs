//! Compile-local syntax for the backend's scripts. Runtime sources use oxc;
//! compatibility callers keep their existing source-ordered interner barrier.
use anyhow::Result;
use boa_interner::Interner;
use oxc_allocator::Allocator;

pub(super) struct Script<'a> {
    source: &'a str,
    syntax: Syntax<'a>,
}

enum Syntax<'a> {
    Oxc(crate::oxc_native::Script<'a>),
    Boa(boa_ast::Script),
}

pub(super) fn scripts<'a>(arena: &'a Allocator, sources: &[&'a str], runtime: bool) -> Result<(Vec<Script<'a>>, Interner)> {
    let eager = crate::oxc_native::eager_enabled();
    let mut native = Vec::with_capacity(sources.len());
    let mut compatibility = Vec::new();
    for &source in sources {
        let parsed = if eager && (runtime || super::is_runtime_source(source)) {
            crate::oxc_native::Script::prepare_runtime(arena, source)?
        } else { None };
        if parsed.is_none() { compatibility.push(source); }
        native.push(parsed);
    }
    let (parsed, interner) = crate::script_frontend::parse_scripts(&compatibility)?;
    let mut parsed = parsed.into_iter();
    let scripts = sources.iter().zip(native).map(|(&source, native)| Script {
        source,
        syntax: native.map_or_else(|| Syntax::Boa(parsed.next().expect("compatibility source slot")), Syntax::Oxc),
    }).collect();
    Ok((scripts, interner))
}

pub(super) fn runtime<'a>(arena: &'a Allocator, source: &'a str, interner: &mut Interner) -> Result<Script<'a>> {
    let syntax = if crate::oxc_native::eager_enabled()
        && let Some(native) = crate::oxc_native::Script::prepare_runtime(arena, source)? {
        Syntax::Oxc(native)
    } else { Syntax::Boa(crate::script_frontend::parse(source, interner)?) };
    Ok(Script { source, syntax })
}

impl<'a> Script<'a> {
    pub(super) fn boa(&self) -> Option<&boa_ast::Script> {
        match &self.syntax { Syntax::Boa(script) => Some(script), Syntax::Oxc(_) => None }
    }

    pub(super) fn uses_with(&self) -> bool {
        match &self.syntax {
            Syntax::Boa(script) => crate::syntax_support::uses_with(script),
            Syntax::Oxc(script) => script.uses_with(),
        }
    }

    pub(super) fn uses_async_iteration(&self) -> bool {
        match &self.syntax {
            Syntax::Boa(script) => crate::syntax_support::uses_async_iteration(script),
            Syntax::Oxc(script) => crate::syntax_support::uses_async_iteration_oxc(&script.program),
        }
    }

    pub(super) fn translate(&mut self, translator: &mut jawsm::WasmTranslator, arena: &'a Allocator, user: bool) -> Result<()> {
        match &mut self.syntax {
            Syntax::Oxc(script) => script.translate(translator, arena),
            Syntax::Boa(script) => {
                if user && crate::oxc_native::eager_enabled()
                    && crate::oxc_native::translate_script(translator, self.source)? { return Ok(()) }
                super::translate_script(translator, script, self.source, user)
            }
        }
    }
}
