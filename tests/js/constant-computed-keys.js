// A constant string key lowers like a named property. Every form must keep
// the computed form's evaluation order, receivers, errors and key identity.
var checks = 0;
function same(actual, expected, label) {
  checks++;
  if (!Object.is(actual, expected)) throw new Error(label + ': ' + String(actual) + ' !== ' + String(expected));
}
function throws(type, work, label) {
  checks++;
  try { work(); } catch (e) { if (e instanceof type) return; throw new Error(label + ': wrong error ' + e); }
  throw new Error(label + ': no error');
}

// Objects of several shapes, inherited and missing names, accessors.
function isRef(value) { return !!(value && value["__v_isRef"] === true); }
function reads() {
  var proto = { get who() { return this; }, "a-b": 1 }, child = Object.create(proto);
  child["own key"] = 2;
  same(isRef({ __v_isRef: true }), true, 'own');
  same(isRef({ x: 1, __v_isRef: true }), true, 'second shape');
  same(isRef({}), false, 'missing');
  same(isRef(Object.create({ __v_isRef: true })), true, 'inherited');
  same(isRef(7), false, 'number receiver');
  same(isRef(function () {}), false, 'function receiver');
  same(isRef(null), false, 'null');
  same(child["who"], child, 'getter receiver');
  same(child["a-b"] + child[`own key`] + child[("a-b")], 4, 'spellings');
  same([1, 2, 3]["length"], 3, 'array length');
  same("four"["length"], 4, 'string length');
  same((function () { return arguments["length"]; })(1, 2), 2, 'arguments length');
  same((function () { return arguments["missing"]; })(1, 2), undefined, 'arguments name');
}

// Keys that can select elements, and keys with no ordinary name.
function elements() {
  var array = ['zero', 'one'], bytes = new Uint8Array([5, 6]), text = 'xy', plain = {};
  same(array["0"] + array["1"], 'zeroone', 'array index');
  same(bytes["1"], 6, 'typed index');
  same(text["1"], 'y', 'string index');
  array["1"] = 'uno'; bytes["0"] = 9;
  same(array[1], 'uno', 'array write'); same(bytes[0], 9, 'typed write');
  array["01"] = 'name'; same(array.length, 2, 'not an index'); same(array["01"], 'name', 'leading zero');
  bytes["-0"] = 1; bytes["1.5"] = 1; bytes["NaN"] = 1; bytes["Infinity"] = 1; bytes["-1"] = 1;
  same(Object.keys(bytes).join(), '0,1', 'numeric strings never become typed array names');
  same(bytes["-0"], undefined, 'typed -0'); same(bytes["NaN"], undefined, 'typed NaN');
  array["length"] = 1; same(1 in array, false, 'length write');
  plain[""] = 'empty'; plain["\ud800"] = 'lone'; plain["é中"] = 'wide'; plain["a\0b"] = 'nul';
  same(plain[""] + plain["\ud800"] + plain["é中"] + plain["a\0b"], 'emptylonewidenul', 'odd names');
  same(Object.keys(plain).length, 4, 'odd name count');
}

// Calls, optional chains, deletion, typeof.
function calls() {
  var log = [], object = {
    n: 3, "add-to"(x) { return this.n + x; }, nested: { n: 5, get() { return this["n"]; } }, none: null
  };
  same(object["add-to"](4), 7, 'method receiver');
  same((object["add-to"])(5), 8, 'parenthesized receiver');
  same(object?.["add-to"]?.(1), 4, 'optional receiver');
  same(object["nested"]["get"](), 5, 'nested receiver');
  same(object["none"]?.["x"][log.push('no')], undefined, 'short circuit');
  same(object["absent"]?.(log.push('no')), undefined, 'short-circuited arguments');
  same(object["add-to"]`t`, '3t', 'tag receiver');
  same(typeof object["add-to"] === 'function', true, 'typeof function');
  same(typeof object["absent"] === 'function', false, 'typeof absent');
  same(object["hasOwnProperty"]("n") && !object["hasOwnProperty"]("m"), true, 'own query');
  same(Object["defineProperty"]({}, "k", { value: 6 })["k"], 6, 'Object method');
  same(delete object["n"] && !("n" in object), true, 'delete');
  same(delete object?.["none"] && !("none" in object), true, 'optional delete');
  same(log.length, 0, 'no short-circuited effects');
}

