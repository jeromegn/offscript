function eq(actual, expected) { if (actual !== expected) throw new Error(actual + ' != ' + expected); }
function typeError(body) {
    var caught = false;
    try { body(); } catch (error) { caught = error.name === 'TypeError'; }
    eq(caught, true);
}
var trace = '';
function shared(value) { trace += this.id; return value; }
var a = { id: 'A', method: shared }, b = { id: 'B', method: shared };
function argument() { trace += 'X'; var ignored = b.method; return 7; }
eq(a.method(argument()), 7); eq(trace, 'XA');
trace = '';
Object.defineProperty(a, 'getter', { get: function () { trace += 'G'; return shared; } });
eq(a.getter(argument()), 7); eq(trace, 'GXA');
trace = '';
function base() { trace += 'R'; return a; }
function key() { trace += 'K'; return 'getter'; }
eq(base()[key()](argument()), 7); eq(trace, 'RKGXA');
trace = ''; eq((a.getter)(argument()), 7); eq(trace, 'GXA');
var old = function () { return 1; }, fresh = function () { return 2; };
var target = old;
function replace() { target = fresh; return 0; }
eq(target(replace()), 1); eq(target(), 2);
var effects = 0;
function effect() { effects++; return 0; }
var invalid = { method: 1 };
typeError(function () { invalid.method(effect()); }); eq(effects, 1);
typeError(function () { null.method(effect()); }); eq(effects, 1);
trace = '';
function nullKey() { trace += 'K'; return 'method'; }
typeError(function () { null[nullKey()](effect()); }); eq(trace, 'K'); eq(effects, 1);
var throwing = {};
Object.defineProperty(throwing, 'method', { get: function () { throw new TypeError('getter'); } });
typeError(function () { throwing.method(effect()); }); eq(effects, 1);

// Resolve a constructor first, but read its prototype after arguments finish.
var prototype = { tag: 'new' };
function Constructor() { this.body = 1; }
function replacement() { this.body = 2; }
var constructors = { value: Constructor };
function changeConstructor() { constructors.value = replacement; Constructor.prototype = prototype; }
var value = new constructors.value(changeConstructor());
eq(value.body, 1); eq(Object.getPrototypeOf(value), prototype);
// One literal call site must observe shape, value, accessor and prototype changes.
function invoke(object) { return object.method(); }
var proto = { method: function () { return this.id + 10; } };
var hot = Object.create(proto); hot.id = 1; hot.method = function () { return this.id; };
eq(invoke(hot), 1);
hot.method = function () { return this.id + 1; }; eq(invoke(hot), 2);
Object.defineProperty(hot, 'method', {configurable: true, get: function () {
    return function () { return this.id + 2; };
}}); eq(invoke(hot), 3);
delete hot.method; eq(invoke(hot), 11);
proto.method = function () { return this.id + 20; }; eq(invoke(hot), 21);
hot.method = function () { return this.id + 30; }; eq(invoke(hot), 31);
var alternate = { other: 9, method: function () { return this.other; } };
eq(invoke(alternate), 9); eq(invoke(hot), 31);
print('calls ok');
