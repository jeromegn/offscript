// for-of over arrays, generators and Map entries: iterator result objects.
var N = 300;
(function () {
  var values = [];
  for (var i = 0; i < 2000; i++) values.push(i);
  var map = new Map();
  for (var i = 0; i < 500; i++) map.set(i, i * 2);
  function* evens(limit) { for (var i = 0; i < limit; i += 2) yield i; }
  var sum = 0;
  for (var round = 0; round < N; round++) {
    for (var v of values) sum += v;
    for (var e of evens(2000)) sum += e;
    for (var [k, w] of map) sum += k + w;
  }
  console.log(sum);
})();
