function assert(value) { if (!value) throw new Error('eager script'); }
assert(before() === 7);
function before() { return 7; }
let lexical = 11;
function capture() { return lexical; }
assert(capture() === 11);
assert(this === globalThis && (() => this)() === globalThis);
var retained = 9;
{ var retained; }
assert(retained === 9);
{ function annex() { return lexical + retained; } }
assert(annex() === 20);
class Empty {}
class Child extends Empty {}
const child = new Child();
assert(child instanceof Empty && child instanceof Child);
assert(Empty.toString() === 'class Empty {}');
class Parent { constructor(x) { this.x = x; } }
class Forward extends Parent {}
assert(new Forward(23).x === 23);
class Fields extends Forward { value = 31; }
assert(new Fields(29).x === 29 && new Fields(29).value === 31);
let template;
function tag(strings) { if (template) assert(template === strings); template = strings; }
for (let i = 0; i < 3; ++i) tag`cached`;
function makeTail() {
  try {
    return function loop(n) { 'use strict'; return n ? loop(n - 1) : 37; };
  } finally {}
}
assert(makeTail()(50000) === 37);
print('oxc eager script ok');
