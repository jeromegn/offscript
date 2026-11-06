function eq(a, b) { if (a !== b) throw new Error(String(a) + ' != ' + String(b)); }
function throws(f, type) { try { f(); } catch (e) { eq(e instanceof type, true); return; } throw new Error('missing throw'); }
var events = '';
function cleanup(n) {
  try { if (n) return 11; throw 17; }
  catch (e) { return e + 1; }
  finally { events += 'f'; }
}
function override() { try { return 1; } finally { return 2; } }
function catchClosure() {
  let error = 1;
  try { let error = 2; throw 3; }
  catch (error) { return () => error; }
  finally { eq(error, 1); }
}
function targetMaker() { return () => () => new.target; }
class Base { constructor(n) { this.n = n; } read() { return this.n; } }
class Derived extends Base {
  constructor(n) {
    var self = () => this;
    var target = () => new.target;
    var nested = () => () => this;
    var init = () => super(...[n]);
    throws(self, ReferenceError);
    eq(target(), Derived);
    init();
    eq(self(), this);
    this.self = self; this.nested = nested(); this.init = init;
    this.readSuper = () => super.read();
    this.bump = () => super.n = n + 1;
  }
}
class AsyncDerived extends Base {
  constructor(n) { var init = async () => super(n, await n); return init(); }
}
var asyncChecked = 0;
function checkAsync(n) {
  new AsyncDerived(n).then(value => {
    eq(value.n, n);
    if (++asyncChecked === 4) print('oxc async super ok');
  });
}
class Direct extends Base {
  field = 8;
  constructor(n) { var self = () => this; super(n); this.self = self; }
}
class Param extends Base {
  constructor(n, self = () => this) { throws(self, ReferenceError); super(n); this.self = self; }
}
function derivedFactory() {
  return class extends Base {
    constructor(n) { let init = () => super(n); init(); this.self = () => this; }
  };
}
var saved;
for (var i = 0; i < 4; i++) {
  eq(cleanup(true), 11); eq(cleanup(false), 18); eq(override(), 2); eq(catchClosure()(), 3);
  eq(targetMaker()()(), undefined); eq(new targetMaker()()(), targetMaker);
  var Factory = derivedFactory(); var made = new Factory(i); eq(made.self(), made); eq(made.n, i);
  var d = new Derived(i); eq(d.self(), d); eq(d.nested(), d); eq(d.readSuper(), i);
  throws(d.init, ReferenceError); d.bump(); eq(d.n, i + 1);
  checkAsync(i);
  var direct = new Direct(i); eq(direct.self(), direct); eq(direct.field, 8);
  var param = new Param(i); eq(param.self(), param);
  if (!saved) saved = d;
}
eq(saved.self(), saved); eq(saved.readSuper(), 1); eq(events, 'ffffffff');
print('oxc native body context ok');
