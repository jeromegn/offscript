// A declared function, generator or async function is named by its binding
// identifier, in every declaration position: top level, block level (sloppy
// Annex B), inside a function, in a switch or labelled statement, and when the
// binding is reached through the global object. A name checked after a harness
// verifyProperty (which restores the property) keeps its name.
function check(value, label) { if (!value) throw new Error(label); }
function f() {}
check(f.name === 'f', 'top-level function: [' + f.name + ']');
check(globalThis.f.name === 'f', 'top-level function through globalThis');
check(this.f.name === 'f', 'top-level function through this');
function forward() {}
check(forward.name === 'forward', 'declared function after a use');
function dup() { return 1; }
function dup() { return 2; }
check(dup.name === 'dup' && dup() === 2, 'redeclared top-level function');
function parseInt() {}
check(parseInt.name === 'parseInt', 'top-level function shadowing a global');
var g = function () {};
check(g.name === 'g', 'variable-initialized function expression');
{ function blk() {} }
check(typeof blk === 'function' && blk.name === 'blk', 'block-level declaration (Annex B): ' + (typeof blk));
if (true) { function ifFn() {} }
check(ifFn.name === 'ifFn', 'declaration in an if block');
switch (1) { case 1: function swFn() {} }
check(swFn.name === 'swFn', 'declaration in a switch case');
lbl: function labelled() {}
check(labelled.name === 'labelled', 'labelled declaration');
function outer() {
  function inner() {}
  return inner.name;
}
check(outer() === 'inner', 'function-level declaration');
function* gen() {}
async function asyncFn() {}
check(gen.name === 'gen', 'top-level generator: ' + gen.name);
check(asyncFn.name === 'asyncFn', 'top-level async function: ' + asyncFn.name);
function outerGen() { function* innerGen() {} return innerGen.name; }
check(outerGen() === 'innerGen', 'function-level generator');
function f2() {}
f2.name = 'changed';
check(f2.name === 'f2', 'name is not writable');
function f3() {}
var before = Object.getOwnPropertyDescriptor(f3, 'name');
check(before.value === 'f3' && before.writable === false && before.enumerable === false && before.configurable === true,
      'name attributes of a declared function');
function f4() {}
delete f4.name;
check(f4.name === '', 'deleted own name reads through the prototype');
