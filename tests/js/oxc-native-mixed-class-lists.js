function eq(a, b) { if (a !== b) throw new Error(a + ' !== ' + b); }
var order = '';
function mark(n) { order += n; return n; }
function make(seed) {
  var before = mark('a'), C = class { read() { return seed; } }, after = mark('b'), unset;
  let D = class extends C {}, array = [seed, seed + 1], text = `value:${seed}`;
  const count = array.length, E = class {}, object = { count: count };
  var repeated = 9;
  var F = class {}, repeated;
  eq(repeated, 9);
  eq(unset, undefined);
  eq(before, 'a'); eq(after, 'b'); eq(C.name, 'C'); eq(D.name, 'D'); eq(E.name, 'E');
  eq(new D().read(), seed); eq(array[1], seed + 1); eq(text, 'value:' + seed); eq(object.count, 2);
  return C;
}
var previous;
for (var i = 0; i < 4; i++) { var C = make(i); eq(C === previous, false); previous = C; }
eq(order, 'abababab');
print('oxc mixed class lists ok');
