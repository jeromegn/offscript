//! Borrowed structured-body traversal. Analysis never clones instruction payloads.
use tarnik_ast::{WatInstruction as W, InstructionsListWrapped};
pub(crate) fn children(w: &W, mut visit: impl FnMut(&InstructionsListWrapped)) {
    match w {
        W::Block { instructions, .. } | W::Loop { instructions, .. } => visit(instructions),
        W::If { then, r#else } => { visit(then); if let Some(other) = r#else { visit(other); } }
        W::Try { try_block, catches, catch_all } => {
            visit(try_block); for (_, body) in catches { visit(body); }
            if let Some(body) = catch_all { visit(body); }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn catalog_binding_identity_preserves_escapes_and_late_declarations() {
        use crate::function_catalog::{FunctionCatalog, Storage};
        let mut source = String::from("function outer() {");
        for index in 0..64 { source.push_str(&format!("var binding{index};")); }
        // Reference a middle binding before later declarations and a duplicate
        // var. The catalog must retain one identity per binding and record the
        // closure capture without moving unrelated locals into Scope storage.
        source.push_str("binding31; var late; var late; return () => binding31; }");
        let catalog = FunctionCatalog::parse(&source).unwrap();
        let scope = catalog.functions[1].scope;
        let bindings: Vec<_> = catalog.bindings.iter().filter(|binding| binding.scope == scope).collect();
        assert_eq!(bindings.len(), 65);
        for (index, binding) in bindings[..64].iter().enumerate() {
            assert_eq!(catalog.name(binding.name), format!("binding{index}"));
            assert_eq!(binding.captured, index == 31);
            assert_eq!(binding.storage, if index == 31 { Storage::Scope } else { Storage::Register });
        }
        assert_eq!(catalog.name(bindings[64].name), "late");
        assert_eq!(bindings[64].storage, Storage::Register);
        let arrow = &catalog.functions[2];
        let captures = &catalog.captures[arrow.captures.start as usize..arrow.captures.end as usize];
        assert!(captures.iter().any(|capture| catalog.name(capture.name) == "binding31" && capture.scope() == Some(scope)));
    }
}
