// Allocation pressure alone (no explicit collection) is enough for the
// collector to find registered targets dead; their callbacks then run in jobs
// after the script, never inside it, whatever the collector did meanwhile.
var cleaned = 0, sum = 0, during = 0, previous = -1, ordered = true;
var registry = new FinalizationRegistry(function (held) {
  cleaned++; sum += held;
  if (held < previous) ordered = false;
  previous = held;
});
var count = 3000;
(function () {
  for (var i = 0; i < count; i++) registry.register({ payload: [i, i, i, i] }, i);
})();

// About 100 MB of short-lived objects: many collections on the default 8 MiB heap.
var garbage;
for (var i = 0; i < 1200000; i++) garbage = { a: i, b: [i, i], c: 'x' + i };
during = cleaned;
if (during !== 0) throw new Error('callbacks ran inside the job that allocated');

var last = new FinalizationRegistry(function () {
  // The target of nearly every cell was dropped before the pressure started; a
  // value or two may still be reachable from the runtime's own call buffers.
  print('cleaned at least ' + (count - 8) + ': ' + (cleaned >= count - 8));
  print('callbacks ran in registration order, though cells and slots were reused: ' + ordered);
  print('sum matches the cells cleaned: ' + (sum <= count * (count - 1) / 2 && sum >= (count - 8) * (count - 9) / 2));
});
(function () { last.register({}, 'last'); })();
for (var i = 0; i < 400000; i++) garbage = { a: i, b: [i] };
