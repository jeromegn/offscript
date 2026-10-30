// FinalizationRegistry runs cleanup callbacks as jobs, after the collector has
// found registered targets unreachable. JAWSM.collectGarbage forces a collection.
function check(value, label) { if (!value) throw new Error(label); }

var calls = [], order = [];
var registry = new FinalizationRegistry(function (held) { calls.push(held); order.push('registry'); });
var other = new FinalizationRegistry(function (held) { calls.push('other:' + held); order.push('other'); });
var droppedToken = {}, keptToken = {};
var survivor = {};
var heldObject = { id: 7 };

(function register() {
  for (var i = 0; i < 10; i++) check(registry.register({ i: i }, 'a' + i) === undefined, 'register returns undefined');
  for (var i = 0; i < 4; i++) registry.register({ i: i }, 'unregistered' + i, droppedToken);
  registry.register({}, 'kept-token', keptToken);
  other.register({}, 1);
  registry.register(survivor, 'survivor');
  registry.register(Symbol('target'), 'symbol');
  registry.register(function () {}, 'function');
  registry.register([], heldObject);
  // The same target registered twice gives two cells.
  var twice = {};
  registry.register(twice, 'twice-1');
  registry.register(twice, 'twice-2');
})();

check(registry.unregister(droppedToken) === true, 'unregister removes the cells with that token');
check(registry.unregister(droppedToken) === false, 'unregister reports when nothing is left');
check(other.unregister(keptToken) === false, 'a token only unregisters cells of its own registry');
check(registry.unregister({}) === false, 'an unknown token removes nothing');

JAWSM.collectGarbage();
check(calls.length === 0, 'callbacks never run inside the job that found the targets dead');
Promise.resolve().then(function () { check(calls.length === 0, 'nor in a microtask'); });

// This registry's cell dies last, so its job runs after the others.
var last = new FinalizationRegistry(function (held) {
  var strings = calls.filter(function (call) { return typeof call === 'string'; }).sort();
  print(strings.join(' '));
  print(calls.filter(function (call) { return typeof call !== 'string'; }).length + ' object held value, same object: ' + (calls.indexOf(heldObject) >= 0));
  print('jobs: ' + order.join(','));
  print('survivor target still registered: ' + (calls.indexOf('survivor') < 0));
  // Cells are removed once cleaned: unregistering their token finds nothing.
  print('after cleanup: ' + registry.unregister(keptToken) + ' ' + registry.unregister(droppedToken));
  print('last held value: ' + held);
});
(function () { last.register({}, 'last'); })();
JAWSM.collectGarbage();
check(order.length === 0, 'still nothing during the script');
