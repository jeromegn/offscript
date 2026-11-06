function nativeChains() {
  var object = { value: 7, method(extra) { return this.value + extra; } };
  if ((object?.method)(2) !== 9 || (object?.method)?.(3) !== 10) throw Error('grouped receiver');
  if (object.method?.(...[4]) !== 11) throw Error('optional spread');
  var count = 0, missing = null;
  if (missing?.[count++]?.(count++) !== undefined || count !== 0) throw Error('short circuit');
  if (delete missing?.[count++] !== true || count !== 0) throw Error('delete short circuit');
  var reads = 0, target = { get field() { reads++; return 1; } };
  if (!(delete target?.field) || reads !== 0 || 'field' in target) throw Error('delete reference');
  var parent = { object };
  if (parent?.object.method(5) !== 12) throw Error('nested member receiver');
  var exact = function (a, b) { this.sum = a + b; };
  if (new exact(...[2, 3]).sum !== 5) throw Error('spread construct');
}
for (var i = 0; i < 4; i++) nativeChains();
function* suspendedChain(object) { return object?.[yield 'key']?.(...(yield 'args')); }
for (var j = 0; j < 4; j++) {
  var iterator = suspendedChain({ value: 8, method(extra) { return this.value + extra; } });
  if (iterator.next().value !== 'key' || iterator.next('method').value !== 'args' || iterator.next([2]).value !== 10) throw Error('suspended chain');
}
print('native chains ok');
