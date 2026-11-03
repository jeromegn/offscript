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
    fn parser_binding_index_preserves_slots_escapes_and_late_declarations() {
        use boa_ast::scope::Scope;
        let scope=Scope::new(Scope::new_global(),true);
        for index in 0..64 {
            let _ = scope.create_mutable_binding(format!("binding{index}").as_str().into(),true);
        }
        // Force the adaptive index to materialize before later appends.
        let name="binding31".into();
        assert_eq!(scope.get_binding(&name).unwrap().binding_index(),31);
        let same=Scope::new(Scope::new_global(),true);
        for index in 0..64 { let _=same.create_mutable_binding(format!("binding{index}").as_str().into(),true); }
        assert_eq!(same,scope,"derived lookup cache must not affect equality");
        let late=scope.create_mutable_binding("late".into(),true).name().clone();
        assert_eq!(scope.create_mutable_binding(late.clone(),true).binding_index(),64);
        assert_eq!(scope.create_mutable_binding(name.clone(),true).binding_index(),31);
        assert!(scope.has_binding(&late)); assert!(!scope.has_lex_binding(&late));
        assert!(scope.get_binding_reference(&name).unwrap().local());
        Scope::new(scope.clone(),true).access_binding(&name,false);
        assert!(!scope.get_binding_reference(&name).unwrap().local());
        assert_eq!(scope.set_mutable_binding(late.clone()).unwrap().locator().binding_index(),64);
        assert_eq!(scope.get_identifier_reference(late).locator().binding_index(),64);
    }
}
