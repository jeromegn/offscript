//! Resource scopes use the native compiler's linked records and the caller's
//! bytecode handlers/suspensions. Ordinary scopes allocate no resource state.
use super::*;
use super::direct_eval::Arg;

pub(super) fn declaration<'a>(statement: &'a Statement<'a>) -> Option<&'a VariableDeclaration<'a>> {
    if let Statement::VariableDeclaration(declaration) = statement { Some(declaration) } else { None }
}

pub(super) struct ResourceScope {
    mark: u16,
    resources: u16,
    asynchronous: bool,
    handler: u16,
    on_throw: usize,
}

impl<'a> Emitter<'a, '_> {
    pub(super) fn begin_resources(
        &mut self, declarations: impl IntoIterator<Item = &'a VariableDeclaration<'a>>,
    ) -> Option<Option<ResourceScope>> {
        let mut needed = false;
        let mut asynchronous = false;
        for declaration in declarations {
            match declaration.kind {
                VariableDeclarationKind::AwaitUsing => { needed = true; asynchronous = true; },
                VariableDeclarationKind::Using => needed = true,
                _ => {},
            }
        }
        if !needed { return Some(None); }
        if asynchronous && self.body.suspension & 2 == 0 { return self.unsupported("suspension"); }
        let mark = self.next;
        let resources = self.temp()?;
        if asynchronous { self.intrinsic("$fs_async_resource_scope_create", &[])?; }
        else { self.op(Op::ResourceNew); }
        self.reg_op(Op::Store, resources);
        // Resource roots survive initializer/body exceptions until disposal.
        let (handler, on_throw) = self.handler(CleanupKind::Resources(resources, asynchronous))?;
        Some(Some(ResourceScope { mark, resources, asynchronous, handler, on_throw }))
    }

    pub(super) fn add_resource(&mut self, kind: VariableDeclarationKind) -> Option<()> {
        if !matches!(kind, VariableDeclarationKind::Using | VariableDeclarationKind::AwaitUsing) { return Some(()); }
        let (resources, asynchronous) = self.cleanups.iter().rev().find_map(|cleanup| {
            if let CleanupKind::Resources(resources, asynchronous) = cleanup.kind { Some((resources, asynchronous)) } else { None }
        })?;
        if asynchronous {
            let mark = self.next;
            let value = self.temp()?;
            self.reg_op(Op::Store, value);
            self.intrinsic(if kind == VariableDeclarationKind::AwaitUsing { "$fs_async_resource_scope_add_await" } else { "$fs_async_resource_scope_add_sync" }, &[Arg::Register(resources), Arg::Register(value)])?;
            self.reg_op(Op::Load, value);
            self.clear(value);
            self.next = mark;
        } else { self.reg_op(Op::ResourceAdd, resources); }
        Some(())
    }

    pub(super) fn dispose_resources(&mut self, resources: u16, asynchronous: bool, throwing: bool) -> Option<()> {
        if asynchronous { self.dispose_async_resources(resources, throwing)?; }
        else {
            self.reg_op(Op::ResourceDispose, resources);
            self.body.code.push(if throwing { 2 } else { 0 });
        }
        self.clear(resources);
        Some(())
    }

    // Match lower_async_resource_scope_disposal: no inner disposal Promise and
    // no extra Await after the final resource. All roots live in this frame.
    fn dispose_async_resources(&mut self, resources: u16, throwing: bool) -> Option<()> {
        let mark = self.next;
        let original = self.temp()?;
        self.reg_op(Op::Store, original);
        let cursor = self.temp()?;
        let next = self.temp()?;
        let error = self.temp()?;
        let has_error = self.temp()?;
        let disposal_error = self.temp()?;
        let needs_await = self.temp()?;
        let has_awaited = self.temp()?;
        let caught = self.temp()?;
        self.reg_op(Op::Load, original); self.reg_op(Op::Store, error);
        self.op(if throwing { Op::True } else { Op::False }); self.reg_op(Op::Store, has_error);
        for slot in [disposal_error, needs_await, has_awaited] { self.op(Op::False); self.reg_op(Op::Store, slot); }
        self.intrinsic("$fs_async_stack_begin", &[Arg::Register(resources)])?;
        self.reg_op(Op::Store, cursor);
        let start = self.body.code.len();
        self.reg_op(Op::Load, cursor);
        let done = self.jump(Op::JumpNullish);
        self.intrinsic("$fs_async_resource_next", &[Arg::Register(cursor)])?;
        self.reg_op(Op::Store, next);
        self.intrinsic("$fs_async_resource_is_nullish", &[Arg::Register(cursor)])?;
        let not_nullish = self.jump(Op::JumpFalse);
        self.op(Op::True); self.reg_op(Op::Store, needs_await);
        let nullish_next = self.jump(Op::Jump);
        self.patch(not_nullish, self.body.code.len());
        self.intrinsic("$fs_async_resource_is_plain_sync", &[Arg::Register(cursor)])?;
        let asynchronous = self.jump(Op::JumpFalse);
        self.await_nullish_resource(needs_await, has_awaited)?;
        let (handler, on_throw) = self.handler(CleanupKind::Handler)?;
        self.intrinsic("$fs_async_resource_call", &[Arg::Register(cursor)])?;
        self.end_handler(handler); self.cleanups.pop()?;
        let sync_next = self.jump(Op::Jump);
        self.patch(on_throw, self.body.code.len()); self.end_handler(handler);
        self.resource_error(caught, error, has_error, disposal_error)?;
        let sync_error_next = self.jump(Op::Jump);
        self.patch(asynchronous, self.body.code.len());
        let (handler, on_throw) = self.handler(CleanupKind::Handler)?;
        self.intrinsic("$fs_async_resource_call", &[Arg::Register(cursor)])?;
        self.end_handler(handler); self.cleanups.pop()?;
        let await_result = self.jump(Op::Jump);
        self.patch(on_throw, self.body.code.len()); self.end_handler(handler);
        self.reg_op(Op::Store, caught);
        self.intrinsic("$fs_async_resource_is_sync", &[Arg::Register(cursor)])?;
        let async_error = self.jump(Op::JumpFalse);
        self.intrinsic("$fs_async_resource_scope_rejected", &[Arg::Register(caught)])?;
        let await_rejection = self.jump(Op::Jump);
        self.patch(async_error, self.body.code.len());
        self.reg_op(Op::Load, caught);
        self.resource_error(caught, error, has_error, disposal_error)?;
        let async_error_next = self.jump(Op::Jump);
        self.patch(await_result, self.body.code.len());
        self.patch(await_rejection, self.body.code.len());
        // Preserve the result while setting the await bookkeeping flags.
        self.reg_op(Op::Store, caught);
        self.op(Op::True); self.reg_op(Op::Store, has_awaited);
        self.op(Op::False); self.reg_op(Op::Store, needs_await);
        let (handler, on_throw) = self.handler(CleanupKind::Handler)?;
        self.reg_op(Op::Load, caught); self.suspend(3)?;
        self.end_handler(handler); self.cleanups.pop()?;
        let awaited_next = self.jump(Op::Jump);
        self.patch(on_throw, self.body.code.len()); self.end_handler(handler);
        self.resource_error(caught, error, has_error, disposal_error)?;
        let advance = self.body.code.len();
        for at in [nullish_next, sync_next, sync_error_next, async_error_next, awaited_next] { self.patch(at, advance); }
        self.reg_op(Op::Load, next); self.reg_op(Op::Store, cursor);
        self.clear(next); self.clear(caught);
        self.jump_to(start);
        self.patch(done, self.body.code.len());
        self.await_nullish_resource(needs_await, has_awaited)?;
        self.reg_op(Op::Load, disposal_error);
        let normal = self.jump(Op::JumpFalse);
        self.reg_op(Op::Load, error); self.op(Op::Throw);
        self.patch(normal, self.body.code.len());
        self.reg_op(Op::Load, original);
        for slot in mark..self.next { self.clear(slot); }
        self.next = mark;
        Some(())
    }

    fn resource_error(&mut self, caught: u16, error: u16, has_error: u16, disposal_error: u16) -> Option<()> {
        self.reg_op(Op::Store, caught);
        self.reg_op(Op::Load, has_error);
        let first = self.jump(Op::JumpFalse);
        self.intrinsic("$fs_async_resource_scope_suppressed_error", &[Arg::Register(caught), Arg::Register(error)])?;
        let store = self.jump(Op::Jump);
        self.patch(first, self.body.code.len()); self.reg_op(Op::Load, caught);
        self.patch(store, self.body.code.len()); self.reg_op(Op::Store, error);
        self.op(Op::True); self.reg_op(Op::Store, has_error); self.reg_op(Op::Store, disposal_error);
        Some(())
    }

    fn await_nullish_resource(&mut self, needs_await: u16, has_awaited: u16) -> Option<()> {
        self.reg_op(Op::Load, needs_await);
        let no_need = self.jump(Op::JumpFalse);
        self.reg_op(Op::Load, has_awaited);
        let already = self.jump(Op::JumpTrue);
        self.op(Op::False); self.reg_op(Op::Store, needs_await);
        self.op(Op::Undefined); self.suspend(3)?;
        self.patch(no_need, self.body.code.len()); self.patch(already, self.body.code.len());
        Some(())
    }

    pub(super) fn end_resources(&mut self, scope: Option<ResourceScope>) -> Option<()> {
        let Some(scope) = scope else { return Some(()); };
        self.end_handler(scope.handler);
        self.cleanups.pop()?;
        self.dispose_resources(scope.resources, scope.asynchronous, false)?;
        let done = self.jump(Op::Jump);
        self.patch(scope.on_throw, self.body.code.len());
        self.end_handler(scope.handler);
        self.dispose_resources(scope.resources, scope.asynchronous, true)?;
        self.op(Op::Throw);
        self.patch(done, self.body.code.len());
        self.next = scope.mark;
        Some(())
    }
}
