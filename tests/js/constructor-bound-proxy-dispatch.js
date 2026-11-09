function check(value, label) { if (!value) throw new Error(label); }
var targets = [], values = [];
function Base(value) { this.value = value; this.target = new.target; }
var prefix = Base.bind({ ignored: true }, 11);
var proxy = new Proxy(prefix, {
  construct: function(target, args, newTarget) {
    targets.push(newTarget);
    values.push(args.length);
    return Reflect.construct(target, args, newTarget);
  }
});
var boundProxy = proxy.bind(null, 22).bind(null, 33);
for (var i = 0; i < 8; i++) {
  var selected = i % 2 ? boundProxy : proxy;
  var result = new selected(44);
  check(result.value === 11, 'prefix order');
  check(result.target === proxy && targets[i] === proxy, 'bound new.target substitution');
  check(values[i] === (i % 2 ? 3 : 1), 'trap arguments');
}
class Derived extends Base { constructor(value) { super(value); this.derived = true; } }
var proxyDerived = new Proxy(Derived, {});
var boundDerived = proxyDerived.bind(null, 55).bind(null);
var derived = new boundDerived();
check(derived.value === 55 && derived.derived, 'bound proxy derived receiver');
check(derived instanceof Derived && derived instanceof Base, 'derived prototype');
check(derived.target === proxyDerived, 'derived new.target');
var revoked = Proxy.revocable(Base.bind(null), {});
var boundRevoked = revoked.proxy.bind(null);
revoked.revoke();
var threw = false;
try { new boundRevoked(); } catch (error) { threw = error instanceof TypeError; }
check(threw, 'revoked bound proxy');
check(new Base(66).value === 66, 'ordinary path after throw');
print('constructor bound proxy dispatch ok');
