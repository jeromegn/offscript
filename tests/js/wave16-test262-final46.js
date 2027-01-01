// Direct eval and private names, super() in arrows of classes with fields,
// tail calls through the name `eval`, function name inference, template
// objects of repeated evals, and comment-only eval code. Whole-module runs
// have no dynamic compiler: everything that calls `eval` stays in source text
// and runs where eval is a function, such as the CLI.
function check(name, actual, expected) {
  if (!Object.is(actual, expected)) throw new Error(name + ': ' + String(actual) + ' instead of ' + String(expected));
}
function thrown(f) { try { return 'returned ' + String(f()); } catch (e) { return e instanceof Error ? e.name : 'threw ' + String(e); } }

// super() in an arrow: Construct, bind this, then the fields, once.
let order = [];
class Base { constructor() { order.push('base'); } }
class Fields extends Base {
  #private = order.push('private');
  field = order.push('field');
  constructor(twice) {
    const init = () => super();
    order.push('before');
    check('this before super()', thrown(() => this), 'ReferenceError');
    check('arrow result', init(), this);
    order.push('after');
    if (twice) check('second super()', thrown(init), 'ReferenceError');
  }
  get private() { return this.#private; }
}
const fields = new Fields(true);
check('order', order.join(), 'before,base,private,field,after,base');
check('fields', fields.private + fields.field, 7);
class Direct extends Base {
  field = order.push('field');
  constructor() { super(); check('super() after super()', thrown(() => super()), 'ReferenceError'); }
}
order = [];
new Direct;
check('once', order.join(), 'base,field,base');
class Methods extends Base { #m() { return 'brand'; } constructor() { (() => { (() => super())(); })(); this.value = this.#m(); } }
check('private method', new Methods().value, 'brand');
class Early extends class {} {
  #field;
  constructor() { const init = () => super(); ({ a: this.#field } = { get a() { init(); } }); }
}
check('this before the getter', thrown(() => new Early), 'ReferenceError');

// Derived constructor results.
const returning = value => class extends Base { constructor() { super(); return value; } };
check('return null', thrown(() => new (returning(null))), 'TypeError');
check('return number', thrown(() => new (returning(1))), 'TypeError');
check('return undefined', new (returning(undefined)) instanceof Base, true);
const object = {};
check('return object', new (returning(object)), object);
check('no super()', thrown(() => new class extends Base { constructor() {} }), 'ReferenceError');

// A parenthesized target names nothing.
var covered, plain, logical, pattern;
(covered) = function () {};
plain = function () {};
(logical) ??= function () {};
[(pattern) = function () {}] = [];
check('covered', Object.hasOwn(covered, 'name') ? covered.name : '', '');
check('plain', plain.name, 'plain');
check('logical', logical.name, '');
check('pattern', pattern.name, '');
(covered) = class {};
check('class', Object.hasOwn(covered, 'name') ? covered.name : '', '');
({ x: covered = () => {} } = {});
check('default', covered.name, 'covered');

const indirect = globalThis.eval;
if (typeof indirect === 'function') indirect(String.raw`
// Private names of every kind, from direct eval in methods and initializers.
class Kinds {
  #field = 1;
  #method() { return 'm' + this.#field; }
  get #accessor() { return 'g' + this.#field; }
  set #accessor(value) { this.#field = value; }
  static #shared = 10;
  static #call(x) { return x + Kinds.#shared; }
  initialized = eval('this.#field + this.#method() + this.#accessor');
  read(code) { return eval(code); }
  nested(code) { return (() => eval('eval(code)'))(); }
  parameter(value = eval('this.#field')) { return value; }
  static read(code) { return eval(code); }
}
const kinds = new Kinds;
check('initializer', kinds.initialized, '1m1g1');
check('field', kinds.read('this.#field'), 1);
check('method', kinds.read('this.#method()'), 'm1');
check('getter', kinds.read('this.#accessor'), 'g1');
check('setter', kinds.read('this.#accessor = 5; this.#field'), 5);
check('update', kinds.read('this.#field++ + ++this.#field'), 12);
check('compound', kinds.read('this.#field ||= 9; this.#field **= 2'), 49);
check('destructured', kinds.read('[this.#field] = [3]; this.#field'), 3);
check('optional', kinds.read('null?.#field'), undefined);
check('in', kinds.read('#field in this && !(#field in {})'), true);
check('closure', kinds.read('(() => this.#method())')(), 'm3');
check('nested', kinds.nested('this.#method()'), 'm3');
check('parameter', kinds.parameter(), 3);
check('static field', Kinds.read('this.#shared'), 10);
check('static method', Kinds.read('this.#call(5)'), 15);
check('method is read-only', thrown(() => kinds.read('this.#method = 1')), 'TypeError');
check('wrong receiver', thrown(() => kinds.read('({}).#field')), 'TypeError');
check('undeclared', thrown(() => kinds.read('this.#missing')), 'SyntaxError');
check('undeclared is early', thrown(() => kinds.read('globalThis.early = 1; this.#missing')), 'SyntaxError');
check('not evaluated', globalThis.early, undefined);
check('indirect', thrown(() => kinds.read('(0, eval)("this.#field")')), 'SyntaxError');
check('outside', thrown(() => eval('({}).#field')), 'SyntaxError');

// Slots of several classes, a shadowed name, and classes inside eval code.
class Outer {
  #a = 'outer a'; #b = 'outer b';
  make() {
    const outer = this;
    return new class Inner {
      #z = 'inner z'; #b = 'inner b';
      read(code) { return eval(code); }
      deep(code) { return eval('new class { #q = "own q"; read() { return eval(code); } }().read()'); }
      get outer() { return outer; }
    };
  }
}
const inner = new Outer().make();
check('inner', inner.read('this.#z + this.#b'), 'inner zinner b');
check('outer', inner.read('this.outer.#a'), 'outer a');
check('shadowed', thrown(() => inner.read('this.outer.#b')), 'TypeError');
check('deep own', inner.deep('this.#q'), 'own q');
check('deep outer', inner.deep('outer.#a'), 'outer a');
check('class in eval', inner.read('const self = this; new class { #b = "eval b"; get() { return this.#b + self.#z; } }().get()'), 'eval binner z');
class Same { #a = 'same a'; read(code) { return eval(code); } }
check('same source, other class', inner.read('this.#z') + new Same().read('this.#a'), 'inner zsame a');
class NoNames { read(code) { return eval(code); } }
check('class without names', thrown(() => new NoNames().read('this.#a')), 'SyntaxError');

// super() in eval code is an early error outside a derived constructor.
const arrow = () => eval('super();');
check('global arrow', thrown(arrow), 'SyntaxError');
check('function arrow', thrown(function () { return (() => eval('super()'))(); }), 'SyntaxError');
check('base constructor', thrown(() => new class { constructor() { (() => eval('super()'))(); } }), 'SyntaxError');
check('method', thrown(() => new class extends Base { m() { eval('super()'); } }().m()), 'SyntaxError');

// A strict function that returns its own call through the name eval.
var calls = 0;
(function () {
  function loop(n) { 'use strict'; if (n === 0) { calls++; return 'done'; } return eval(n - 1); }
  var eval = loop;
  check('local eval', loop(100000), 'done');
})();
(function () {
  function loop(n, tag) { 'use strict'; if (n === 0) { calls++; return tag; } return n & 1 ? eval(n - 1, tag) : (0, eval(n - 1, ...[tag])); }
  eval('var eval = loop');
  check('dynamic eval', loop(1000, 'tag'), 'tag');
})();
var target, environment = {};
with (environment) { target = function (n) { 'use strict'; if (n === 0) return this; return eval(n - 1); }; }
environment.eval = target;
check('with', target(100000), environment);
check('calls', calls, 2);
function strictEval(code) { 'use strict'; var local = 'local'; return eval(code); }
check('real eval in tail position', strictEval('local + 1'), 'local1');
check('not a string', strictEval(calls), 2);
check('throws in tail position', thrown(() => strictEval('missing')), 'ReferenceError');

// Every evaluation has its own template objects; a site keeps its own.
const same = strings => strings;
const site = '(() => same\x60a$\{0}b\x60)';
const first = eval(site), second = eval(site);
check('one site', first(), first());
check('two evals', first() === second(), false);
check('two indirect evals', (0, eval)('(s => s)\x60x\x60') === (0, eval)('(s => s)\x60x\x60'), false);
const make = () => new Function('tag', 'return tag\x60f\x60');
const made = make();
check('one function', made(same), made(same));
check('two functions', made(same) === make()(same), false);
check('first of another source', eval('same\x60one\x60')[0] + eval('same\x60two\x60')[0], 'onetwo');
let distinct = new Set;
for (let i = 0; i < 20; i++) distinct.add(eval('same\x60loop\x60'));
check('loop', distinct.size, 20);
for (let i = 0; i < 20; i++) check('untagged', eval('\x60plain $\{i}\x60'), 'plain ' + i);

// Code of only comments and white space.
for (const code of ['', ' \t\n', '//', '// yy = 1', '/**/', '/***/', '/* yy = 1 */ // yy = 1', '/*\n*/\n//\u2028', '\ufeff/* * / */', '//\ud800', '/*\udc00*/']) {
  check('direct ' + JSON.stringify(code), eval(code), undefined);
  check('indirect ' + JSON.stringify(code), (0, eval)(code), undefined);
}
for (const end of ['\n', '\r', '\u2028', '\u2029']) check('line end', eval('// 1' + end + '2'), 2);
check('after a comment', eval('/* 1 */ 2'), 2);
check('division', thrown(() => eval('/* */ / 2')), 'SyntaxError');
check('unclosed', thrown(() => eval('/* ')), 'SyntaxError');
check('half closed', thrown(() => eval('/*/')), 'SyntaxError');
check('html', eval('<!-- 1'), undefined);
var yy = 0;
for (let i = 0; i < 65536; i += 97) {
  const unit = String.fromCharCode(i);
  eval('//' + unit + 'yy = -1');
  eval('/*' + unit + 'yy = -1*/');
}
check('comments', yy, 0);
`);
print('ok');
