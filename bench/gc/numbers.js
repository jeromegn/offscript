// Floating-point accumulators stored in object fields and arrays.
var N = 2000000;
(function () {
  var p = { x: 0.5, y: 0.25 };
  var a = [0.5, 1.5, 2.5, 3.5];
  for (var i = 0; i < N; i++) {
    p.x = p.x * 0.999 + 0.1;
    p.y += p.x / 3;
    a[i & 3] = a[(i + 1) & 3] * 0.5 + 0.25;
  }
  console.log(Math.round(p.x * 1000), Math.round(p.y), Math.round(a[0] * 1000));
})();
