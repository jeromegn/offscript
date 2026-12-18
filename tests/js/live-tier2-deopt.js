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

// 7. 4-arg ($fs_call_scalar) specialized call-IC + shape miss + wrong arity + 3rd callee + non-callable TypeError.
function quadCombineA(a, b, c, d) {
  return (a + b) * c + d;
}

function quadCombineB(a, b, c, d) {
  return (a - b) * c + d;
}

function quadCombineC(a, b, c, d) {
  return a + b + c + d;
}

function quadShort2(a, b) {
  return a * 100 + b;
}

function quadWide5Default(a, b, c, d, e = 9) {
  return a + b + c + (d === undefined ? -10 : d) + e;
}

function runQuad4(box, fn4) {
  var x = box.x;
  var y = box.y;
  var z = box.z;
  var w = box.w;
  var absent = box.__q;
  var res = fn4(x, y, z, w);
  return String(res) + "|" + (absent === undefined ? "qmiss" : "qhit:" + String(absent));
}

var quadAcc = "";
for (var qi = 0; qi < 120; qi++) {
  var qbox =
    qi % 2 === 0
      ? { x: qi, y: 3, z: 2, w: 5 }
      : { alt: 1, x: qi, y: 3, z: 2, w: 5 };
  quadAcc = runQuad4(qbox, qi % 2 === 0 ? quadCombineA : quadCombineB);
}
console.log("quad4-warm: " + quadAcc);
console.log("quad4-shape-miss: " + runQuad4({ w: 1, z: 3, y: 4, x: 10 }, quadCombineA));
console.log(
  "quad4-wrong-arity: " +
    runQuad4({ x: 7, y: 8, z: 9, w: 10 }, quadShort2) +
    "/" +
    runQuad4({ x: 1, y: 2, z: 3, w: 4 }, quadWide5Default)
);
console.log("quad4-third-callee: " + runQuad4({ x: 5, y: 6, z: 7, w: 8 }, quadCombineC));
var quadTypeErr = false;
try {
  runQuad4({ x: 1, y: 2, z: 3, w: 4 }, "not-a-fn");
} catch (e) {
  quadTypeErr = e instanceof TypeError;
}
console.log("quad4-typeerror: " + quadTypeErr);

// 8. 5..8-arg ($fs_call_wide8 / $fs_wide_code_table) wide bodies + specialized wide call-ICs + deopts.
function wideEval6(node, a, b, c, d, e) {
  var tag = node.tag;
  var cls = node.cls;
  var wabs = node.__w;
  var sum = a + b + c + d + (e === undefined ? -100 : e);
  return (
    tag +
    ":" +
    cls +
    ":" +
    (wabs === undefined ? "wmiss" : "whit:" + String(wabs)) +
    ":" +
    String(sum)
  );
}

function wideEval8(node, a, b, c, d, e, f, g) {
  var tag = node.tag;
  var cls = node.cls;
  var wabs = node.__w;
  var fVal = f === undefined ? 50 : f;
  var gVal = g === undefined ? 60 : g;
  var sum = a + b + c + d + e + fVal + gVal;
  return (
    "W8:" +
    tag +
    ":" +
    cls +
    ":" +
    (wabs === undefined ? "wmiss" : "whit:" + String(wabs)) +
    ":" +
    String(sum)
  );
}

function wideEvalThird7(node, a, b, c, d, e, f) {
  return "W7:" + node.tag + ":" + String(a * 10 + b + c + d + e + (f === undefined ? 0 : f));
}

function narrowAtWide2(node, a) {
  return "N2:" + node.tag + ":" + String(a);
}

function dispatchWide(vnode, wideFn, step) {
  var base = vnode.base;
  var mult = vnode.mult;
  var r6 = wideFn(vnode, base, mult, step, 4, 5);
  var r8 = wideFn(vnode, base, mult, step, 4, 5, 6, 7);
  return r6 + "||" + r8;
}

var wideAcc = "";
for (var wi = 0; wi < 120; wi++) {
  var wnode =
    wi % 2 === 0
      ? { tag: "div", cls: "card", base: 10, mult: 2 }
      : { extra: true, tag: "span", cls: "pill", base: 20, mult: 3 };
  wideAcc = dispatchWide(wnode, wi % 2 === 0 ? wideEval6 : wideEval8, wi);
}
console.log("wide8-warm: " + wideAcc);
console.log(
  "wide8-shape-miss: " +
    dispatchWide({ mult: 2, base: 5, cls: "reo", tag: "sec" }, wideEval6, 1)
);

var arNode = { tag: "ar", cls: "short", base: 9, mult: 1 };
console.log(
  "wide8-wrong-arity: " +
    wideEval6(arNode, 1, 2, 3, 4) +
    "|" +
    wideEval8(arNode, 1, 2, 3, 4, 5, 6, 7, 8) +
    "|" +
    dispatchWide(arNode, narrowAtWide2, 3)
);
console.log(
  "wide8-third-callee: " +
    dispatchWide({ tag: "t3", cls: "c3", base: 3, mult: 2 }, wideEvalThird7, 1)
);

var wideTypeErr = false;
try {
  dispatchWide({ tag: "bad", cls: "err", base: 1, mult: 1 }, { notCallable: 1 }, 0);
} catch (e) {
  wideTypeErr = e instanceof TypeError;
}
console.log("wide8-typeerror: " + wideTypeErr);

Object.defineProperty(Object.prototype, "__w", {
  get: function () {
    return "wide-proto";
  },
  configurable: true,
});
console.log(
  "wide8-proto-getter: " +
    dispatchWide({ tag: "div", cls: "card", base: 4, mult: 2 }, wideEval8, 3)
);
delete Object.prototype.__w;
console.log(
  "wide8-proto-deleted: " +
    dispatchWide({ tag: "div", cls: "card", base: 4, mult: 2 }, wideEval8, 3)
);
