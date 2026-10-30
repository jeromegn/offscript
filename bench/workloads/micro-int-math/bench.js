function mathLoop(n) {
  var x = 12345, sum = 0, f = 0.5;
  for (var i = 0; i < n; i++) {
    x ^= x << 13; x ^= x >>> 17; x ^= x << 5;
    sum = (sum + (x >>> 0) % 1000) | 0;
    sum += i % 7 + ((i * 31) & 255) + Math.floor(i / 3);
    f = f * 1.0000001 + (i & 3) * 0.25;
  }
  return sum + Math.round(f);
}
var __bench = {
  run: function () { return mathLoop(20000); },
  check: function (v) { return String(v); }
};
