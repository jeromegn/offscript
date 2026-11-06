// Nested method objects borrow the same owner facts, including class children.
function eq(a, b) { if (a !== b) throw new Error(String(a) + ' !== ' + String(b)); }
function make(seed) {
  var parent = { value: seed };
  return {
    outer() { return seed; },
    nested: {
      __proto__: parent,
      get value() { return super.value + 1; },
      ['m' + seed]() { return this.value; },
      deeper: {
        C: class { read() { return seed; } },
        f: function () { return seed + 2; },
        method() { return this.f(); }
      }
    }
  };
}
var saved;
for (var i = 0; i < 5; ++i) {
  var result = make(i);
  eq(result.outer(), i);
  eq(result.nested['m' + i](), i + 1);
  eq(new result.nested.deeper.C().read(), i);
  eq(result.nested.deeper.C.name, 'C');
  eq(result.nested.deeper.f.name, 'f');
  eq(result.nested.deeper.method(), i + 2);
  eq(Object.keys(result.nested).join(','), 'value,m' + i + ',deeper');
  if (i === 0) saved = result;
}
eq(saved.nested.deeper.method(), 2);
print('oxc nested object islands ok');
