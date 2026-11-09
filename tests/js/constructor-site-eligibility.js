// A site's remembered constructor can bypass validation only for the same
// ordinary receiver allocation. Arguments still run before prototype lookup.
function check(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ': ' + actual);
}
function create(C, x) { return new C(x); }
function P(x) { this.x = x; this.target = new.target; }
for (var i = 0; i < 4; i++) {
  var p = create(P, i);
  check(p.x, i, 'ordinary body');
  check(p.target, P, 'ordinary target');
}
P.prototype = {tag: 'changed'};
check(create(P, 9).tag, 'changed', 'mutable prototype after cache hit');
P.prototype = null;
check(Object.getPrototypeOf(create(P, 0)), Object.prototype, 'non-object prototype');
class Base { constructor(x) { this.x = x; this.target = new.target; } }
class Derived extends Base { constructor(x) { super(x); this.derived = true; } }
check(create(Base, 3).target, Base, 'base target');
check(create(Base, 4).target, Base, 'base cache hit');
check(create(Derived, 5).derived, true, 'derived miss');
check(create(Base, 6).target, Base, 'ordinary after derived');
var bound = Base.bind(null);
check(create(bound, 7).target, Base, 'bound target');
check(create(bound, 8).x, 8, 'bound hit');
var revoked = Proxy.revocable(Base, {});
check(create(revoked.proxy, 9).target, revoked.proxy, 'proxy target');
revoked.revoke();
var threw = false;
try { create(revoked.proxy, 10); } catch (e) { threw = e instanceof TypeError; }
check(threw, true, 'revoked proxy is rechecked');
var revokedBound = Proxy.revocable(Base, {}), boundProxy = revokedBound.proxy.bind(null);
check(create(boundProxy, 11).x, 11, 'bound proxy');
revokedBound.revoke();
threw = false;
try { create(boundProxy, 12); } catch (e) { threw = e instanceof TypeError; }
check(threw, true, 'bound proxy revocation');
var effects = 0;
function effect() { effects++; return 13; }
function fail(C) { return new C(effect()); }
fail(P);
for (var bad of [() => 0, null, 7, {}]) {
  threw = false;
  try { fail(bad); } catch (e) { threw = e instanceof TypeError; }
  check(threw, true, 'invalid constructor');
}
check(effects, 5, 'argument effects before validation');
function replace() { P.prototype = {tag: 'argument'}; return 14; }
function mutate() { return new P(replace()); }
check(mutate().tag, 'argument', 'initial argument prototype mutation');
check(mutate().tag, 'argument', 'cached argument prototype mutation');
check(create(P, 15).target, P, 'ordinary after invalid values');
console.log('constructor site eligibility ok');
