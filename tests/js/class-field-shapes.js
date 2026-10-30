// A constructor's leading fields without initializers or with literal ones
// are installed together on a fresh receiver (src/class_fields.rs). Every
// construction, the first and later ones, must give the same own
// properties as defining the fields one at a time; other fields and other
// receivers take the general path.
function check(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ': ' + String(actual));
}
function describe(object) {
  return Reflect.ownKeys(object).map((key) => {
    const d = Object.getOwnPropertyDescriptor(object, key);
    return String(key) + '=' + String(d.value) + (d.writable ? 'w' : '') + (d.enumerable ? 'e' : '') + (d.configurable ? 'c' : '');
  }).join(' ');
}
const log = [];

class Plain { x; y; z; constructor(a) { this.y = a; } }
for (let i = 0; i < 3; i++) {
  check(describe(new Plain(i)), 'x=undefinedwec y=' + i + 'wec z=undefinedwec', 'plain fields, construction ' + i);
}
check(JSON.stringify(new Plain(1)), '{"y":1}', 'undefined fields');
check('x' in new Plain(1) && new Plain(1).hasOwnProperty('z'), true, 'fields are own properties');

class Literals { n = 1.5; s = 'text'; t = true; f = false; z = null; u; m = -0; }
for (let i = 0; i < 3; i++) {
  check(describe(new Literals()), 'n=1.5wec s=textwec t=truewec f=falsewec z=nullwec u=undefinedwec m=0wec', 'literal values ' + i);
}
check(Object.is(new Literals().m, -0), true, 'negative zero');

// A non-literal initializer sees the fields defined before it, and only
// those.
class Mixed {
  a = 1;
  b;
  c = (log.push(Reflect.ownKeys(this).join()), 3);
  d;
}
new Mixed();
check(describe(new Mixed()), 'a=1wec b=undefinedwec c=3wec d=undefinedwec', 'fields after an initializer');
check(log.splice(0).join('|'), 'a,b|a,b', 'initializer observes the leading fields');

// Repeated names keep the last value and the first position.
class Repeated { r = 1; q; r = 2; }
check(describe(new Repeated()), 'r=2wec q=undefinedwec', 'repeated field');
check(describe(new Repeated()), 'r=2wec q=undefinedwec', 'repeated field again');

// Index-like and special names keep their ordering and meaning.
class Names { x; 2; method = 1; __proto__ = 'own'; 1 = 'one'; }
for (let i = 0; i < 2; i++) {
  const names = new Names();
  check(Reflect.ownKeys(names).join(), '1,2,x,method,__proto__', 'key order ' + i);
  check(Object.getPrototypeOf(names), Names.prototype, '__proto__ field does not set the prototype');
}

// Fields define own properties; inherited setters do not run.
class Setter { set v(value) { log.push('setter'); } }
class WithSetter extends Setter { v = 1; }
class BaseSetter { set w(value) { log.push('setter'); } w; }
new WithSetter(); new BaseSetter(); new BaseSetter();
check(log.splice(0).length, 0, 'no setter runs');
check(new BaseSetter().hasOwnProperty('w'), true, 'field shadows the accessor');

// Computed keys, private fields and derived classes.
const key = 'computed';
class Computed { [key] = 1; after; }
check(describe(new Computed()) + '|' + describe(new Computed()), 'computed=1wec after=undefinedwec|computed=1wec after=undefinedwec', 'computed key');
class Private { #p = 1; q; read() { return this.#p; } }
check(new Private().read() + describe(new Private()), '1q=undefinedwec', 'private field');
class Derived extends Plain { w; v = 2; constructor() { super(5); this.after = this.w; } }
for (let i = 0; i < 2; i++) {
  check(describe(new Derived()), 'x=undefinedwec y=5wec z=undefinedwec w=undefinedwec v=2wec after=undefinedwec', 'derived ' + i);
}
class Default extends Literals { extra; }
check(describe(new Default()).endsWith('m=0wec extra=undefinedwec'), true, 'implicit derived constructor');

// Built-in subclasses, Reflect.construct, a Proxy new.target and a
// constructor that returns another object.
class List extends Array { tag; }
const list = new List(3);
check(list.length + ',' + list.hasOwnProperty('tag') + ',' + Array.isArray(list), '3,true,true', 'Array subclass');
class Keyed extends Map { count = 0; }
check(new Keyed([[1, 2]]).size + new Keyed().count, 1, 'Map subclass');
function Other() {}
const reflected = Reflect.construct(Plain, [7], Other);
check(Object.getPrototypeOf(reflected) === Other.prototype && describe(reflected) === 'x=undefinedwec y=7wec z=undefinedwec', true, 'Reflect.construct');
const target = new Proxy(function () {}, {
  get(object, property) { log.push('get ' + String(property)); return Reflect.get(object, property); },
});
check(describe(Reflect.construct(Plain, [8], target)), 'x=undefinedwec y=8wec z=undefinedwec', 'Proxy new.target');
check(log.splice(0).join(), 'get prototype', 'Proxy new.target prototype read');
class Returns { kept; constructor() { this.seen = describe(this); return { other: true }; } }
check(JSON.stringify(new Returns()), '{"other":true}', 'returned object');
class Seen { a; b = 1; constructor() { this.seen = describe(this); } }
check(new Seen().seen, 'a=undefinedwec b=1wec', 'fields before the body');

// The same class definition evaluated twice, a reassigned class binding,
// and a frozen prototype.
function makeClass(tag) { return class { first; second = tag; }; }
const One = makeClass('one'), Two = makeClass('two');
check(describe(new One()) + '|' + describe(new Two()) + '|' + describe(new One()), 'first=undefinedwec second=onewec|first=undefinedwec second=twowec|first=undefinedwec second=onewec', 'class evaluated twice');
let Rebound = class { a; };
const Kept = Rebound;
Rebound = class { b; };
check(describe(new Kept()) + '|' + describe(new Rebound()), 'a=undefinedwec|b=undefinedwec', 'reassigned binding');
Object.freeze(Plain.prototype);
check(describe(new Plain(9)), 'x=undefinedwec y=9wec z=undefinedwec', 'frozen prototype');

// More fields than a compact layout holds.
class Wide { f0; f1; f2; f3; f4; f5; f6; f7; f8; f9; f10; f11; f12; f13; f14; f15; f16 = 16; }
check(Object.keys(new Wide()).length + Object.keys(new Wide()).length + new Wide().f16, 50, 'seventeen fields');
console.log('class field shapes ok');
