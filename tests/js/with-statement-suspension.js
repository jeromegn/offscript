// with statements in generators and async functions: the object
// environment survives suspension, and closures created there keep it.
function same(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ": " + String(actual) + " !== " + String(expected));
}
var o = { x: 1 };
var x = "global";
function* generator() {
  with (o) {
    yield x;
    x = 2;
    yield x;
    var inner = function () { return x; };
  }
  yield x + ":" + inner();
}
var out = [];
for (var value of generator()) out.push(value);
same(out.join(), "1,2,global:2", "generator");

function* delegating() {
  with ({ y: "with y" }) { yield* [y]; yield y; }
}
same([...delegating()].join(), "with y,with y", "yield* inside with");

var asyncObject = { z: 1 };
async function asynchronous() {
  with (asyncObject) {
    await null;
    z += 10;
    var after = await Promise.resolve(z);
    return after + ":" + z;
  }
}
var arrowScope = { w: "arrow" };
var arrow;
with (arrowScope) {
  arrow = async () => { await null; return w; };
}
Promise.all([asynchronous(), arrow()]).then(function (results) {
  same(results[0], "11:11", "async function");
  same(asyncObject.z, 11, "async write");
  same(results[1], "arrow", "async arrow");
  print("with suspension ok");
});
