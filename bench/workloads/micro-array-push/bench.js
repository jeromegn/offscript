function fill(n) { var a = []; for (var i = 0; i < n; i++) a.push(i); return a; }
var __bench = {
  run: function () {
    var s = 0;
    for (var r = 0; r < 4; r++) {
      var a = fill(5000);
      s += a.length;
      while (a.length > 2500) s += a.pop();
    }
    return s;
  },
  check: function (v) { return String(v); }
};
