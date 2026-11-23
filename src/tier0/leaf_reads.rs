//! Small arrow callbacks that can return directly from the caller's window.
//! The marked opcode has the same operands and ordinary dispatch as the first
//! instruction it replaces. Cache misses take the full call before any
//! observable operation (including receiver conversion or a global getter).
use super::{Op, T, WatModule};

pub(super) fn mark(code: &mut [u8]) {
    let Some(flags) = code.get(20..24) else { return };
    if u32::from_le_bytes(flags.try_into().unwrap())
        & !(super::REGISTER_INPUTS
            | super::UNOBSERVED_RECEIVER
            | super::HAS_PARAM_FEEDBACK
            | super::PARAM_FEEDBACK_OPEN)
        != 4
    {
        return;
    }
    let ops = &mut code[36..];
    let is = |at, op: Op| ops.get(at) == Some(&(op.primary()));
    let kind = if is(0, Op::Load) && is(3, Op::DescriptorLiteral) && is(5, Op::Return) {
        Op::LeafParameterDescriptor
    } else if is(0, Op::ReadCached) && (is(9, Op::Return)
        || is(9, Op::GetRegisterKey) && is(12, Op::Return)
        || is(9, Op::DescriptorLiteral) && is(11, Op::Return)
        || is(9, Op::Store) && create_return(ops)) {
        Op::LeafBinding
    } else {
        return;
    };
    ops[0] = kind.primary();
}

// Match the actual call registers, including the saved receiver. The first
// ReadCached can yield a captured function directly, the public constructor,
// or an ordinary holder. The callee's code is still checked on every hit.
fn create_return(ops: &[u8]) -> bool {
    let is = |at, op: Op| ops.get(at) == Some(&(op.primary()));
    let reg = |at| ops.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    let (arg, callee, receiver) = if is(12, Op::ReadCached) {
        (12, reg(10), Some(u16::MAX))
    } else {
        let saved = if is(12, Op::ObjectMethod) && ops.get(13) == Some(&0) {
            14
        } else if is(12, Op::Get) {
            12 + 5 + crate::lookups::SITE_BYTES
        } else { return false };
        if !is(saved, Op::Store) || !is(saved + 3, Op::ReadCached) || reg(saved + 1) == reg(10) { return false }
        (saved + 3, reg(saved + 1), reg(10))
    };
    let last = arg + 9;
    let call = if is(last, Op::TryCreate) { last + 1 }
        else if is(last, Op::Store) { last + 3 } else { return false };
    (is(call, Op::TailCall) || is(call, Op::FeedbackTailCall))
        && is(call + 12, Op::Return) && ops[call + 7] == 1
        && reg(call + 1) == callee && reg(call + 3) == receiver
        && (is(last, Op::TryCreate) || (reg(call + 5) == reg(last + 1)
            && reg(last + 1) != callee && reg(last + 1) != receiver))
}

