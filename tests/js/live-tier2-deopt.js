// Adversarial soundness & deoptimization regression for polymorphic/monomorphic
// property reads, negative-absence proofs (`undefined` vs `null`), hoisted
// receiver `$values` across calls, and dynamic call-target specialization.

function addPair(x, y) {
  return x + y;
}

function mulPair(x, y) {
  return x * y;
}

function subPair(x, y) {
  return x - y;
}

function inspectNode(node, opts, fn) {
  // Multiple reads on `node` and `opts`, including negative-absence reads
  // (`node.__c`, `opts.hook`), split numeric arithmetic, dynamic `fn(...)`,
  // and post-call reads (`node.after`) that must observe shape transitions
  // performed inside `fn`.
  var t = node.a;
  var p = node.b;
  var c = node.c;
  var absent = node.__c;
  var nul = node.nul;
  var hook = opts.hook;
  var computed = fn(t, p, node);
  var after = node.after;
  if (hook !== undefined) {
    computed = hook(computed, c);
  }
  return (
    String(computed) +
    "|" +
    String(c) +
    "|" +
    (absent === undefined ? "undef" : "val:" + String(absent)) +
    "|" +
    (nul === null ? "null" : "not-null:" + String(nul)) +
    "|" +
    String(after)
  );
}

var baseOpts = { mode: 1 };
var acc = "";
for (var i = 0; i < 120; i++) {
  var item = { a: i, b: 10, c: "ok", nul: null, after: "orig" };
  acc = inspectNode(item, baseOpts, i % 2 === 0 ? addPair : mulPair);
}
console.log("warm: " + acc);

// 1. Sudden shape order change (`{ after, b, a, c, nul }` has a distinct shape_id & slot mapping).
console.log(
  "reordered: " +
    inspectNode(
      { after: "reo", b: 7, a: 30, c: "flip", nul: null },
      baseOpts,
      addPair
    )
);

// 2. `delete obj.a` transitions shape / removes property -> `undefined + 10` = `NaN`.
var deleted = { a: 50, b: 10, c: "del", nul: null, after: "post" };
delete deleted.a;
console.log("deleted: " + inspectNode(deleted, baseOpts, addPair));

// 3. `Object.defineProperty` accessor getter on `obj.a`.
var getterHits = 0;
var withGetter = { a: 1, b: 20, c: "get", nul: null, after: "gpost" };
Object.defineProperty(withGetter, "a", {
  get: function () {
    getterHits++;
    return 99;
  },
  configurable: true,
});
console.log(
  "getter: " + inspectNode(withGetter, baseOpts, addPair) + " hits=" + getterHits
);

// 4. Callee mutates receiver shape mid-function (`delete target.a; target.extra = 1; target.after = ...`)
//    before `node.after` is read after `fn(t, p, node)`!
function mutatingPair(x, y, target) {
  delete target.a;
  target.extra = 999;
  Object.defineProperty(target, "after", {
    get: function () {
      return "mutated-getter";
    },
    configurable: true,
  });
  return x + y;
}
console.log(
  "mid-call-shape-transition: " +
    inspectNode(
      { a: 12, b: 30, c: "mid", nul: null, after: "orig" },
      baseOpts,
      mutatingPair
    )
);

// 5. Third dynamic call target (`subPair`) + non-callable `TypeError` fallback.
console.log(
  "third-callee: " +
    inspectNode(
      { a: 25, b: 8, c: "sub", nul: null, after: "s" },
      baseOpts,
      subPair
    )
);
var caughtTypeErr = false;
try {
  inspectNode({ a: 1, b: 2, c: "bad", nul: null, after: "b" }, baseOpts, 12345);
} catch (e) {
  caughtTypeErr = e instanceof TypeError;
}
console.log("non-callable-typeerror: " + caughtTypeErr);

// 6. Prototype mutation (`Object.prototype.__c` getter -> `$fs_watch_epoch` bump!).
Object.defineProperty(Object.prototype, "__c", {
  get: function () {
    return "from-proto";
  },
  configurable: true,
});
console.log(
  "proto-getter: " +
    inspectNode(
      { a: 4, b: 5, c: "watched", nul: null, after: "w" },
      baseOpts,
      addPair
    )
);
delete Object.prototype.__c;
console.log(
  "proto-deleted: " +
    inspectNode(
      { a: 4, b: 5, c: "restored", nul: null, after: "r" },
      baseOpts,
      addPair
    )
);
