var __bench = {
  run: function () {
    var s = 0, q = [], i;
    for (i = 0; i < 800; i++) q.push(i);
    while (q.length) s += q.shift();
    for (i = 0; i < 600; i++) q.unshift(i);
    while (q.length > 300) q.splice(0, 1);
    for (i = 0; i < 100; i++) q.splice(10, 2, i, i + 1, i + 2);
    return s + q.length;
  },
  check: function (v) { return String(v); }
};
