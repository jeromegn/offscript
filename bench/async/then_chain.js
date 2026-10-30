// Promise.resolve().then chain: each link is one reaction and one child promise.
var N = 20000;
(function () {
  var T0 = Date.now();
  var p = Promise.resolve(0);
  for (var i = 0; i < N; i++) p = p.then(function (v) { return v + 1; });
  p.then(function (v) { console.log(v, Date.now() - T0); });
})();
