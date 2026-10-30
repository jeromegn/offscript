// Class constructors keep parameters and uncaptured bindings in locals.
const out = [];
function attempt(f) { try { return f(); } catch (e) { return e.constructor.name; } }

let evaluated = 0;
class Checked { constructor(a = ++evaluated) { this.a = a; } }
out.push(attempt(() => Checked()), evaluated, new Checked().a, new Checked(7).a, evaluated);

class Params {
  constructor(a, b = a + 1, ...rest) {
    let sum = a + b;
    for (const r of rest) sum += r;
    const read = () => a + b;
    this.sum = sum; this.read = read; this.count = arguments.length; this.target = new.target === Params;
    a = 10;
  }
}
const p = new Params(1, undefined, 3, 4);
out.push(p.sum, p.read(), p.count, p.target);

class Fields {
  x = 1;
  y = this.x + 1;
  ["computed"] = 3;
  constructor(z) { this.z = z + this.y; }
}
const f = new Fields(5);
out.push(Object.keys(f).join(), f.z, JSON.stringify(Object.getOwnPropertyDescriptor(f, "x")));

class Frozen { constructor() { return Object.preventExtensions({ x: 0 }); } }
class OnFrozen extends Frozen { x = 1; y = 2; }
out.push(attempt(() => new OnFrozen()));
class Locked { constructor() { const o = {}; Object.defineProperty(o, "x", { value: 0, configurable: false }); return o; } }
class OnLocked extends Locked { x = 1; }
out.push(attempt(() => new OnLocked()));
class Sealed { constructor() { return Object.seal({ x: 0 }); } }
class OnSealed extends Sealed { x = 1; }
out.push(attempt(() => new OnSealed()));
class Existing { constructor() { return { x: 0 }; } }
class OnExisting extends Existing { x = 1; }
out.push(JSON.stringify(new OnExisting()));

let setterCalls = 0;
class WithSetter { set x(v) { setterCalls++; } }
class FieldOverSetter extends WithSetter { x = 1; }
const fs = new FieldOverSetter();
out.push(setterCalls, Object.getOwnPropertyNames(fs).join(), fs.x);

const log = [];
class Traced { constructor() { return new Proxy({}, { defineProperty(t, k, d) { log.push(String(k)); return Reflect.defineProperty(t, k, d); } }); } }
class OnProxy extends Traced { a = 1; b = 2; }
new OnProxy();
out.push(log.join());

class Base { constructor(x) { this.x = x; } }
class Derived extends Base {
  constructor(x, y) {
    const before = attempt(() => this);
    super(x);
    this.y = y;
    this.before = before;
  }
}
const d = new Derived(1, 2);
out.push(d.x, d.y, d.before, d instanceof Base);
class Twice extends Base { constructor() { super(1); super(2); } }
out.push(attempt(() => new Twice()));
class Missing extends Base { constructor() { } }
out.push(attempt(() => new Missing()));
class Arrow extends Base { constructor(v) { const call = () => super(v); call(); this.ok = this.x === v; } }
out.push(new Arrow(4).ok);
class Implicit extends Base {}
out.push(new Implicit(9).x);
class Empty {}
out.push(typeof new Empty(), attempt(() => Empty()));
for (let i = 0; i < 3; i++) { const o = new Derived(i, -i); if (o.x + o.y !== 0) out.push("bad"); }
print(out.join(" | "));
