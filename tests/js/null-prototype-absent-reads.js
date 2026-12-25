// An absent name on an object without a prototype is undefined at once. Every
// read site below is warmed that way first, then must see each change.
const show = (label, ...values) => console.log(label + ':', ...values.map(String));
function read(o) { return o.nope; }
function readKey(o, k) { return o[k]; }
function call(o) { try { return o.nope(); } catch (e) { return e instanceof TypeError; } }
function warm(o) { let seen = 0; for (let i = 0; i < 40; i++) if (read(o) !== undefined) seen++; return seen; }

const created = Object.create(null);
const literal = { __proto__: null, a: 1, b: 2 };
const replaced = Object.setPrototypeOf({ a: 1 }, null);
show('absent', warm(created), warm(literal), warm(replaced), call(literal), readKey(literal, 'nope'));

// Many layouts at one site, as listener tables have.
let absent = 0;
for (let i = 0; i < 80; i++) {
  const table = Object.create(null);
  for (let j = 0; j <= i % 9; j++) table['key' + j] = j;
  if (i % 3 === 0) delete table.key0;
  if (read(table) === undefined) absent++;
}
show('layouts', absent);

// Add, delete, undefined and accessor values, on the same object.
literal.nope = 'own'; show('added', read(literal), 'nope' in literal);
delete literal.nope; show('deleted', read(literal), 'nope' in literal);
literal.nope = undefined; show('undefined', read(literal), 'nope' in literal);
delete literal.nope;
let gets = 0;
Object.defineProperty(literal, 'nope', { configurable: true, get() { gets++; return this === literal; } });
show('getter', read(literal), read(literal), gets);
delete literal.nope; show('getter deleted', read(literal), gets);

// Dictionaries, with entries added after the site has missed.
const dictionary = Object.create(null);
for (let i = 0; i < 300; i++) dictionary['entry' + i] = i;
show('dictionary', warm(dictionary));
dictionary['no' + 'pe'] = 'computed'; show('dictionary added', read(dictionary), readKey(dictionary, 'nope'));
delete dictionary.nope; show('dictionary deleted', read(dictionary));

// The special names of Object.prototype are ordinary here.
show('inherited names', literal.toString, literal.constructor, literal.__proto__, literal.hasOwnProperty);
literal.__proto__ = 5; show('own __proto__', literal.__proto__, Object.getPrototypeOf(literal)); delete literal.__proto__;

// Object.prototype never reaches these objects; ordinary ones share the site.
const ordinary = { a: 1, b: 2 };
warm(ordinary);
Object.prototype.nope = 'inherited';
show('Object.prototype', read(ordinary), read(created), read(literal), read(dictionary));
delete Object.prototype.nope;
show('Object.prototype restored', read(ordinary), read(literal));

// Gaining and losing a prototype after the site has missed.
const parent = { nope: 'parent' };
for (const o of [created, literal, dictionary]) {
  Object.setPrototypeOf(o, parent); const with_ = read(o);
  Object.setPrototypeOf(o, null); show('prototype', with_, read(o));
}

// Longer chains that end at null, changed at each level.
const root = Object.create(null), middle = Object.create(root), leaf = Object.create(middle);
show('chain', warm(leaf), warm(middle));
root.nope = 'root'; show('root', read(leaf), read(middle)); delete root.nope;
warm(leaf);
middle.nope = 'middle'; show('middle', read(leaf)); delete middle.nope;
warm(leaf);
Object.setPrototypeOf(root, parent); show('extended', read(leaf)); Object.setPrototypeOf(root, null);
warm(leaf);
Object.defineProperty(root, 'nope', { configurable: true, get() { return this === leaf; } });
show('chain getter', read(leaf)); delete root.nope;
Object.setPrototypeOf(middle, null); root.nope = 'detached'; show('detached', read(leaf)); delete root.nope;

// Proxies, and objects whose prototype is a Proxy, keep their traps.
const traps = [];
const proxy = new Proxy(Object.create(null), { get(t, k, r) { traps.push(String(k), r === proxy); return undefined; } });
const behind = Object.create(proxy);
show('proxy', read(proxy), read(behind), traps.join());

// Other receivers without a prototype.
function bare() {} Object.setPrototypeOf(bare, null);
const list = Object.setPrototypeOf([7], null), view = Object.setPrototypeOf(new Uint8Array(2), null);
const map = Object.setPrototypeOf(new Map(), null);
show('others', read(bare), read(list), read(view), read(map), list[0], list.length, bare.name, view[1], view[2]);
const symbol = Symbol('s'); literal[symbol] = 'symbol';
show('symbol', readKey(literal, symbol), read(literal));
