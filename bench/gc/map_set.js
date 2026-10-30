// Map and Set churn: inserts, overwrites and deletes over bounded key sets.
var N = 400000;
(function () {
  var map = new Map();
  var set = new Set();
  var sum = 0;
  for (var i = 0; i < N; i++) {
    map.set('k' + (i % 5000), { v: i });
    set.add(i % 3000);
    if (i % 3 == 0) map.delete('k' + ((i * 7) % 5000));
    if (i % 5 == 0) set.delete((i * 11) % 3000);
    sum += map.size + set.size;
  }
  console.log(sum);
})();
