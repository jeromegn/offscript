var evalBgIndirect = globalThis.eval;
if (typeof evalBgIndirect === 'function') {
  evalBgIndirect('let captured = 4; function evalBgFactory(x) { return function evalBgChild(y) { captured += y; return x + captured; }; } var evalBgSaved = evalBgFactory(10);');
  if (evalBgSaved(1) !== 15 || evalBgSaved(1) !== 16) throw new Error('eval background capture');
  if (evalBgFactory(2)(0) !== 8) throw new Error('eval background factory');
}
print('eval background before');
