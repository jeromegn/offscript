// Function.prototype.toString returns the exact source text of source-defined
// functions and a NativeFunction string for everything else.
function eq(actual, expected, label) {
  if (actual !== expected) {
    throw new Error(label + ': expected ' + JSON.stringify(expected) + ' but got ' + JSON.stringify(actual));
  }
}
function native(text, label) {
  if (!/^function (get |set )?[A-Za-z_$][A-Za-z0-9_$]*\(\) \{ \[native code\] \}$|^function (get |set )?\[[^\]]+\]\(\) \{ \[native code\] \}$|^function \(\) \{ \[native code\] \}$/.test(text)) {
    throw new Error(label + ': not a NativeFunction string: ' + JSON.stringify(text));
  }
}

// Declarations and expressions keep comments and whitespace.
function /* a */ declared /* b */ ( /* c */ x /* d */ , y ) /* e */ {
  return x + y; // trailing comment stays inside the braces
}
eq(declared.toString(), 'function /* a */ declared /* b */ ( /* c */ x /* d */ , y ) /* e */ {\n  return x + y; // trailing comment stays inside the braces\n}', 'declaration');
eq(String(function(){}), 'function(){}', 'anonymous expression');
var named = function inner( a ) { return a; };
eq(named.toString(), 'function inner( a ) { return a; }', 'named expression');
eq((function () {}).toString(), 'function () {}', 'parenthesized expression');

// Arrow functions: parameters, expression and block bodies.
var arrow1 = x => x * 2;
var arrow2 = (x, y) => { return x + y; };
var arrow3 = ( ) => ( 1 );
var arrow4 = async x => x;
var arrow5 = async (x, y) => { await x; };
eq(arrow1.toString(), 'x => x * 2', 'arrow, one parameter');
eq(arrow2.toString(), '(x, y) => { return x + y; }', 'arrow, block body');
eq(arrow3.toString(), '( ) => ( 1 )', 'arrow, parenthesized body');
eq(arrow4.toString(), 'async x => x', 'async arrow, one parameter');
eq(arrow5.toString(), 'async (x, y) => { await x; }', 'async arrow');
eq([1].map(v => v + 1).length, 1, 'arrow as an argument still runs');
eq((a => a).toString(), 'a => a', 'arrow as a parenthesized expression');

// Generators and async functions of every flavor.
function* gen1() { yield 1; }
var gen2 = function* named() { yield 2; };
async function asyncDecl() { return 1; }
var asyncExpr = async function () { return 2; };
async function* asyncGen1() { yield 3; }
var asyncGen2 = async function* ( ) { };
eq(gen1.toString(), 'function* gen1() { yield 1; }', 'generator declaration');
eq(gen2.toString(), 'function* named() { yield 2; }', 'generator expression');
eq(asyncDecl.toString(), 'async function asyncDecl() { return 1; }', 'async declaration');
eq(asyncExpr.toString(), 'async function () { return 2; }', 'async expression');
eq(asyncGen1.toString(), 'async function* asyncGen1() { yield 3; }', 'async generator declaration');
eq(asyncGen2.toString(), 'async function* ( ) { }', 'async generator expression');

// Object literal methods, accessors, and computed names.
var key = 'computed';
var object = {
  method( a ) { return a; },
  get /* g */ value() { return 1; },
  set value(v) {},
  *generator() {},
  async asyncMethod() {},
  async *asyncGenerator() {},
  [ key + 'Name' ]( ) { },
  'quoted name'() {},
  42() {},
  property: function () {},
};
eq(object.method.toString(), 'method( a ) { return a; }', 'object method');
var accessors = Object.getOwnPropertyDescriptor(object, 'value');
eq(accessors.get.toString(), 'get /* g */ value() { return 1; }', 'object getter');
eq(accessors.set.toString(), 'set value(v) {}', 'object setter');
eq(object.generator.toString(), '*generator() {}', 'object generator method');
eq(object.asyncMethod.toString(), 'async asyncMethod() {}', 'object async method');
eq(object.asyncGenerator.toString(), 'async *asyncGenerator() {}', 'object async generator method');
eq(object.computedName.toString(), "[ key + 'Name' ]( ) { }", 'computed method name');
eq(object['quoted name'].toString(), "'quoted name'() {}", 'string-named method');
eq(object[42].toString(), '42() {}', 'number-named method');
eq(object.property.toString(), 'function () {}', 'function-valued property');

