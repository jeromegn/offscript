function check(ok) { if (!ok) throw new Error('oxc switch'); }
function pick(value) {
  var out = [];
  switch (value) {
    case (out.push('a'), 1): out.push('one');
    default: out.push('default');
    case (out.push('b'), 2): out.push('two'); break;
    case (out.push('c'), 3): out.push('three');
  }
  return out.join(',');
}
function lexical() {
  let x = 5;
  switch (x) { case 5: let x = 7; return () => x; default: return () => 0; }
}
function tdz() {
  let x = 99;
  try { switch (0) { case x: break; case 1: let x = 2; } }
  catch (e) { return e instanceof ReferenceError; }
  return false;
}
function continues() {
  var saved = [];
  for (let i = 0; i < 3; i++) {
    switch (i) {
      case 0: let x = i; saved.push(() => x); continue;
      default: try { continue; } finally { saved.push(() => i); }
    }
  }
  return saved.map(f => f()).join(',');
}
function strict(value) {
  switch (value) { case NaN: return 'nan'; case 1n: return 'big'; case 1: return 'number'; default: return 'other'; }
}
function* suspended(value) {
  switch (value) { case yield 1: return 'first'; default: return 'default'; case yield 2: return 'second'; }
}
for (var i = 0; i < 4; i++) {
  check(pick(1) === 'a,one,default,two' && pick(2) === 'a,b,two');
  check(pick(3) === 'a,b,c,three' && pick(9) === 'a,b,c,default,two');
  check(lexical()() === 7 && tdz() && continues() === '0,1,2');
  check(strict(BigInt(1)) === 'big' && strict(1) === 'number' && strict(NaN) === 'other');
  var g = suspended(7);
  check(g.next().value === 1 && g.next(8).value === 2 && g.next(7).value === 'second');
  var h = suspended(7);
  check(h.next().value === 1 && h.next(7).value === 'first');
}
print('oxc switch ok');
