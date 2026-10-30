function A(x) { this.x = x; this.y = 1; }
function B(x) { this.y = 2; this.x = x; this.z = 3; }
function C(x) { this.x = x; this.w = 0; this.y = 3; this.z = 4; }
A.prototype.get = function () { return this.x; };
var base = { inherited: 7 };
var child = Object.create(Object.create(base));
var __bench = {
  setup: function () {
    this.mono = []; this.poly = [];
    for (var i = 0; i < 200; i++) { this.mono.push(new A(i)); this.poly.push(i % 3 === 0 ? new A(i) : i % 3 === 1 ? new B(i) : new C(i)); }
  },
  run: function () {
    var s = 0, mono = this.mono, poly = this.poly, keys = ['x', 'y'];
    for (var r = 0; r < 100; r++) {
      for (var i = 0; i < 200; i++) {
        var a = mono[i]; a.x = a.x + 1; s += a.x + a.y + a.get();
        var p = poly[i]; s += p.x + p.y; p.y = s & 7;
        s += child.inherited;
        s += a[keys[i & 1]];
      }
    }
    return s;
  },
  check: function (v) { return String(v); }
};
