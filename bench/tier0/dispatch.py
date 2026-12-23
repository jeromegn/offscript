#!/usr/bin/env python3
"""Build hand-assembled interpreter WAT in the real Offscript runtime.

The source command of bench/probes/tier0_probe.rs supplies the skeleton. All extra
state/code is inserted after the shipping passes, only in this experiment.
Fixed 16-byte instructions isolate dispatch/register costs before encoding work.
"""
import argparse
import re
import json
from pathlib import Path

OPS = ['return', 'nop', 'load', 'store', 'constant', 'get', 'set', 'add', 'call',
       'method', 'jump', 'loop', 'move', 'undefined', 'null', 'true', 'false',
       'equal', 'throw', 'scope']

def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('skeleton', type=Path)
    p.add_argument('output', type=Path)
    p.add_argument('--dispatch', choices=['loop', 'tail'], default='loop')
    p.add_argument('--registers', choices=['array', 'table', 'locals'], default='array')
    p.add_argument('--case', choices=['empty', 'nop', 'register', 'read_own', 'write_own',
        'call_direct', 'call_method', 'add_boxed', 'call_frame', 'frame', 'frame_empty'], default='read_own')
    a = p.parse_args()
    text = a.skeleton.read_text()
    names = json.loads(Path(str(a.skeleton) + '.names.json').read_text())
    kx, km = names['x'], names['m']
    # Reserve a private page beyond the module's active static data. Nothing
    # allocates linear-memory scratch after init in the measured workloads.
    base = 32 * 65536
    pc0, site = base, base + 4096
    if a.registers == 'array':
        storage = '(type $t0_regs (array (mut anyref))) (global $t0_regs (mut (ref null $t0_regs)) (ref.null $t0_regs))'
        get = lambda r: f'global.get $t0_regs ref.as_non_null {r} array.get $t0_regs'
        put = lambda r,v: f'global.get $t0_regs ref.as_non_null {r} {v} array.set $t0_regs'
        setup = 'i32.const 8 array.new_default $t0_regs global.set $t0_regs'
        clear = ''
    elif a.registers == 'table':
        storage = '(table $t0_regs 8 anyref)'
        get = lambda r: f'{r} table.get $t0_regs'
        put = lambda r,v: f'{r} {v} table.set $t0_regs'
        setup = ''
        clear = ''
    else:
        # Small frames: indexed access is a switch over eight reference locals.
        # Unlike global registers these survive reentrant calls independently.
        storage, setup, clear = '', '', ''
        get = lambda r: f'{r} call $t0_local_get' # replaced per handler below
        put = lambda r,v: f'{r} {v} call $t0_local_put'
    # Every bytecode instruction: opcode,u8 operand,u8 operand,pad; u32 name,
    # u32 site; u32 jump target/constant. Handler immediates are loaded, not baked.
    code = []
    def emit(op, r=0, s=0, name=0, cell=0, imm=0):
        code.append(bytes([OPS.index(op), r, s, 0]) + name.to_bytes(4,'little') + cell.to_bytes(4,'little') + imm.to_bytes(4,'little'))
    if a.case == 'nop':
        for _ in range(8): emit('nop')
    elif a.case == 'register':
        emit('load',2); emit('store',3)
    elif a.case == 'read_own':
        emit('get',0,name=kx,cell=site); emit('store',2)
    elif a.case == 'write_own':
        emit('load',2); emit('set',0,name=kx,cell=site)
    elif a.case == 'call_direct':
        emit('load',2); emit('call',1,7); emit('store',2)
    elif a.case == 'call_method':
        emit('method',0,name=km,cell=site); emit('store',3)
        emit('load',2); emit('call',3,0); emit('store',2)
    elif a.case == 'add_boxed':
        emit('get',4,name=kx,cell=site); emit('add',5); emit('store',2)
    elif a.case == 'call_frame':
        emit('load',2); emit('call',6,0); emit('store',2)
    emit('loop',imm=pc0)
    emit('load',2); emit('return')
    data = ''.join('\\%02x' % b for b in b''.join(code))
    rd = lambda off: f'local.get $pc i32.load8_u offset={off}'
    r, s = rd(1), rd(2)
    imm = lambda off: f'local.get $pc i32.load offset={off}'
    bodies = [
        'local.get $acc return', '', get(r)+' local.set $acc', put(r,'local.get $acc'),
        'global.get $t0_one local.set $acc',
        f'{get(r)} {imm(4)} {imm(8)} call $fs_read_named_property_at local.set $acc',
        f'{get(r)} {imm(4)} local.get $acc {imm(8)} call $set_property_value_at',
        f'local.get $acc {get(r)} call $add local.set $acc',
        f'{get(r)} {get(s)} local.get $acc call $fs_call_scalar1 local.set $acc',
        f'{get(r)} {imm(4)} {imm(8)} call $fs_read_method_at local.set $acc',
        f'{imm(12)} local.set $pc',
        f'local.get $left i32.const 1 i32.sub local.tee $left i32.const 0 i32.gt_s if {imm(12)} local.set $pc else local.get $pc i32.const 16 i32.add local.set $pc end',
        put(r,get(s)), 'ref.null any local.set $acc', 'i32.const 2 ref.i31 local.set $acc',
        'i32.const 1 ref.i31 local.set $acc', 'i32.const 0 ref.i31 local.set $acc',
        f'local.get $acc {get(r)} call $strict_equal local.set $acc',
        'local.get $acc throw $JSException',
        f'global.get $t0_scope ref.as_non_null {imm(4)} call $get_variable local.set $acc',
    ]
    common = '(param $pc i32) (param $left i32) (param $acc anyref)'
    if a.registers == 'locals':
        # The small-local frame experiment is deliberately limited to the
        # benchmark's 8 registers; dynamic reads/writes use br_table trees.
        # Tail handlers pass these references explicitly (also measures ABI cost).
        params = ''.join(f'(param $r{i} anyref)' for i in range(8))
        common += params
        def read_local(index):
            body = index + ' br_table ' + ' '.join(f'$read{i}' for i in range(8)) + ' $read_bad'
            for i in range(8):
                body = f'(block $read{i} {body}) local.get $r{i} br $read_done'
            return f'(block $read_done (result anyref) (block $read_bad {body}) unreachable)'
        for i,b in enumerate(bodies):
            b = b.replace(get(r),read_local(r)).replace(get(s),read_local(s))
            if 'call $t0_local_put' in b:
                # value is computed once; switch writes exactly one register.
                if i == 3: value = 'local.get $acc'
                elif i == 12: value = read_local(s)
                else: raise AssertionError(i)
                dispatch_store = r + ' br_table ' + ' '.join(f'$write{j}' for j in range(8)) + ' $write_bad'
                for j in range(8):
                    dispatch_store = f'(block $write{j} {dispatch_store}) local.get $tmp local.set $r{j} br $write_done'
                b = value + f' local.set $tmp (block $write_done (block $write_bad {dispatch_store}) unreachable)'

            bodies[i] = b
    extras = ''
    if a.registers == 'locals':
        extra_args = ''.join(f'local.get $r{i} ' for i in range(8))
        local_init = ''.join(f'global.get $t0_init{i} ' for i in range(8))
        extras = '(local $tmp anyref)'
    else: extra_args = local_init = ''
    nextpc = 'local.get $pc i32.const 16 i32.add local.set $pc'
    for i in range(len(bodies)):
        if i not in (0,10,11,18): bodies[i] += ' ' + nextpc
    dispatch = f'{imm(0)}' # opcode must be byte load below
    dispatch = 'local.get $pc i32.load8_u'
    if a.dispatch == 'loop':
        tail = 'br $dispatch'
        body = f'{dispatch} br_table ' + ' '.join(f'$op{i}' for i in range(len(OPS))) + ' $invalid'
        # Unwrap nested blocks in opcode order.
        for i,b in enumerate(bodies): body = f'(block $op{i} {body}) {b} {tail}'
        interpreter = f'(func $t0_interp {common} (result anyref) {extras} (block $invalid (loop $dispatch {body})) unreachable)'
    else:
        signature = '(type $t0_handler (func '+ common + ' (result anyref)))'
        table = '(table $t0_handlers '+str(len(OPS))+' funcref) (elem (table $t0_handlers) (i32.const 0) func '+ ' '.join('$t0_op'+str(i) for i in range(len(OPS))) + ')'
        tail = f'local.get $pc local.get $left local.get $acc {extra_args} {dispatch} return_call_indirect $t0_handlers (type $t0_handler)'
        funcs = '\n'.join(f'(func $t0_op{i} (type $t0_handler) {common} (result anyref) {extras} {b} {tail})' for i,b in enumerate(bodies))
        interpreter = signature + table + funcs + f'(func $t0_interp {common} (result anyref) {tail})'
    initial = '(global $t0_scope (mut (ref null $Scope)) (ref.null $Scope)) (global $t0_one (mut anyref) (ref.null any))'
    initial += ''.join(f'(global $t0_init{i} (mut anyref) (ref.null any))' for i in range(8))
    # Replace fixture run's scalar body: normal compiled code calls it using
    # the existing Function/scalar ABI, captures all references for the probe.
    start = text.index('    (func $fs_scalar_body_run-1\n')
    end = text.index('\n    (func ', start+20)
    signature = text[start:text.index('      (local ',start)]
    values = ['local.get $fs_scalar_arg0', 'local.get $fs_scalar_arg1',
              'f64.const 0 call $fs_box_number', 'ref.null any',
              'local.get $fs_scalar_arg3', 'f64.const 1 call $fs_box_number',
              'local.get $fs_scalar_arg1', 'ref.null any']
    init = f'i32.const {pc0} i32.const 0 i32.const {len(code) * 16} memory.init $t0_code local.get $parentScope global.set $t0_scope ' + setup
    for i,v in enumerate(values):
        init += f' {v} global.set $t0_init{i} '
        if a.registers != 'locals': init += put(f'i32.const {i}',f'global.get $t0_init{i}')
    replacement = signature + init + f' f64.const 1 call $fs_box_number global.set $t0_one i32.const {pc0} i32.const 10 global.get $t0_init2 {local_init} call $t0_interp drop local.get $fs_scalar_arg2)\n'
    text = text[:start] + replacement + text[end:]
    run = f'''(func (export "tier0.run") (param $n i32) (result f64)
      (local $result anyref)
      local.get $n i32.eqz if f64.const 0 return end
      i32.const {pc0} local.get $n global.get $t0_init2 {local_init} call $t0_interp
      call $ToNumber ref.cast (ref $Number) struct.get $Number $value)'''
    if a.case in ('frame', 'frame_empty'):
        frame_setup = ''
        frame_clear = ''
        if a.case == 'frame' and a.registers != 'locals':
            frame_setup = ' '.join(put(f'i32.const {i}',f'global.get $t0_init{i}') for i in range(8))
            frame_clear = ' '.join(put(f'i32.const {i}','ref.null any') for i in range(8))
        # Same callee, code, frame size, and count in each pair. Clearing the
        # vacated window bounds retention. No heap allocation occurs per call.
        run = f'''(func $t0_frame (result anyref) (local $result anyref)
          {frame_setup}
          i32.const {pc0} i32.const 1 global.get $t0_init2 {local_init} call $t0_interp local.set $result
          {frame_clear} local.get $result)
          (func (export "tier0.run") (param $n i32) (result f64)
          local.get $n i32.eqz if f64.const 0 return end
          (loop $calls call $t0_frame drop local.get $n i32.const 1 i32.sub local.tee $n br_if $calls)
          f64.const 0)'''
    # Active data page is ensured by raising the defined memory minimum.
    text = re.sub(r'\(memory (\$[\w-]+ )?(\d+)\s*\)', lambda m: '(memory '+(m[1] or '')+str(max(int(m[2]),34))+')',text,count=1)
    text = text.rstrip()[:-1] + '\n' + storage + initial + interpreter + run + f'\n(data $t0_code "{data}")\n)'
    a.output.write_text(text)

if __name__ == '__main__': main()