// Writes: order, single evaluation of the object, results, destructuring.
function writes() {
  var log = [], value = 2, target = {
    get "x-y"() { log.push('get'); return value; }, set "x-y"(v) { log.push('set' + v); value = v; }
  };
  function at() { log.push('object'); return target; }
  same(at()["x-y"] = (log.push('rhs'), 4), 4, 'assignment value');
  same(at()["x-y"] += (log.push('rhs'), 3), 7, 'compound value');
  same(at()["x-y"]++, 7, 'postfix'); same(--at()["x-y"], 7, 'prefix');
  at()["x-y"] ||= log.push('no'); at()["x-y"] &&= 9;
  same(log.join(), 'object,rhs,set4,object,get,rhs,set7,object,get,set8,object,get,set7,object,get,object,get,set9', 'order');
  var box = {};
  [box["first"], ...box["rest"]] = [1, 2, 3]; ({ a: box["named"] = 8 } = {});
  for (box["loop"] of [4, 5]); for (box["key"] in { z: 1 });
  same(JSON.stringify(box), '{"first":1,"rest":[2,3],"named":8,"loop":5,"key":"z"}', 'pattern targets');
  box["fn"] = function () {}; same(box["fn"].name, '', 'no inferred name');
  var self = { v: 1 }, held = self; self["v"] = (self = null, 6); same(held.v, 6, 'receiver before right side');
}

// Nullish receivers and TDZ, relative to the other operands.
function errors() {
  var log = [], nothing = null;
  throws(TypeError, function () { nothing["x"]; }, 'null read');
  throws(TypeError, function () { undefined["x"](log.push('argument')); }, 'null call');
  throws(TypeError, function () { nothing["x"] += log.push('compound'); }, 'null compound');
  same(log.length, 0, 'read precedes later operands');
  throws(TypeError, function () { nothing["x"] = log.push('right'); }, 'null write');
  same(log.join(), 'right', 'right side precedes PutValue');
  throws(ReferenceError, function () { late["x"]; let late = {}; }, 'TDZ read');
  throws(ReferenceError, function () { late["x"] = log.push('no'); let late = {}; }, 'TDZ write');
  same(log.length, 1, 'TDZ precedes the right side');
  throws(TypeError, function () { 'use strict'; Object.freeze({ x: 1 })["x"] = 2; }, 'strict frozen');
  throws(TypeError, function () { 'use strict'; delete Object.freeze({ x: 1 })["x"]; }, 'strict delete');
  same((function () { var o = Object.freeze({ x: 1 }); return o["x"] = 2, o["x"]; })(), 1, 'sloppy frozen');
}

function proxies() {
  var log = [], target = { x: 1, f() { return this === proxy; } };
  var proxy = new Proxy(target, {
    get(t, k, r) { log.push('get ' + typeof k + ' ' + k + ' ' + (r === proxy)); return Reflect.get(t, k, r); },
    set(t, k, v, r) { log.push('set ' + k + ' ' + (r === proxy)); t[k] = v; return true; },
    deleteProperty(t, k) { log.push('delete ' + k); return delete t[k]; }
  });
  same(proxy["x"], 1, 'proxy read'); same(proxy["f"](), true, 'proxy call');
  proxy["a-b"] = 2; same(proxy["a-b"]++, 2, 'proxy update'); delete proxy["x"];
  same(proxy["0"], undefined, 'proxy index');
  same(log.join('|'), 'get string x true|get string f true|set a-b true|get string a-b true|set a-b true|delete x|get string 0 true', 'traps');
}

