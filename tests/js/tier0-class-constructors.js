function check(actual, expected) {
  if (actual !== expected) throw new Error(actual + ' !== ' + expected);
}
var log = '';
class Base {
  constructor(n) { log += 'B'; this.n = n; this.target = new.target; }
}
class Derived extends Base {
  constructor(n) {
    try { this.n; } catch (e) { log += e instanceof ReferenceError ? 'T' : '!'; }
    super(n);
    this.n += 1;
    this.target2 = new.target;
  }
}
class Spread extends Derived { constructor(...args) { super(...args); } }
class Returned extends Base { constructor() { return {ok: 1}; } }
class Missing extends Base { constructor() {} }
class Primitive extends Base { constructor() { return 3; } }
class Twice extends Base {
  constructor() {
    super(1);
    try { super(2); } catch (e) { log += e instanceof ReferenceError ? 'R' : '!'; }
    check(this.n, 1);
  }
}
class KeyOrder extends Base {
  constructor() {
    try { super[log += 'K']; } catch (e) { check(e instanceof ReferenceError, true); }
    super(1);
  }
}
class Completion extends Base {
  constructor() { try { return; } finally { super(3); } }
}
class Defaults extends Base { constructor(n = 5, target = new.target) { super(n); this.defaultTarget = target; } }
class BeforeDefault extends Base { constructor(n = this.n) { super(n); } }
class Regex extends Base { constructor(n) { super(n); this.regex = /native-helper/; } }
var originalSource = Derived.toString();
for (var i = 0; i < 4; ++i) {
  log = ''; var d = new Derived(3);
  check(d.n, 4); check(log, 'TB'); check(d.target, Derived); check(d.target2, Derived);
  log = ''; var s = new Spread(4); check(s.n, 5); check(s.target, Spread); check(log, 'TB');
  check(new Returned().ok, 1);
  try { new Missing(); throw 0; } catch (e) { check(e instanceof ReferenceError, true); }
  try { new Primitive(); throw 0; } catch (e) { check(e instanceof TypeError, true); }
  log = ''; var twice = new Twice(); check(log, 'BBR'); check(twice.n, 1);
  log = ''; new KeyOrder(); check(log, 'B');
  check(new Completion().n, 3);
  check(new Regex(7).regex.test('native-helper'), true);
  var defaults = new Defaults(); check(defaults.n, 5); check(defaults.defaultTarget, Defaults);
  try { new BeforeDefault(); throw 0; } catch (e) { check(e instanceof ReferenceError, true); }
  check(Derived.toString(), originalSource);
  var reflected = Reflect.construct(Derived, [2], Spread);
  check(reflected.target, Spread); check(reflected.target2, Spread); check(reflected instanceof Spread, true);
  try { Derived(); throw 0; } catch (e) { check(e instanceof TypeError, true); }
  try { Base(); throw 0; } catch (e) { check(e instanceof TypeError, true); }
}
// Class creation preserves name, heritage/key order, static initialization and
// native field/private context while its ordinary methods may be interpreted.
var events = [];
function create() {
  return class extends (events.push('heritage'), Base) {
    [(events.push('key'), 'method')]() { return super.n; }
    static value = (events.push('static'), 1);
    static { events.push('block'); }
    field = (events.push('field'), this.n);
    #v = 7;
    get privateValue() { return this.#v; }
    constructor(n) { super(n); events.push('body'); }
  };
}
for (var j = 0; j < 4; ++j) {
  events = []; var C = create(); var c = new C(8);
  check(events.join(','), 'heritage,key,static,block,field,body');
  check(c.field, 8); check(c.privateValue, 7);
}
print('tier0 class constructors ok');
