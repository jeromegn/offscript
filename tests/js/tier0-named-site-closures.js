// Named declaration records retain each function's identity, source and arity.
function check(value, message) { if (!value) throw new Error(message); }
function first() {}
function second(a, b) { return a + b; }
check(first.name === 'first' && first.length === 0, 'first metadata');
check(second.name === 'second' && second.length === 2, 'second metadata');
check(first !== second && new first() instanceof first, 'declaration identity/constructor');
check(first.toString() === 'function first() {}', 'exact declaration source');
function factory(value) {
  function leaf(a) { return value + a; }
  return leaf;
}
var one = factory(1), two = factory(2);
check(one !== two && one(10) === 11 && two(10) === 12, 'fresh captured scopes');
check(one.name === 'leaf' && one.length === 1, 'nested metadata');
function strictFactory() {
  'use strict';
  function strictLeaf() { return this; }
  return strictLeaf;
}
var strictLeaf = strictFactory();
check(strictLeaf() === undefined && strictLeaf.name === 'strictLeaf', 'strictness');
var namedExpression = function self(n) { return n ? self(n - 1) : self; };
check(namedExpression(3) === namedExpression && namedExpression.name === 'self', 'private expression binding');
function* generator() { yield 7; }
async function asynchronous() { return 8; }
check(generator.name === 'generator' && generator().next().value === 7, 'generator fallback');
check(asynchronous.name === 'asynchronous' && asynchronous() instanceof Promise, 'async fallback');
print('named site closures ok');
