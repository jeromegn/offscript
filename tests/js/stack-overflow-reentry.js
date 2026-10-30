// Recursion that goes through the runtime: getters, setters, conversions,
// Proxy traps, built-ins that call back, and JSON. Each re-enters user code
// from runtime frames, which use more stack per level than plain calls, and
// must still throw a catchable RangeError before the Wasm stack runs out.
function check(condition, label) {
  if (!condition) throw new Error(label);
}

function overflow(label, run) {
  var error;
  try {
    run();
  } catch (e) {
    error = e;
  }
  check(error instanceof RangeError, label + ': expected a RangeError, got ' + error);
}

overflow('getter', function () { var o = { get x() { return this.x; } }; o.x; });
overflow('setter', function () { var o = { set x(v) { this.x = v; } }; o.x = 1; });
overflow('defined accessor', function () {
  var o = {};
  Object.defineProperty(o, 'x', { get() { return o.x; } });
  o.x;
});
overflow('toString', function () { var o = { toString() { return '' + o; } }; '' + o; });
overflow('valueOf', function () { var o = { valueOf() { return +o; } }; +o; });
overflow('Symbol.toPrimitive', function () {
  var o = { [Symbol.toPrimitive]() { return +o; } };
  +o;
});
overflow('template literal', function () { var o = { toString() { return `${o}`; } }; `${o}`; });
overflow('relational operator', function () { var o = { valueOf() { return o < 1; } }; o < 1; });
overflow('Symbol.hasInstance', function () {
  var C = { [Symbol.hasInstance](v) { return v instanceof C; } };
  ({}) instanceof C;
});
overflow('iterator', function () {
  var it = { [Symbol.iterator]() { for (var x of it); } };
  for (var x of it);
});
overflow('spread', function () {
  var it = { [Symbol.iterator]() { return [...it][Symbol.iterator](); } };
  [...it];
});

// Proxy traps.
overflow('Proxy get', function () {
  var p = new Proxy({}, { get(t, k, r) { return r[k]; } });
  p.x;
});
overflow('Proxy set', function () {
  var p = new Proxy({}, { set(t, k, v, r) { r[k] = v; return true; } });
  p.x = 1;
});
overflow('Proxy has', function () {
  var p = new Proxy({}, { has(t, k) { return k in p; } });
  'x' in p;
});
overflow('Proxy deleteProperty', function () {
  var p = new Proxy({}, { deleteProperty(t, k) { return delete p[k]; } });
  delete p.x;
});
overflow('Proxy ownKeys', function () {
  var p = new Proxy({}, { ownKeys() { return Reflect.ownKeys(p); } });
  Object.keys(p);
});
overflow('Proxy apply', function () {
  var p = new Proxy(function () {}, { apply() { return p(); } });
  p();
});
overflow('Proxy construct', function () {
  var p = new Proxy(function () {}, { construct() { return new p(); } });
  new p();
});

// Built-ins that call user code.
overflow('Array.prototype.sort comparator', function () {
  function f() { [2, 1].sort(function () { f(); return 0; }); }
  f();
});
overflow('Array.prototype.map', function () { function f() { [1].map(f); } f(); });
overflow('Array.prototype.forEach', function () { function f() { [1].forEach(f); } f(); });
overflow('Array.prototype.reduce', function () { function f() { [1, 2].reduce(f); } f(); });
overflow('Array.from', function () { function f() { Array.from([1], f); } f(); });
overflow('TypedArray sort', function () {
  function f() { new Uint8Array([2, 1]).sort(function () { f(); return 0; }); }
  f();
});
overflow('Map.prototype.forEach', function () {
  function f() { new Map([[1, 1]]).forEach(f); }
  f();
});
overflow('String.prototype.replace', function () {
  function f() { 'a'.replace('a', f); }
  f();
});
overflow('String.prototype.replace with a RegExp', function () {
  function f() { 'a'.replace(/a/, f); }
  f();
});

// JSON: a replacer or toJSON that serializes again, and objects nested deeper
// than the guard allows.
overflow('toJSON', function () { var o = { toJSON() { return JSON.stringify(o); } }; JSON.stringify(o); });
overflow('JSON.stringify replacer', function () {
  function f(key, value) { JSON.stringify({ a: 1 }, f); return value; }
  JSON.stringify({ a: 1 }, f);
});
overflow('JSON.parse reviver', function () {
  function f(key, value) { JSON.parse('[1]', f); return value; }
  JSON.parse('[1]', f);
});
function nested(depth, wrap) {
  var value = 1;
  for (var i = 0; i < depth; i++) value = wrap(value);
  return value;
}
overflow('JSON.stringify of deep arrays', function () {
  JSON.stringify(nested(5000, function (v) { return [v]; }));
});
overflow('JSON.stringify of deep objects', function () {
  JSON.stringify(nested(5000, function (v) { return { a: v }; }));
});
overflow('JSON.stringify of deep objects with indentation', function () {
  JSON.stringify(nested(5000, function (v) { return { a: v }; }), null, 2);
});
overflow('JSON.parse of deep arrays', function () {
  JSON.parse('['.repeat(5000) + ']'.repeat(5000));
});
overflow('JSON.parse of deep objects', function () {
  JSON.parse('{"a":'.repeat(5000) + '1' + '}'.repeat(5000));
});
check(JSON.stringify(nested(100, function (v) { return [v]; })).length === 201, 'moderately deep JSON is fine');

// Functions bound again and again.
overflow('bound function chain', function () {
  var f = function () {};
  for (var i = 0; i < 5000; i++) f = f.bind(null);
  f();
});
overflow('bound constructor chain', function () {
  var f = function () {};
  for (var i = 0; i < 5000; i++) f = f.bind(null);
  new f();
});

print('stack overflow reentry ok');
