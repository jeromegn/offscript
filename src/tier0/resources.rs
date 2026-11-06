//! Synchronous resource scopes use the runtime's existing linked records and
//! bytecode exception handlers. No stack or handler is added to ordinary scopes.
use super::*;

pub(super) fn declaration<'a>(statement: &'a Statement<'a>) -> Option<&'a VariableDeclaration<'a>> {
    if let Statement::VariableDeclaration(declaration) = statement { Some(declaration) } else { None }
}

pub(super) struct ResourceScope {
    mark: u16,
    resources: u16,
    handler: u16,
    on_throw: usize,
}

impl<'a> Emitter<'a, '_> {
    pub(super) fn begin_resources(
        &mut self, declarations: impl IntoIterator<Item = &'a VariableDeclaration<'a>>,
    ) -> Option<Option<ResourceScope>> {
        let mut needed = false;
        for declaration in declarations {
            match declaration.kind {
                VariableDeclarationKind::AwaitUsing => return self.unsupported("async resource binding"),
                VariableDeclarationKind::Using => needed = true,
                _ => {},
            }
        }
        if !needed { return Some(None); }
        let mark = self.next;
        let resources = self.temp()?;
        self.op(Op::ResourceNew);
        self.reg_op(Op::Store, resources);
        // Keep the stack below the handler's temporary-clear boundary so it
        // survives an initializer/body exception until disposal completes.
        let (handler, on_throw) = self.handler(CleanupKind::Resources(resources))?;
        Some(Some(ResourceScope { mark, resources, handler, on_throw }))
    }

    pub(super) fn dispose_resources(&mut self, resources: u16, throwing: bool) {
        self.reg_op(Op::ResourceDispose, resources);
        self.body.code.push(if throwing { 2 } else { 0 });
        self.clear(resources);
    }

    pub(super) fn end_resources(&mut self, scope: Option<ResourceScope>) -> Option<()> {
        let Some(scope) = scope else { return Some(()); };
        self.end_handler(scope.handler);
        self.cleanups.pop()?;
        self.dispose_resources(scope.resources, false);
        let done = self.jump(Op::Jump);
        self.patch(scope.on_throw, self.body.code.len());
        self.end_handler(scope.handler);
        // The disposal helper preserves the pending exception, chaining
        // disposer errors with SuppressedError, and always rethrows it.
        self.dispose_resources(scope.resources, true);
        self.op(Op::Throw);
        self.patch(done, self.body.code.len());
        self.next = scope.mark;
        Some(())
    }
}
