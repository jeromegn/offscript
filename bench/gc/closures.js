// Closures over loop variables, called once and dropped, plus a kept table.
var N = 1000000;
(function () {
  function adder(k) { return function (x) { return x + k; }; }
  var table = [];
  for (var i = 0; i < 256; i++) table.push(adder(i));
  var sum = 0;
  for (var i = 0; i < N; i++) {
    var f = adder(i & 255);
    table[i & 255] = f;
    sum += f(1) + table[(i * 3) & 255](2);
  }
  console.log(sum);
})();
