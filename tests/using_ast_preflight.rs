use boa_ast::{
    declaration::{Declaration, LexicalDeclaration, Variable, VariableList},
    expression::{literal::Literal, Identifier},
    operations::bound_names,
    statement::Block, Script, Statement, StatementList, StatementListItem,
};
use ferroscript_interner::{Interner, ToInternedString};

fn script_with(declaration: LexicalDeclaration) -> Script {
    Script::new(StatementList::new(
        vec![StatementListItem::from(Declaration::Lexical(declaration))],
        false,
    ))
}

fn script_with_block(declaration: LexicalDeclaration) -> Script {
    let block = Block::from(vec![StatementListItem::from(Declaration::Lexical(declaration))]);
    Script::new(StatementList::new(
        vec![StatementListItem::from(Statement::Block(block))],
        false,
    ))
}

fn resource_declaration(interner: &mut Interner, asynchronous: bool) -> LexicalDeclaration {
    let identifier = Identifier::new(interner.get_or_intern("resource"));
    let variables = VariableList::try_from(vec![Variable::from_identifier(
        identifier,
        Some(Literal::from(5).into()),
    )])
        .expect("one declaration should form a variable list");
    if asynchronous {
        LexicalDeclaration::AwaitUsing(variables)
    } else {
        LexicalDeclaration::Using(variables)
    }
}

#[test]
fn translator_lowers_sync_resources_and_rejects_async_resources() {
    for asynchronous in [false, true] {
        let mut interner = Interner::default();
        let declaration = resource_declaration(&mut interner, asynchronous);
        assert!(declaration.is_const());
        assert_eq!(declaration.is_using(), !asynchronous);
        assert_eq!(declaration.is_await_using(), asynchronous);
        assert_eq!(bound_names(&declaration).len(), 1);
        assert_eq!(
            declaration.to_interned_string(&interner),
            if asynchronous { "await using resource = 5" } else { "using resource = 5" }
        );

        if asynchronous {
            let script = script_with_block(declaration);
            let mut translator = jawsm::WasmTranslator::new(
                interner,
                jawsm::wasm::generate_module(),
            );
            assert_eq!(
                translator.translate_script(&script),
                Err("explicit resource declarations in this scope are not supported by lowering")
            );
            assert_eq!(translator.function_stack[0].body.borrow().len(), 0);
        } else {
            let top_level = script_with(declaration);
            let mut translator = jawsm::WasmTranslator::new(
                interner,
                jawsm::wasm::generate_module(),
            );
            assert_eq!(
                translator.translate_script(&top_level),
                Err("explicit resource declarations in this scope are not supported by lowering")
            );

            let mut interner = Interner::default();
            let declaration = resource_declaration(&mut interner, false);
            let script = script_with_block(declaration);
            let mut translator = jawsm::WasmTranslator::new(
                interner,
                jawsm::wasm::generate_module(),
            );
            assert_eq!(translator.translate_script(&script), Ok(()));
            let body = format!("{:?}", translator.function_stack[0].body.borrow());
            assert!(body.contains("$fs_create_disposable_resources"));
            assert!(body.contains("$fs_declare_using"));
            assert!(body.contains("$fs_dispose_resources"));
        }
    }
}
