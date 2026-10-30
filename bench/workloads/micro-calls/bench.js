function add(a, b) { return a + b; }
function withDefaults(a, b = 2, c = 3) { return a + b + c; }
function rest(...xs) { return xs.length; }
function fib(n) { return n < 2 ? n : fib(n - 1) + fib(n - 2); }
function makeCounter() { var c = 0; return function () { return ++c; }; }
function Point(x, y) { this.x = x; this.y = y; }
Point.prototype.len2 = function () { return this.x * this.x + this.y * this.y; };
class Vec { constructor(x, y) { this.x = x; this.y = y; } dot(o) { return this.x * o.x + this.y * o.y; } }
var __bench = {
  run: function () {
    var s = 0, counter = makeCounter(), p = new Point(3, 4), v = new Vec(1, 2), w = new Vec(3, 4);
    for (var i = 0; i < 8000; i++) {
      s += add(i, 1) + withDefaults(i) + rest(i, i, i) + counter() + p.len2() + v.dot(w);
      s += add.call(null, i, 2) + add.apply(null, [i, 3]);
    }
    return s + fib(17);
  },
  check: function (v) { return String(v); }
};
