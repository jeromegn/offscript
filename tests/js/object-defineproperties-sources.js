function check(value, label) { if (!value) throw new Error(label); }
// Object.defineProperties reads its source through [[OwnPropertyKeys]] and
// [[GetOwnProperty]], so proxies and symbol keys work, and only enumerable
// own keys define properties.
var fromProxy = Object.defineProperties({}, new Proxy({ foo: { value: 2, enumerable: true } }, {}));
check(fromProxy.foo === 2, 'proxy property source');
var sym = Symbol('s');
var source = {};
source[sym] = { value: 7, enumerable: true };
source.a = { value: 3, enumerable: true };
var target = Object.defineProperties({}, source);
check(target[sym] === 7 && target.a === 3, 'symbol keys');
var hidden = Object.defineProperty({}, 'h', { value: { value: 1 }, enumerable: false });
check(!Object.prototype.hasOwnProperty.call(Object.defineProperties({}, hidden), 'h'), 'non-enumerable source key');
var threw = false;
try { Object.defineProperties({}, null); } catch (error) { threw = error instanceof TypeError; }
check(threw, 'null properties throws TypeError');
threw = false;
try { Object.defineProperties({}, undefined); } catch (error) { threw = error instanceof TypeError; }
check(threw, 'undefined properties throws TypeError');
var created = Object.create({ p: 1 }, { q: { value: 5, enumerable: true } });
check(created.q === 5 && created.p === 1, 'create with properties');
check(Object.getPrototypeOf(Object.create(null)) === null, 'create without properties');
