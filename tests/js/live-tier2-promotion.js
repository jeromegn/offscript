// Tier 2 can clone sixth and promote the scalar entry of eighth. Both
// wide calls must still use their vector entries to see the rest arguments.
function sixth(...args) {
  return args[5];
}

function eighth(obj, ...rest) {
  var a = obj.a;
  var b = obj.b;
  return a + ":" + b + ":" + rest[6];
}

function invokeWide(obj, small, large) {
  var a = obj.a;
  var b = obj.b;
  var x = small(obj, 2, 3, 4, 5, 6);
  var y = large(obj, 2, 3, 4, 5, 6, 7, 8);
  return a + ":" + b + ":" + x + ":" + y;
}

function readAcross(a, b) {
  var x = a.x;
  var y = b.y;
  var z = a.z;
  var k = a.k;
  return x + ":" + y + ":" + z + ":" + k;
}

function probePromotion() {
  var out;
  for (var i = 0; i < 80; ++i) {
    var obj = i % 2 ? { a: 1, b: 2 } : { b: 2, a: 1 };
    out = eighth(obj) + "|" + invokeWide(obj, sixth, eighth);
    out += "|" + readAcross({ x: 1, z: 3, k: 4 }, { y: 2 });
  }
  var target = { x: 1, z: 3, k: 4 };
  // A miss on other.y can invalidate the cached offsets for target.
  var other = {
    get y() {
      delete target.z;
      Object.defineProperty(target, "z", { get: function () { return 9; } });
      return 2;
    }
  };
  return out + "|" + readAcross(target, other);
}

if (probePromotion() !== "1:2:undefined|1:2:6:1:2:8|1:2:3:4|1:2:9:4") {
  throw new Error("incorrect rest arguments or stale property read");
}