// Classes print as the whole class; methods print without `static`.
class Explicit {
  constructor( x ) { this.x = x; }
  method() {}
  static staticMethod() {}
  static async *staticAsyncGenerator() {}
  get accessor() { return 1; }
  static set accessor(v) {}
  #privateMethod() {}
  static #staticPrivate() {}
  getPrivates() { return [this.#privateMethod, Explicit.#staticPrivate]; }
  [ 'comp' + 'uted' ]() {}
  field = () => 1;
  static { }
}
var explicitText = 'class Explicit {\n  constructor( x ) { this.x = x; }\n  method() {}\n  static staticMethod() {}\n  static async *staticAsyncGenerator() {}\n  get accessor() { return 1; }\n  static set accessor(v) {}\n  #privateMethod() {}\n  static #staticPrivate() {}\n  getPrivates() { return [this.#privateMethod, Explicit.#staticPrivate]; }\n  [ \'comp\' + \'uted\' ]() {}\n  field = () => 1;\n  static { }\n}';
eq(Explicit.toString(), explicitText, 'class with explicit constructor');
eq(Explicit.prototype.method.toString(), 'method() {}', 'class method');
eq(Explicit.staticMethod.toString(), 'staticMethod() {}', 'static method omits static');
eq(Explicit.staticAsyncGenerator.toString(), 'async *staticAsyncGenerator() {}', 'static async generator method');
eq(Object.getOwnPropertyDescriptor(Explicit.prototype, 'accessor').get.toString(), 'get accessor() { return 1; }', 'class getter');
eq(Object.getOwnPropertyDescriptor(Explicit, 'accessor').set.toString(), 'set accessor(v) {}', 'static setter');
var privates = new Explicit(1).getPrivates();
eq(privates[0].toString(), '#privateMethod() {}', 'private method');
eq(privates[1].toString(), '#staticPrivate() {}', 'static private method');
eq(Explicit.prototype.computed.toString(), "[ 'comp' + 'uted' ]() {}", 'computed class method');
eq(new Explicit(1).field.toString(), '() => 1', 'class field initializer arrow');

class Implicit {}
class Derived extends /* heritage */ Implicit { }
var ClassExpression = class /* e */ Named { };
var AnonymousClass = class {};
eq(Implicit.toString(), 'class Implicit {}', 'class with implicit constructor');
eq(Derived.toString(), 'class Derived extends /* heritage */ Implicit { }', 'derived class');
eq(ClassExpression.toString(), 'class /* e */ Named { }', 'class expression');
eq(AnonymousClass.toString(), 'class {}', 'anonymous class expression');
eq(Object.getPrototypeOf(Derived), Implicit, 'classes still inherit');

// Nested functions each report their own range, whatever the nesting.
function outer() {
  function middle() {
    return function innermost() { return () => 1; };
  }
  return middle;
}
eq(outer.toString(), 'function outer() {\n  function middle() {\n    return function innermost() { return () => 1; };\n  }\n  return middle;\n}', 'outer');
eq(outer().toString(), 'function middle() {\n    return function innermost() { return () => 1; };\n  }', 'middle');
eq(outer()().toString(), 'function innermost() { return () => 1; }', 'innermost');
eq(outer()()().toString(), '() => 1', 'innermost arrow');

// Characters outside the BMP take two UTF-16 units and one column.
var astral = '😀', cjk = '字';
function afterAstral(/* 😀 */ a) { return '😀' + a + '字'; }
eq(afterAstral.toString(), "function afterAstral(/* 😀 */ a) { return '😀' + a + '字'; }", 'text after non-BMP characters');
var sameLine = function(){}; var second = function ( ){ return '😀'; };
eq(second.toString(), "function ( ){ return '😀'; }", 'second function on a line');

// Many functions on one line, as minified code has.
var minified = [function(a){return a},function(b){return b+1},(c)=>c*2,class{},{m(){}}.m];
eq(minified.map(String).join('|'), 'function(a){return a}|function(b){return b+1}|(c)=>c*2|class{}|m(){}', 'one-line code');

// Built-ins print a NativeFunction string with their own name.
eq(Math.max.toString(), 'function max() { [native code] }', 'built-in method');
eq(String(Object.getOwnPropertyDescriptor(Map.prototype, 'size').get), 'function get size() { [native code] }', 'built-in getter');
eq(Array.prototype[Symbol.iterator].toString(), 'function values() { [native code] }', 'built-in iterator method');
eq(Function.prototype.toString.toString(), 'function toString() { [native code] }', 'Function.prototype.toString');
native(Function.prototype.toString.call(Function.prototype), 'Function.prototype');
native(Object.toString(), 'Object constructor');
native(Symbol.prototype[Symbol.toPrimitive].toString(), 'symbol-named built-in');
eq(typeof /\[native code\]/.exec(parseInt.toString()), 'object', 'feature detection finds [native code]');

// Bound functions have no name the grammar allows, so they print without one.
native(declared.bind(null).toString(), 'bound function');
native(Math.max.bind(null).toString(), 'bound built-in');
eq(declared.bind(null).toString().indexOf('return x + y'), -1, 'a bound function does not print its target');

// Callable proxies print as native; non-callable objects and proxies throw.
native(new Proxy(declared, {}).toString(), 'callable proxy');
var toString = Function.prototype.toString;
function throwsTypeError(callback, label) {
  var threw = false;
  try { callback(); } catch (e) { threw = e instanceof TypeError; }
  if (!threw) throw new Error(label + ': expected a TypeError');
}
throwsTypeError(function () { toString.call({}); }, 'plain object');
throwsTypeError(function () { toString.call(undefined); }, 'undefined');
throwsTypeError(function () { toString.call(new Proxy({}, {})); }, 'non-callable proxy');
throwsTypeError(function () { toString.call(class {}.prototype); }, 'class prototype');

// Dependency injection reads parameter names from the text.
function annotate(fn) {
  return fn.toString().match(/^[^(]*\(\s*([^)]*)\)/)[1].split(',').map(function (s) { return s.trim(); });
}
eq(annotate(function ($scope, $http) {}).join(), '$scope,$http', 'parameter list from source');

// A function's text stays the same after properties are added to it.
declared.extra = 1;
eq(declared.toString().slice(0, 21), 'function /* a */ decl', 'unchanged by own properties');

// A function with source text keeps its arity in the descriptor that locates
// the text; length must not change.
function twoArgs(a, b) {}
function withDefault(a, b = 1, c) {}
function withRest(a, ...rest) {}
function withPattern({ a }, [b], c) {}
eq(twoArgs.length, 2, 'declaration length');
eq(withDefault.length, 1, 'length stops at the first default');
eq(withRest.length, 1, 'length excludes rest');
eq(withPattern.length, 3, 'destructuring parameters count');
eq(((a, b, c) => 0).length, 3, 'arrow length');
eq((async (a) => 0).length, 1, 'async arrow length');
eq((function* (a, b) {}).length, 2, 'generator length');
eq(Explicit.length, 1, 'class length is its constructor parameter count');
eq(Implicit.length, 0, 'implicit constructor length');
eq(object.method.length, 1, 'method length');
eq(Object.getOwnPropertyDescriptor(object, 'value').set.length, 1, 'setter length');
var lengthDescriptor = Object.getOwnPropertyDescriptor(twoArgs, 'length');
eq(lengthDescriptor.value + ',' + lengthDescriptor.writable + ',' + lengthDescriptor.enumerable + ',' + lengthDescriptor.configurable,
   '2,false,false,true', 'length descriptor');
eq(twoArgs.bind(null, 1).length, 1, 'bound length');
function manyParameters(a0, a1, a2, a3, a4, a5, a6, a7, a8, a9, a10, a11, a12, a13, a14, a15, a16, a17, a18, a19) {}
eq(manyParameters.length, 20, 'twenty parameters');
