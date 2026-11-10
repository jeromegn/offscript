// Methods read from Arrays (push, pop, ...) through a site's holder
// record, and Array.isArray as a call-site intrinsic.
function show(label, value) { console.log(label + ': ' + JSON.stringify(value)); }
function use(a) { a.push(1); a.push(2); return [a.pop(), a.length]; }
var plain = [];
show('plain', [use(plain), use(plain), use([9])]);
var own = [1]; own.push = function (v) { return 'own push ' + v; };
show('own method', [own.push(3), use([0])]);
var originalPush = Array.prototype.push;
Array.prototype.push = function (v) { return 'patched ' + v; };
show('patched', [[].push(1), use([0])]);
Array.prototype.push = originalPush;
show('restored', use([]));
var sub = Object.setPrototypeOf([], { push: function () { return 'other proto'; }, pop: function () { return 'p'; } });
show('other prototype', [sub.push(1), sub.pop()]);
Object.defineProperty(Array.prototype, 'pop', { configurable: true, writable: true, value: function () { return 'redefined'; } });
show('redefined', [[1].pop(), use([1])]);
delete Array.prototype.pop;
try { [1].pop(); show('deleted', 'no error'); } catch (e) { show('deleted', e.constructor.name); }
Array.prototype.pop = function () { return originalPush === originalPush; };
class MyArray extends Array {}
var mine = new MyArray(); mine.push(5);
show('subclass', [mine.length, mine.pop(), Array.isArray(mine)]);
show('isArray', [Array.isArray([]), Array.isArray({}), Array.isArray('a'), Array.isArray(null), Array.isArray(undefined),
  Array.isArray(Array.prototype), Array.isArray(new Proxy([], {})), Array.isArray(new Proxy({}, {})), Array.isArray(function () {}),
  Array.isArray({ length: 0 }), Array.isArray(new Uint8Array(2))]);
var revocable = Proxy.revocable([], {}); revocable.revoke();
try { Array.isArray(revocable.proxy); show('revoked', 'no error'); } catch (e) { show('revoked', e.constructor.name); }
var isArray = Array.isArray; Array.isArray = function () { return 'patched'; };
show('patched isArray', [Array.isArray([]), isArray([])]);
