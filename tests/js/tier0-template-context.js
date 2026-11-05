function check(x) { if (!x) throw Error('tier0 template/context check'); }
var events = [];
var saved;
var receiver = { tag: function (t, a, b) {
  check(this === receiver);
  check(Object.isFrozen(t) && Object.isFrozen(t.raw));
  check(Object.getOwnPropertyDescriptor(t, 'raw').writable === false);
  check(t[0] === 'a\n' && t.raw[0] === 'a\\n');
  if (saved) check(saved === t); else saved = t;
  return a + b;
}};
function tagged(n) { return receiver.tag`a\n${(events.push('a'), n)}b${(events.push('b'), 2)}c`; }
for (var i = 0; i < 4; i++) check(tagged(i) === i + 2);
check(events.join('') === 'abababab');
function factory(n) { return function () { return (function (t, x) { return [t, x]; })`same${n}site`; }; }
var cold = factory(1), hot = factory(2), later = factory(3);
check(cold()[0] === hot()[0] && hot()[0] === later()[0]);
function invalid() { return (function(t) { check(t[0] === undefined); check(t.raw[0] === '\\unicode'); return true; })`\unicode`; }
check(invalid() && invalid() && invalid());
function contexts(x) {
  var calls = 0;
  var o = { get p() { throw Error('getter must not run'); }, a: 1 };
  check(delete o.p);
  check(delete o[(calls++, 'a')]);
  check(delete (null)?.[calls++].p);
  check(calls === 1);
  check(delete (calls++, 42));
  check(!delete x);
  check(delete tier0MissingDeleteName);
  check((2 ** 3 ** 2) === 512);
  x **= 3;
  return x;
}
check(contexts(2) === 8 && contexts(3) === 27 && contexts(4) === 64);
function target() { return new.target; }
check(target() === undefined && target() === undefined);
check(new target() === target);
function nestedMethod() { return { method() { return function (x) { return x + 1; }; } }.method(); }
check(nestedMethod()(1) === 2 && nestedMethod()(2) === 3 && nestedMethod()(3) === 4);
print('tier0 template context ok');
function branchIn(o) {
  var result = [];
  outer: for (let k in o) {
    if (k === 'skip') continue outer;
    result.push(function () { return k; });
    if (k === 'stop') break outer;
  }
  for (var j = 0; j < result.length; j++) result[j] = result[j]();
  return result.join(',');
}
check(branchIn({a:1, skip:2, stop:3, z:4}) === 'a,stop');
check(branchIn({b:1}) === 'b');
function returnIn(o) { for (var k in o) { return k; } return 'empty'; }
check(returnIn(null) === 'empty' && returnIn({x:1}) === 'x' && returnIn({y:1}) === 'y');
var outerParameterValue = 31;
function parameterEnvironment(a = () => outerParameterValue, b = () => a) {
  var outerParameterValue = 99;
  var a = 'body';
  return [a, b()(), outerParameterValue];
}
check(parameterEnvironment().join(',') === 'body,31,99');
check(parameterEnvironment().join(',') === 'body,31,99');
function parameterWrite(a = 1, read = () => a) { var a; a = 2; return read(); }
check(parameterWrite() === 1 && parameterWrite() === 1 && parameterWrite() === 1);
function metaIsland() { return { [new.target ? 'constructed' : 'called']: true, method() { return 1; } }; }
check(metaIsland().called && metaIsland().called);
check((new metaIsland()).constructed && (new metaIsland()).constructed);

function parameterFunction(a = 1, read = () => a) { function a() {} return read(); }
check(parameterFunction() === 1 && parameterFunction() === 1 && parameterFunction() === 1);
function unicodeTag() { var prefix = '😀'; return (function(t) { return t; })`é😀${prefix}tail`; }
var unicodeSite = unicodeTag();
check(unicodeSite === unicodeTag() && unicodeSite === unicodeTag());
function taggedTail(t, n) { 'use strict'; if (n === 0) return t.raw[0] === 'next'; return taggedTail`next${n - 1}`; }
check(taggedTail(null, 1500));
var constructorSite;
function constructorTag(t) { if (constructorSite) check(constructorSite === t); else constructorSite = t; return 4; }
class TemplateConstructor { constructor() { this.value = constructorTag`constructor`; } }
check(new TemplateConstructor().value === 4 && new TemplateConstructor().value === 4 && new TemplateConstructor().value === 4);