// super keeps the current receiver; `this` is checked before the lookup.
function supers() {
  class Base {
    get "own-er"() { return this; }
    set "sto-re"(v) { this.stored = v; }
    hello() { return 'hello ' + this.name; }
    static make() { return this; }
  }
  class Derived extends Base {
    name = 'd';
    all() {
      super["sto-re"] = 3; super["plain"] = 4; super["plain"] += 'x';
      same(super["own-er"], this, 'super getter receiver');
      same(super["hello"](), 'hello d', 'super call');
      return this.stored + this.plain;
    }
    arrow() { return (() => super["hello"]())(); }
    static make() { return super["make"](); }
  }
  class Early extends Base { constructor() { super["hello"]; super(); } }
  class EarlyWrite extends Base { constructor(log) { super["x"] = log.push('no'); super(); } }
  var log = [];
  same(new Derived().all(), '3undefinedx', 'super references'); same(new Derived().arrow(), 'hello d', 'arrow super');
  same(Derived.make(), Derived, 'static super');
  throws(ReferenceError, function () { new Early(); }, 'super read before this');
  throws(ReferenceError, function () { new EarlyWrite(log); }, 'super write before this');
  same(log.length, 0, 'this check precedes the right side');
  var orphan = { __proto__: null, read() { return super["x"]; } };
  throws(TypeError, function () { orphan.read(); }, 'null super base');
}

// Definitions are not references: these keys stay ordinary computed names.
function definitions() {
  class Odd { ["constructor"]() { return 'method'; } static ["name"] = 'renamed'; }
  same(new Odd()["constructor"](), 'method', 'computed constructor'); same(Odd["name"], 'renamed', 'static name');
  throws(TypeError, function () { class Bad { static ["prototype"]() {} } }, 'computed prototype');
  var literal = { ["__proto__"]: 1 };
  same(Object.keys(literal).join(), '__proto__', 'computed own __proto__');
  var base = { inherited: 2 }, child = {}; child["__proto__"] = base;
  same(child["inherited"], 2, '__proto__ write'); same(child["__proto__"], base, '__proto__ read');
}

function scopes() {
  function throughScope(o) {
    with (o) { return inner["x"] + (inner["x"] = 5) + inner["get"](); }
  }
  same(throughScope({ inner: { x: 1, get() { return this["x"]; } } }), 11, 'with');
  function* suspended(o) { o["x"] = yield o["x"]; o["y"] += yield o["f"](yield 'argument'); return o; }
  var g = suspended({ x: 1, y: 2, f(v) { return this.x + v; } });
  same(g.next().value, 1, 'before write'); same(g.next(10).value, 'argument', 'callee held');
  same(g.next(5).value, 15, 'receiver across yield');
  var done = g.next(3).value; same(done.x + done.y, 15, 'after yield');
}

// The first call of each function below names a key that maps already hold.
// Names this long are not registered when a map first uses them.
var longRead = 'read_'.repeat(20), longWrite = 'write-'.repeat(20), longCall = 'call '.repeat(20);
var early = {}, shared = {};
early[longRead] = 1; early[longWrite] = 2; early[longCall] = function () { return this === early; };
globalThis[longWrite] = 'global';
function lateRead(o) { return o["read_read_read_read_read_read_read_read_read_read_read_read_read_read_read_read_read_read_read_read_"]; }
function lateWrite(o) { return o["write-write-write-write-write-write-write-write-write-write-write-write-write-write-write-write-write-write-write-write-"] += 'w'; }
function lateCall(o) { return o["call call call call call call call call call call call call call call call call call call call call "](); }
function lateNames() {
  same(lateRead(shared), undefined, 'late miss'); same(lateRead(early), 1, 'late read');
  same(lateWrite(early), '2w', 'late write'); same(early[longWrite], '2w', 'written through the held key');
  same(lateCall(early), true, 'late call'); same(lateWrite(globalThis), 'globalw', 'late global');
  shared[longRead] = 3; same(lateRead(shared), 3, 'added after the miss');
  same(Object.keys(early).join(), [longRead, longWrite, longCall].join(), 'no duplicate keys');
}

for (var round = 0; round < 3; round++) {
  if (round) { early[longWrite] = 2; delete shared[longRead]; globalThis[longWrite] = 'global'; }
  reads(); elements(); calls(); writes(); errors(); proxies(); supers(); definitions(); scopes(); lateNames();
}
print('ok ' + checks);
