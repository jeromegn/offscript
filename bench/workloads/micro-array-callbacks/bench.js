var data;
var __bench = {
  setup: function () { data = []; for (var i = 0; i < 2000; i++) data.push((i * 7919) % 1009); },
  run: function () {
    var s = 0;
    for (var r = 0; r < 3; r++) {
      var m = data.map(function (x) { return x * 2; });
      var f = m.filter(function (x) { return x % 3 === 0; });
      f.forEach(function (x) { s += x; });
      s += data.reduce(function (a, b) { return a + b; }, 0);
      s += data.some(function (x) { return x === 1008; }) ? 1 : 0;
      s += data.find(function (x) { return x > 1000; });
      s += data.slice().sort(function (a, b) { return a - b; })[100];
    }
    return s;
  },
  check: function (v) { return String(v); }
};
