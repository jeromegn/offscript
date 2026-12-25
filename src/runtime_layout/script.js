// Ordinary JavaScript that trains the shared Script runtime's block order
// (script.rs). Every round does the same work and checks its own results, so
// a wrong answer fails the build. It must not depend on time, randomness,
// files, the network, the locale or timers: script.rs stops the clock.
'use strict';

const ROUNDS = 50;

function same(what, actual, expected) {
  if (actual !== expected) throw new Error(`${what}: got ${actual}, expected ${expected}`);
}

// Classes, private state, accessors, inheritance and iteration protocols.
class Shape {
  static made = 0;
  #name;
  constructor(name) { this.#name = name; this.tags = []; Shape.made++; }
  get name() { return this.#name; }
  set name(value) { this.#name = String(value).trim(); }
  area() { return 0; }
  tag(...tags) { this.tags.push(...tags); return this; }
  toString() { return `${this.name}:${this.area().toFixed(1)}`; }
  static compare(a, b) { return a.area() - b.area() || (a.name < b.name ? -1 : 1); }
}
class Box extends Shape {
  constructor(width, height) { super('box'); this.width = width; this.height = height; }
  area() { return this.width * this.height; }
}
class Disc extends Shape {
  constructor(radius) { super('disc'); this.radius = radius; }
  area() { return Math.round(Math.PI * this.radius ** 2 * 10) / 10; }
  toString() { return `(${super.toString()})`; }
}
class Range {
  constructor(from, to) { this.from = from; this.to = to; }
  *[Symbol.iterator]() { for (let i = this.from; i < this.to; i++) yield i; }
  [Symbol.toPrimitive](hint) { return hint === 'number' ? this.to - this.from : `${this.from}..${this.to}`; }
}

function classes() {
  const shapes = [new Box(3, 4), new Disc(2), new Box(1, 1), new Disc(1), new Box(2, 6)];
  shapes[2].name = ' unit ';
  shapes.forEach((shape, i) => shape.tag(i, i % 2 ? 'odd' : 'even'));
  shapes.sort(Shape.compare);
  same('classes', shapes.join(' '), 'unit:1.0 (disc:3.1) box:12.0 box:12.0 (disc:12.6)');
  same('instanceof', shapes.filter(s => s instanceof Disc && !(s instanceof Box)).length, 2);
  same('tags', shapes.map(s => s.tags[1]).join(), 'even,odd,even,even,odd');
  const range = new Range(2, 7);
  const [first, , third, ...rest] = range;
  same('iteration', `${range} ${+range} ${first} ${third} ${rest}`, '2..7 5 2 4 5,6');
  let sum = 0;
  for (const n of range) { if (n === 5) continue; sum += n; }
  same('for-of', sum, 15);
}

// Plain objects: literals, dynamic keys, deletion, reflection, many shapes.
function objects() {
  const base = { id: 1, label: 'a', nested: { deep: [1, { x: 2 }] } };
  const copy = { ...base, id: 2, ['key' + 1]: true, get twice() { return this.id * 2; } };
  const { nested: { deep: [, { x }] }, missing = 'none', ...others } = copy;
  same('destructuring', `${x} ${missing} ${Object.keys(others)}`, '2 none id,label,key1,twice');
  const counts = {};
  for (const word of 'the cat and the dog and the bird'.split(' ')) counts[word] = (counts[word] ?? 0) + 1;
  delete counts.dog;
  let seen = '';
  for (const key in counts) if (Object.hasOwn(counts, key)) seen += key + counts[key];
  same('dictionary', seen, 'the3cat1and2bird1');
  const mixed = [{ v: 1 }, { a: 0, v: 2 }, { a: 0, b: 0, v: 3 }, { b: 0, v: 4 }, { c: 0, v: 5 },
    { d: 0, v: 6 }, { e: 0, a: 1, v: 7 }, Object.create({ v: 8 })];
  let total = 0;
  for (let i = 0; i < 40; i++) total += mixed[i % mixed.length].v;
  same('shapes', total, 180);
  const fixed = Object.freeze(Object.fromEntries(Object.entries(base).map(([k, v]) => [k.toUpperCase(), typeof v])));
  same('entries', JSON.stringify(fixed), '{"ID":"number","LABEL":"string","NESTED":"object"}');
  const hidden = Object.defineProperty({}, 'h', { value: 1, enumerable: false });
  same('reflection', `${'h' in hidden} ${Object.keys(hidden).length} ${base.nope?.deep?.[0]} ${copy.twice}`, 'true 0 undefined 4');
  const log = [];
  const proxy = new Proxy(base, { get(target, key, self) { log.push(String(key)); return Reflect.get(target, key, self); } });
  same('proxy', `${proxy.id}${proxy.label}${log}`, '1aid,label');
  Object.assign(copy, { label: 'b', extra: null });
  same('assign', `${copy.label}${copy.extra}`, 'bnull');
}

function arrays() {
  const list = Array.from({ length: 40 }, (_, i) => (i * 17) % 41);
  const sorted = [...list].sort((a, b) => a - b);
  same('sort', sorted.slice(0, 6).join(), '0,1,2,3,4,5');
  same('default sort', [10, 9, 1, 'b', 'a'].sort().join(), '1,10,9,a,b');
  same('chain', list.filter(n => n % 3 === 0).map(n => n * 2).reduce((a, b) => a + b, 0), 498);
  const queue = [];
  let taken = 0;
  for (let i = 0; i < 60; i++) {
    queue.push(i, -i);
    if (i % 3) taken += queue.shift();
    if (i % 5 === 0) queue.pop();
  }
  same('queue', `${queue.length} ${taken}`, '68 72');
  queue.splice(1, queue.length - 3, 'x', 'y');
  same('splice', queue.join(), '-22,x,y,59,-59');
  queue.unshift('w');
  same('search', `${queue.indexOf('y')} ${queue.includes('z')} ${queue.findIndex(v => v < 0)} ${queue.at(-2)}`, '3 false 1 59');
  same('nesting', [[1, [2]], [3]].flat(2).concat([4, 5]).flatMap(n => [n, -n]).reverse().join(''), '-55-44-33-22-11');
  same('predicates', `${sorted.some(n => n > 39)} ${sorted.every(Number.isInteger)} ${Array.isArray(sorted)}`, 'true true true');
  const grid = Array.from({ length: 8 }, () => new Array(8).fill(1));
  let trace = 0;
  outer: for (let y = 0; y < 8; y++) {
    for (let x = 0; x < 8; x++) {
      if (x > y) continue outer;
      grid[y][x] += x * y;
      trace += grid[y][x];
    }
  }
  same('grid', trace, 498);
}

const escapes = { '&': '&amp;', '<': '&lt;', '>': '&gt;' };
function mark(parts, ...values) { return parts.raw.reduce((out, part, i) => out + '[' + values[i - 1] + ']' + part); }

function strings() {
  const text = 'Pack my box, with five dozen <liquor> jugs & more; ünïcode 😀 too.';
  let hash = 0;
  for (let i = 0; i < text.length; i++) hash = (Math.imul(hash, 31) + text.charCodeAt(i)) | 0;
  let built = '';
  for (const ch of text) built += ch;
  same('code points', built, text);
  same('hash', `${hash} ${text.length}`, '-1322006888 66');
  same('replace', text.replace(/[&<>]/g, c => escapes[c]).slice(27, 54), 'n &lt;liquor&gt; jugs &amp;');
  same('case', text.toUpperCase().slice(0, 7) + text.toLowerCase().slice(0, 4), 'PACK MYpack');
  same('split', text.split(/[\s,;]+/).filter(Boolean).map(w => w.length).join(''), '4234458414724');
  same('pieces', `${text.indexOf('box')} ${text.lastIndexOf('o')} ${text.startsWith('Pack')} ${text.substring(5, 7)}`, '8 64 true my');
  same('padding', `${'7'.padStart(3, '0')}|${'ab'.padEnd(4)}|${'-'.repeat(3)}|${' trim '.trim()}`, '007|ab  |---|trim');
  const date = /(?<year>\d{4})-(?<month>\d\d)/u;
  const { year, month } = date.exec('on 2024-05-06').groups;
  same('regexp', `${year}${month} ${'a1b22c333'.match(/\d+/g)} ${/^[a-z]+$/i.test('Word')}`, '202405 1,22,333 true');
  same('matches', [...'k=v; key=value'.matchAll(/(\w+)=(\w+)/g)].map(m => m[2] + m.index).join(), 'v0,value5');
  same('swap', 'John Smith'.replace(/(\w+)\s(\w+)/, '$2, $1').replaceAll('h', 'H'), 'SmitH, JoHn');
  same('tagged', mark`a${1}b${'c'}`, 'a[1]b[c]');
  same('order', `${'abc' < 'abd'} ${'a' + 1 + 2} ${'b'.concat('c', 3)} ${String.fromCharCode(72, 105)}`, 'true a12 bc3 Hi');
  same('uri', decodeURIComponent(encodeURIComponent('a b/ü')), 'a b/ü');
}

function numbers() {
  let bits = 0x1234;
  let float = 0;
  for (let i = 1; i <= 200; i++) {
    bits = ((bits << 5) ^ (bits >>> 3) ^ i) & 0xffffff;
    float += i % 2 ? 1 / i : -1 / i;
  }
  same('integers', bits, 14270922);
  same('floats', float.toFixed(4), '0.6907');
  same('formats', `${0.1 + 0.2} ${1e21} ${(255).toString(16)} ${(-7) % 3} ${2 ** 10} ${1 / 3}`,
    '0.30000000000000004 1e+21 ff -1 1024 0.3333333333333333');
  same('parsing', `${parseInt('42px', 10)} ${parseFloat('3.5e1x')} ${Number('0x1f')} ${+''} ${Number('no')}`, '42 35 31 0 NaN');
  same('math', `${Math.max(1, 5, 3)} ${Math.min(4, 2)} ${Math.floor(-1.5)} ${Math.ceil(1.2)} ${Math.trunc(-1.7)} ${Math.abs(-3)} ${Math.sqrt(81)}`, '5 2 -2 2 -1 3 9');
  same('precision', `${(1234.5678).toPrecision(6)} ${(0.00001234).toExponential(2)} ${Object.is(-0, 0)}`, '1234.57 1.23e-5 false');
  let big = 1n;
  for (let i = 1n; i <= 25n; i++) big *= i;
  same('bigint', `${big} ${big / 10n ** 20n} ${BigInt.asUintN(8, 257n)}`, '15511210043330985984000000 155112 1');
  same('coercion', `${1 + '1'} ${'3' * '4'} ${null + 1} ${[] + {}} ${1 == '1'} ${null == undefined}`, '11 12 1 [object Object] true true');
}

function collections() {
  const map = new Map();
  for (let i = 0; i < 50; i++) {
    const key = i % 3 ? `k${i % 10}` : i % 10;
    map.set(key, (map.get(key) ?? 0) + i);
  }
  let sum = 0;
  for (const [, value] of map) sum += value;
  same('map', `${map.size} ${sum} ${map.has('k9')} ${map.delete(0)} ${map.has(0)}`, '20 1225 true true false');
  const set = new Set([3, 1, 3, '1', NaN, NaN]);
  set.add(1).delete(3);
  same('set', [...set].join(), '1,1,NaN');
  const weak = new WeakMap();
  const owner = {};
  weak.set(owner, 'held');
  same('weakmap', `${weak.get(owner)} ${weak.has({})}`, 'held false');
  const bytes = new Uint8Array(32);
  for (let i = 0; i < bytes.length; i++) bytes[i] = i * 9;
  const view = new DataView(bytes.buffer, 4);
  view.setFloat64(0, 1.5);
  view.setUint32(8, 0xdeadbeef, true);
  same('buffers', `${bytes[12]} ${view.getFloat64(0)} ${bytes.subarray(30)} ${bytes.slice(0, 3)}`, '239 1.5 14,23 0,9,18');
  const floats = Float64Array.from([2.5, 1.5, 0.5]).sort();
  same('floats', `${floats} ${floats.reduce((a, b) => a + b)} ${new Int16Array([70000])[0]}`, '0.5,1.5,2.5 4.5 4464');
}

// A small language: tokens, a tree, a recursive evaluator and scopes.
function parse(source) {
  const tokens = source.match(/\d+|\w+|[-+*/()=;]/g);
  let at = 0;
  const take = token => tokens[at] === token && !!++at;
  const atom = () => {
    if (take('(')) { const inner = sum(); if (!take(')')) throw new SyntaxError(`expected ) at ${at}`); return inner; }
    const token = tokens[at++];
    if (token === undefined) throw new SyntaxError('unexpected end');
    return /^\d/.test(token) ? { type: 'number', value: Number(token) } : { type: 'name', name: token };
  };
  const binary = (next, ...operators) => () => {
    let left = next();
    for (let op; (op = operators.find(take));) left = { type: 'binary', op, left, right: next() };
    return left;
  };
  const product = binary(atom, '*', '/');
  const sum = binary(product, '+', '-');
  const program = [];
  while (at < tokens.length) {
    const target = tokens[at + 1] === '=' ? tokens[(at += 2) - 2] : null;
    program.push({ target, value: sum() });
    take(';');
  }
  return program;
}
function evaluate(node, scope) {
  switch (node.type) {
    case 'number': return node.value;
    case 'name':
      if (!(node.name in scope)) throw new ReferenceError(`${node.name} is not set`);
      return scope[node.name];
    default: {
      const left = evaluate(node.left, scope), right = evaluate(node.right, scope);
      switch (node.op) {
        case '+': return left + right;
        case '-': return left - right;
        case '*': return left * right;
        default: return left / right;
      }
    }
  }
}
function language() {
  const scope = {};
  let last;
  for (const { target, value } of parse('a = 2 * (3 + 4); b = a - 6 / 3; (a + b) * 10 - 1')) {
    last = evaluate(value, scope);
    if (target) scope[target] = last;
  }
  same('language', `${last} ${JSON.stringify(scope)}`, '259 {"a":14,"b":12}');
  for (const [source, name] of [['(1 + 2', 'SyntaxError'], ['x + 1', 'ReferenceError'], ['1 +', 'SyntaxError']]) {
    let caught = '', finished = false;
    try { evaluate(parse(source)[0].value, scope); } catch (error) {
      caught = error instanceof Error && error.name;
    } finally { finished = true; }
    same('errors', caught === name && finished, true);
  }
}

function json() {
  const value = {
    name: 'item "1"\n', list: [1, 2.5, -3e-7, null, true], when: new Date(Date.UTC(2024, 1, 29, 12)),
    skip: undefined, inner: { toJSON: () => ({ é: '\u2028' }) }, empty: [{}, []],
  };
  const text = JSON.stringify(value);
  same('stringify', text, '{"name":"item \\"1\\"\\n","list":[1,2.5,-3e-7,null,true],"when":"2024-02-29T12:00:00.000Z","inner":{"é":"\u2028"},"empty":[{},[]]}');
  const parsed = JSON.parse(text, (key, v) => (key === 'list' ? v.length : v));
  same('parse', `${parsed.list} ${parsed.name.length} ${JSON.stringify(parsed.empty, null, 1).length}`, '5 9 12');
  const day = new Date(parsed.when);
  day.setUTCDate(day.getUTCDate() + 1);
  same('date', `${day.toISOString()} ${day.getUTCDay()} ${day - value.when}`, '2024-03-01T12:00:00.000Z 5 86400000');
  let failed = '';
  try { JSON.parse('{"a":'); } catch (error) { failed = error.name; }
  same('bad json', failed, 'SyntaxError');
}

// Closures, recursion, call/apply/bind, arguments and generators.
function functions() {
  const counter = (n = 0) => ({ next: () => ++n, reset(to) { n = to; } });
  const one = counter(), two = counter(10);
  one.next(); one.next(); two.next(); two.reset(3);
  same('closures', one.next() * 10 + two.next(), 34);
  const fib = n => (n < 2 ? n : fib(n - 1) + fib(n - 2));
  same('recursion', fib(11), 89);
  function gather() { return Array.prototype.slice.call(arguments, 1).join(this.glue); }
  same('calls', gather.call({ glue: '-' }, 0, 1, 2) + gather.apply({ glue: '+' }, [0, 3, 4]) + gather.bind({ glue: '*' }, 0)(5, 6), '1-23+45*6');
  const compose = (...fns) => value => fns.reduceRight((v, fn) => fn(v), value);
  same('compose', compose(String, n => n + 1, n => n * 2)(20), '41');
  function* walk(tree) { if (tree) { yield* walk(tree[0]); const add = yield tree[1]; if (add) yield add; yield* walk(tree[2]); } }
  same('generator', [...walk([[null, 1, null], 2, [null, 3, [null, 4, null]]])].join(), '1,2,3,4');
  const running = walk([null, 5, null]);
  same('generator input', `${running.next().value}${running.next(6).value}${running.return(7).value}${running.next().done}`, '567true');
}

async function* ticks(count) { for (let i = 0; i < count; i++) { await null; yield i; } }
async function asynchronous() {
  const order = [];
  queueMicrotask(() => order.push('task'));
  const slow = async n => { for (let i = 0; i < n; i++) await i; order.push(n); return n * n; };
  const squares = await Promise.all([3, 1, 2].map(slow));
  same('all', `${squares} ${order}`, '9,1,4 task,1,2,3');
  let sum = 0;
  for await (const n of ticks(5)) sum += n;
  same('async iteration', sum, 10);
  const settled = await Promise.allSettled([Promise.resolve(1), Promise.reject(new TypeError('no')), 3]);
  same('settled', settled.map(r => r.value ?? r.reason.message).join(), '1,no,3');
  const first = await Promise.race([new Promise(resolve => resolve('fast')), slow(2)]);
  const recovered = await Promise.reject(new RangeError('far')).catch(error => error.name).finally(() => {});
  let thrown;
  try { await slow(1).then(() => { throw new Error('late'); }); } catch (error) { thrown = error.message; }
  same('outcomes', `${first} ${recovered} ${thrown}`, 'fast RangeError late');
}

// Globals which the Node.js layer adds to the same runtime.
async function node() {
  const joined = Buffer.concat([Buffer.from('héllo '), Buffer.from('776f726c64', 'hex')]);
  same('buffer', `${joined} ${joined.length} ${joined.toString('base64')}`, 'héllo world 12 aMOpbGxvIHdvcmxk');
  same('bytes', `${joined.indexOf('w')} ${joined.equals(Buffer.from(joined))} ${joined.readUInt16BE(0)}`, '7 true 26819');
  const order = [];
  await new Promise(resolve => {
    Promise.resolve().then(() => order.push('promise'));
    process.nextTick((...args) => { order.push(...args); resolve(); }, 'tick', 1);
  });
  same('ticks', order.sort().join(), '1,promise,tick');
}

(async () => {
  const { process } = globalThis;
  for (let round = 1; round <= ROUNDS; round++) {
    classes();
    objects();
    arrays();
    strings();
    numbers();
    collections();
    language();
    json();
    functions();
    await asynchronous();
    if (process?.versions?.node) await node();
    console.log('round', round, `made ${Shape.made}`, true);
  }
})().catch(error => console.log(`failed: ${error}`));