pub(super) fn install(module: &mut WatModule) {
    crate::ecmascript::raw(module, "fs_tier0_peek_binding", &[("$pc", T::I32)], Some(T::Anyref),
        &[("$way", T::I32), ("$row", T::I32), ("$entries", T::r#ref("$EntriesArray")), ("$v", T::Anyref)],
        "block $miss
           local.get $pc i32.load offset=5 local.tee $way i32.const -2 i32.gt_s br_if $miss
           i32.const -2 local.get $way i32.sub local.tee $way i32.const 4 i32.shl global.get $fs_global_reads_offset
           i32.add local.tee $row i32.load local.get $pc i32.load offset=1 i32.ne br_if $miss
           local.get $row i32.load offset=8 global.get $fs_global_read_epoch i32.ne br_if $miss
           (block $data (result (ref $Property))
             global.get $fs_global_read_properties local.get $way array.get $PropertyEntriesArray br_on_non_null $data
             local.get $row i32.load offset=4 i32.const 1073741824 i32.sub local.tee $way
             global.get $global_scope struct.get $Scope $size i32.ge_u br_if $miss
             global.get $global_scope struct.get $Scope $entries local.tee $entries local.get $way i32.const 1 i32.shl
             local.tee $way array.get $EntriesArray br_on_null $miss call $fs_binding_key local.get $pc i32.load offset=1 i32.ne br_if $miss
             local.get $entries local.get $way i32.const 1 i32.add array.get $EntriesArray local.tee $v
             ref.test (ref i31) if local.get $v ref.cast (ref i31) i31.get_u i32.const 4 i32.eq br_if $miss end local.get $v return)
           struct.get $Property $value local.tee $v ref.test (ref $AccessorMethod) br_if $miss local.get $v return
         end ref.null any");
    crate::ecmascript::raw(module, "fs_tier0_leaf_read",
        &[("$record", T::I32), ("$first", T::I32), ("$argc", T::I32)], Some(T::Anyref),
        &[("$kind", T::I32), ("$arg", T::Anyref), ("$v", T::Anyref), ("$index", T::I32), ("$o", T::r#ref("$Object")), ("$a", T::r#ref("$Array"))],
        &format!("block $miss
           local.get $record i32.load8_u offset=36 local.tee $kind i32.const {param} i32.ne
           if local.get $record i32.load8_u offset=45 local.set $kind end
           local.get $kind i32.const {param} i32.eq
           local.get $kind i32.const {element} i32.eq i32.or if
             local.get $kind i32.const {param} i32.eq
             if (result i32) local.get $record i32.load16_u offset=37 else local.get $record i32.load16_u offset=46 end local.tee $index
             local.get $argc i32.lt_u local.get $index local.get $record i32.load offset=4 i32.lt_u i32.and
             if local.get $first local.get $index i32.add table.get $fs_tier0_registers local.set $arg end
             local.get $kind i32.const {param} i32.eq if local.get $arg local.get $record i32.load8_u offset=40 call $fs_materialize_descriptor return end
           end
           local.get $record i32.const 36 i32.add call $fs_tier0_peek_binding br_on_null $miss local.set $v
           local.get $kind i32.const {binding} i32.eq if local.get $v return end
           local.get $kind i32.const {desc} i32.eq if local.get $v local.get $record i32.load8_u offset=46 call $fs_materialize_descriptor return end
           local.get $kind i32.const {create} i32.eq if
             local.get $record i32.load8_u offset=48 i32.const {read} i32.eq
             if i32.const 48 local.set $index
             else local.get $record i32.load8_u offset=48 i32.const {get} i32.eq
               if
                 (block $holder (result (ref $Object)) local.get $v br_on_cast $holder anyref (ref $Object) drop br $miss)
                 local.tee $o struct.get $Object $value ref.is_null i32.eqz br_if $miss
                 local.get $o struct.get $Object $shape br_on_null $miss struct.get $PropertyShape $id i32.const 1 i32.add
                 local.get $record i32.load offset=77 i32.ne br_if $miss
                 local.get $o struct.get $Object $values local.get $record i32.load offset=81 array.get $PropertyValuesArray local.set $v
                 i32.const {holder_arg} local.set $index
               else local.get $v call $fs_peek_create_method local.set $v i32.const 53 local.set $index end end
             local.get $v call $fs_is_create_callee i32.eqz if
               local.get $v ref.test (ref $Function) if local.get $record i32.const {read} i32.store8 offset=36 end br $miss end
             local.get $record local.get $index i32.add call $fs_tier0_peek_binding br_on_null $miss local.set $v
             local.get $v ref.test (ref $Object) i32.eqz if local.get $v call $is_null i32.eqz br_if $miss end
             local.get $v ref.null any call $fs_new_object return end
           local.get $kind i32.const {element} i32.ne br_if $miss
           (block $array (result (ref $Array)) local.get $v br_on_cast $array anyref (ref $Array) drop br $miss)
           local.tee $a struct.get $Array $numbers ref.is_null i32.eqz br_if $miss
           local.get $arg call $fs_is_small_integer i32.eqz br_if $miss
           local.get $arg call $fs_small_integer_value local.tee $index local.get $a struct.get $Array $length i32.ge_u br_if $miss
           local.get $a struct.get $Array $array local.get $index array.get $AnyrefArray local.tee $v {hole} br_if $miss
           local.get $v return
         end ref.null any", param=Op::LeafParameterDescriptor.primary(), binding=Op::Return.primary(), desc=Op::DescriptorLiteral.primary(),
            element=Op::GetRegisterKey.primary(), create=Op::Store.primary(), read=Op::ReadCached.primary(), get=Op::Get.primary(), holder_arg=36+12+5+crate::lookups::SITE_BYTES+3, hole=crate::linear_buffers::BOXED_HOLE_TEST));
}
