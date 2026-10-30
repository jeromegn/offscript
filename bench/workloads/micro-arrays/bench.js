function once() {
    var a = [], s = 0, i;
    for (i = 0; i < 5000; i++) a.push((i * 7919) % 1009);
    for (i = 0; i < a.length; i++) s += a[i];
    for (var v of a) s += v & 1;
    var b = a.slice(0, 1000).sort(function (x, y) { return x - y; });
    s += b[0] + b[b.length - 1];
    for (i = 0; i < 1000; i++) a[i] = a[i + 1] + 1;
    while (a.length > 4000) a.pop();
    a.splice(10, 5, 1, 2, 3);
    var m = a.map(function (x) { return x * 2; }).filter(function (x) { return x % 3 === 0; });
    return s + m.length + a.indexOf(500);
}
var __bench = {
  run: function () { var t = 0; for (var k = 0; k < 3; k++) t += once(); return t; },
  check: function (v) { return String(v); }
};
