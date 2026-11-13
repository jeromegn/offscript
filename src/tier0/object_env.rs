//! Object environments keep their existing runtime resolution semantics. Only
//! functions containing or enclosed by with use these opcodes.
use super::*;

pub(super) fn opcode(op: Op) -> Op {
    match op {
        Op::Read => Op::WithRead,
        Op::Resolve => Op::WithResolve,
        Op::TypeofName => Op::WithTypeofName,
        Op::DeleteName => Op::WithDelete,
        Op::Write => Op::WithWrite,
        Op::ReadReference => Op::WithReadReference,
        Op::WriteVar => Op::WithWriteVar,
        _ => op,
    }
}

impl<'a> Emitter<'a, '_> {
    pub(super) fn with_statement(&mut self, statement: &'a WithStatement<'a>) -> Option<()> {
        self.expr(&statement.object)?;
        // The environment stack also describes native child captures. An
        // empty captured layout consumes a depth without declaring bindings.
        let index = self.body.layouts.len();
        self.body.layouts.push(LexicalLayout { bindings: Vec::new(), captured: true, stats: 0, frame: None });
        self.environments.push(index);
        self.op(Op::WithEnter);
        self.statement(&statement.body)?;
        self.leave_block(true)
    }
}

pub(super) fn handlers(module: &mut WatModule, save_scope: &str, get: impl Fn(usize) -> String) -> Vec<String> {
    if module.get_function("fs_with_scope").is_none() { return vec!["unreachable".into(); 9]; }
    crate::ecmascript::raw(module, "fs_tier0_with_write",
        &[("$scope", T::r#ref("$Scope")), ("$name", T::I32), ("$value", T::Anyref)], None, &[],
        "local.get $scope local.get $name call $fs_with_resolve_binding local.get $name local.get $value call $fs_with_put_binding_reference");
    vec![
        format!("local.get $scope local.get $acc call $ToObject call $fs_with_scope local.set $scope {save_scope}"),
        "local.get $scope local.get $pc i32.load offset=1 call $fs_with_get_variable local.set $acc".into(),
        "local.get $scope local.get $pc i32.load offset=1 call $fs_with_resolve_binding local.set $acc".into(),
        "local.get $scope local.get $pc i32.load offset=1 call $fs_with_typeof_variable local.set $acc".into(),
        "local.get $scope local.get $pc i32.load offset=1 call $fs_with_delete_identifier local.set $acc".into(),
        format!("{} ref.cast (ref null $Scope) local.get $pc i32.load offset=1 local.get $acc call $fs_with_put_binding_reference", get(5)),
        format!("{} ref.cast (ref null $Scope) local.get $pc i32.load offset=1 call $fs_with_get_binding_reference local.set $acc", get(5)),
        "local.get $scope local.get $pc i32.load offset=1 local.get $acc call $fs_tier0_with_write".into(),
        format!("{} ref.cast (ref null $Scope) call $fs_with_reference_this local.set $acc", get(1)),
    ]
}
