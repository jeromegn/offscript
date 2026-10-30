// A large retained tree (about 1 M objects) with small-object churn, like splay.
var N = 3000000;
(function () {
  function build(depth) {
    if (depth == 0) return { value: depth, text: 'leaf' };
    return { left: build(depth - 1), right: build(depth - 1) };
  }
  var roots = [];
  for (var i = 0; i < 8; i++) roots.push(build(16));
  var sum = 0;
  for (var i = 0; i < N; i++) {
    var o = { a: i, b: [i] };
    sum += o.b[0] & 7;
  }
  console.log(sum, roots.length);
})();
