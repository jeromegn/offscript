// The with statement: object environment records (docs/with-statement.md).
function check(value, label) { if (!value) throw new Error(label); }
function same(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ": " + String(actual) + " !== " + String(expected));
}

// Reads, writes and calls resolve through the object first; unresolved names
// fall through to the enclosing scopes.
var o = { a: 1, b: 2, self: function () { return this; } };
var a = 10, c = 30;
with (o) {
  same(a + b + c, 33, "reads");
  a = 5;
  c = 7;
  same(self(), o, "a call through the object environment has the object as this");
  same((self)(), o, "a parenthesized callee keeps its reference");
  same(typeof a, "number", "typeof a binding of the object");
  same(typeof missing, "undefined", "typeof an unresolvable name");
}
same(o.a, 5, "assignment writes the object's property");
same(a, 10, "the outer binding is shadowed");
same(c, 7, "names the object lacks reach the outer binding");
var detached = o.self;
with (o) { same(detached(), globalThis, "a callee from an outer scope is called with undefined this"); }

// A var declaration is hoisted to the variable environment, but its
// initializer assigns through the object (PutValue(ResolveBinding(x))).
function varDeclaration() {
  var target = { v: 1 };
  with (target) {
    var v = 2;
    var w = 3;
  }
  return [target.v, v, w, "w" in target].join();
}
same(varDeclaration(), "2,,3,false", "var initializers resolve through the object");
// The reference is resolved before the initializer runs: deleting the
// property there recreates it rather than writing the var.
var resolved = { early: 1 };
with (resolved) { var early = delete resolved.early; }
same(resolved.early, true, "the initializer's reference names the object");
same(early, undefined, "the var stays undefined");
// Destructuring: a computed key, then the reference, then the value.
var order = [];
var keyed = new Proxy({}, { has(t, key) { order.push("has " + String(key)); return false; } });
var source = { get p() { order.push("get"); return 1; } };
var sourceKey = { toString() { order.push("key"); return "p"; } };
var destructured;
with (keyed) { var { [sourceKey]: destructured } = source; }
same(order.join(), "has source,has sourceKey,key,has destructured,get", "pattern order");
same(destructured, 1, "pattern value");

// Compound assignment and update read and write one resolved reference.
function compound() {
  var x = 0;
  var scope = { get x() { delete this.x; return 2; } };
  with (scope) { x *= 3; }
  return scope.x + ":" + x;
}
same(compound(), "6:0", "compound assignment writes through the reference it read");
var counter = { n: 1 };
with (counter) { n++; ++n; n += 10; }
same(counter.n, 13, "update expressions");

// Symbol.unscopables blocks a binding.
var x = "outer";
with ({ x: "inner", [Symbol.unscopables]: { x: true } }) { same(x, "outer", "unscopables"); }
var keys = "outer keys";
with ([1, 2, 3]) {
  same(keys, "outer keys", "Array.prototype[Symbol.unscopables] blocks keys");
  same(length, 3, "array length");
}

// delete: an object binding is deleted from the object; declared bindings are not.
var deletable = { d: 1 };
var declared = 1;
with (deletable) {
  same(delete d, true, "delete an object binding");
  same("d" in deletable, false, "the property is gone");
  same(delete declared, false, "a declared global var is not deletable");
  same(delete neverDeclared, true, "an unresolvable reference deletes to true");
}

// Primitives are boxed; null and undefined throw a TypeError.
with ("abc") { same(length + charAt(1), "3b", "a string target"); }
var thrown = false;
try { with (null) {} } catch (error) { thrown = error instanceof TypeError; }
check(thrown, "with (null) throws a TypeError");

// Closures capture the object environment, which stays live.
var fns = [];
for (var i = 0; i < 3; i++) {
  with ({ i: i * 10 }) {
    fns.push(function () { return i; });
    fns.push(() => i);
  }
}
same(fns.map(function (f) { return f(); }).join(), "0,0,10,10,20,20", "closures per environment");
var live = { v: 1 };
var getV;
with (live) { getV = function () { return v; }; }
live.v = 2;
same(getV(), 2, "a closure reads the current property");
delete live.v;
var v = "global v";
same(getV(), "global v", "a deleted property falls through");
with (live) { function declaredInWith() { return typeof v; } }
same(declaredInWith(), "string", "a block function closes over the object environment");

// A function nested in with resolves its own bindings before the object.
var shadowing = { local: "object", param: "object" };
with (shadowing) {
  var nested = function (param) { var local = "own"; return local + "," + param; };
}
same(nested("arg"), "own,arg", "own bindings shadow the object");

// Nested with statements, also across functions.
var outerObject = { p: 1 }, innerObject = { q: 2 };
var p = "gp", q = "gq", r = "gr";
with (outerObject) with (innerObject) { same([p, q, r].join(), "1,2,gr", "nested reads"); p = 3; q = 4; r = 5; }
same([outerObject.p, innerObject.q, p, q, r].join(), "3,4,gp,gq,5", "nested writes");
function across() {
  with (outerObject) { return function () { with (innerObject) { return p + q; } }; }
}
same(across()(), 7, "nested across functions");

// Leaving the body by break, continue or an exception restores the scope.
var visited = [];
outer: for (var k = 0; k < 3; k++) {
  with ({ k: "shadow" + k }) {
    if (k === "shadow1") continue outer;
    visited.push(k);
    if (k === "shadow2") break;
  }
}
same(visited.join() + ":" + k, "shadow0,shadow2:2", "break and continue");
try { with ({ t: 1 }) { throw new Error("boom"); } } catch (error) { same(typeof t, "undefined", "throw"); }
function repeated() {
  var seen = [];
  for (var n = 0; n < 2; n++) {
    try { with ({ m: n }) { seen.push(m); throw 1; } } catch (e) { seen.push(typeof m); }
  }
  return seen.join();
}
same(repeated(), "0,undefined,1,undefined", "exceptions inside a function");

// Names the compiler would otherwise treat specially resolve through the object.
with ({ undefined: 1, NaN: 2, Infinity: 3 }) { same(undefined + NaN + Infinity, 6, "global constants"); }
function withArguments(first) {
  with ({ arguments: "object", first: "object first" }) { return arguments + "," + first; }
}
same(withArguments(1), "object,object first", "arguments");
function mappedArguments(first) { with ({}) { first = 2; return arguments[0]; } }
same(mappedArguments(1), 2, "a mapped parameter written inside with");
var fakeConsole = { console: { log: function (value) { return "fake " + value; } } };
with (fakeConsole) { same(console.log(1), "fake 1", "console.log resolves through the object"); }

// Class code inside with: methods, instance and static field initializers.
var classScope = { cv: 42 };
var C;
with (classScope) { C = class { f = cv; static s = cv + 1; m() { return cv; } }; }
var instance = new C();
same(instance.f + "," + C.s + "," + instance.m(), "42,43,42", "class elements");

// Strict functions created inside with still resolve through it.
var strictScope = { s: 1 };
with (strictScope) {
  var strictFunction = function () { "use strict"; s = 2; return s; };
}
same(strictFunction(), 2, "a strict function writes the object's property");
delete strictScope.s;
thrown = false;
try { strictFunction(); } catch (error) { thrown = error instanceof ReferenceError; }
check(thrown, "a strict assignment to an unresolvable name throws");

// Tagged templates call with the object as this.
var tagScope = { tag: function () { return this; } };
with (tagScope) { same(tag`x`, tagScope, "a tagged template's this"); }

print("with ok");
