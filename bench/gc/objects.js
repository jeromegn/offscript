// Many short-lived small objects, with a 1,024-entry ring keeping some alive.
var N = 2000000;
(function () {
  var ring = [];
  for (var i = 0; i < 1024; i++) ring.push({ x: i, y: i, tag: 'r' });
  var sum = 0;
  for (var i = 0; i < N; i++) {
    var o = { x: i, y: i * 2, tag: 'k' };
    ring[i & 1023] = o;
    sum += o.x + ring[(i * 7) & 1023].y;
  }
  console.log(sum);
})();
