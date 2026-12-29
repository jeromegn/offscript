function assert(cond, msg) {
  if (!cond) {
    throw new Error("Assertion failed: " + msg);
  }
}

function assertArrayEq(actual, expected, msg) {
  assert(Array.isArray(actual), msg + " (not array)");
  assert(
    actual.length === expected.length,
    msg + " (len " + actual.length + " !== " + expected.length + ")",
  );
  for (let i = 0; i < expected.length; i++) {
    assert(
      actual[i] === expected[i],
      msg + " [" + i + "]: " + actual[i] + " !== " + expected[i],
    );
  }
}

// 1. Negated character classes [^...], escapes (\D, \W, \S), Unicode, flags, sticky/global lastIndex
function testNegatedClasses() {
  const segs = "/api/v2/users/café/🚀/profile".match(/[^/]+/g);
  assertArrayEq(segs, ["api", "v2", "users", "café", "🚀", "profile"], "negated slash non-ascii");

  const baseRx = /^[^?#]*/;
  assert(
    baseRx.exec("https://example.com/a/b?x=1&y=2#frag")[0] === "https://example.com/a/b",
    "url base before query",
  );
  assert(baseRx.exec("?only=query")[0] === "", "url empty base");
  assert(baseRx.exec("#hash")[0] === "", "url empty base before hash");

  // Negated whitespace + semicolon across ASCII, CRLF, LS/PS, NBSP
  const tokens = "a=1; b=2;\r\nc=3\td=4\u2028e=5\u2029f=6\u00a0g=café".match(/[^\s;]+/g);
  assertArrayEq(
    tokens,
    ["a=1", "b=2", "c=3", "d=4", "e=5", "f=6", "g=café"],
    "negated whitespace + non-ascii space",
  );

  // Unlike `.`, negated character classes match line terminators
  assert(/^[^x]+$/.test("line1\r\nline2\u2028line3\u2029line4") === true, "negated matches newlines");
  assert(/^[^x]+$/.test("line1\nx\nline2") === false, "negated stops on excluded char");

  assertArrayEq(
    "k1=v1&k2=café&k3=🚀".match(/[^=&]+/g),
    ["k1", "v1", "k2", "café", "k3", "🚀"],
    "query key-value negated",
  );

  // Literal caret after negation: [^^a]+ excludes '^' and 'a'
  assertArrayEq("a^bc^ade".match(/[^^a]+/g), ["bc", "de"], "negated caret literal");

  // Negated escapes \D, \W, \S
  assertArrayEq("12ab34café56".match(/\D+/g), ["ab", "café"], "\\D+");
  assertArrayEq("foo_12::bar-café".match(/\W+/g), ["::", "-", "é"], "\\W+");
  assertArrayEq("  hi\t\ncafé\u00a0🚀 ".match(/\S+/g), ["hi", "café", "🚀"], "\\S+");

  // Surrogate pairs under no-flag (UTF-16 code units) vs /u and /v (code points)
  const nonU = /[^a]/.exec("🚀");
  assert(nonU[0].length === 1 && nonU[0].charCodeAt(0) === 0xd83d, "non-u surrogate lead unit");
  const withU = /[^a]/u.exec("🚀");
  assert(withU[0] === "🚀" && withU[0].length === 2, "/u surrogate code point");
  const withV = /[^a]/v.exec("🚀");
  assert(withV[0] === "🚀" && withV[0].length === 2, "/v surrogate code point");
  assert(/^[^a]$/.test("🚀") === false, "non-u single negated unit rejects astral pair");
  assert(/^[^a]$/u.test("🚀") === true, "/u single negated atom matches astral pair");
  assert(/^[^a]$/v.test("🚀") === true, "/v single negated atom matches astral pair");

  // /i case-folding before negation
  assert(/[^a-f]+/i.exec("ABCDEFxyz123")[0] === "xyz123", "/i range negated");
  assert(/[^A]+/i.exec("aaaBBBccc")[0] === "BBBccc", "/i single char negated");

  // Sticky /y and global /g lastIndex updates
  const ry = /[^/]+/y;
  ry.lastIndex = 1;
  assert(ry.exec("/ab/cd")[0] === "ab" && ry.lastIndex === 3, "sticky hit updates lastIndex");
  assert(ry.exec("/ab/cd") === null && ry.lastIndex === 0, "sticky miss resets lastIndex");

  const rg = /[^/]+/g;
  rg.lastIndex = 4;
  assert(rg.exec("/ab/cd/ef")[0] === "cd" && rg.lastIndex === 6, "global hit from offset");

  // Hot loop exercise
  let count = 0;
  for (let i = 0; i < 300; i++) {
    const u = "/api/items/" + i + "?page=1#top";
    const b = baseRx.exec(u)[0];
    const parts = b.match(/[^/]+/g);
    count += parts.length;
  }
  assert(count === 900, "negated hot loop count");
  console.log("regexp-negated: ok");
}

// 2. Multi-atom sequences, quantifiers, ^/$ anchors (/m vs non-/m), single-char alternations
function testSequencesAndAlternations() {
  const routeRx = /^\/api\/greet\/?$/;
  assert(routeRx.test("/api/greet") === true, "route exact");
  assert(routeRx.test("/api/greet/") === true, "route trailing slash");
  assert(routeRx.test("/api/greet//") === false, "route double slash");
  assert(routeRx.test("/api/greet/extra") === false, "route extra segment");
  assert(routeRx.test("x/api/greet") === false, "route prefix");

  assert(/^\//.test("/home") === true && /^\//.test("home/") === false, "leading slash anchor");
  assert(/\/$/.test("home/") === true && /\/$/.test("/home") === false, "trailing slash anchor");
  assert(/\.json$/i.test("package.JSON") === true && /\.json$/i.test("package.json.bak") === false, "ext anchor /i");

  // Multiline vs non-multiline anchors
  assert(/^bar/.test("foo\nbar") === false, "^ without /m");
  assert(/^bar/m.test("foo\nbar") === true, "^ with /m");
  assert(/foo$/.test("foo\nbar") === false, "$ without /m");
  assert(/foo$/m.test("foo\nbar") === true, "$ with /m");

  // Global ^ with non-zero lastIndex must fail and reset lastIndex to 0
  const gStart = /^api/g;
  gStart.lastIndex = 1;
  assert(gStart.exec("/api") === null && gStart.lastIndex === 0, "global ^ at lastIndex > 0");

  // Fixed {n} quantifiers + sequence
  const dateRx = /^[0-9]{4}-[0-9]{2}-[0-9]{2}$/;
  assert(dateRx.test("2026-12-28") === true, "date match");
  assert(dateRx.test("2026-2-28") === false, "date short month");

  // Single-char alternation across .test, .exec, /d indices, match, replace, split, search
  const htmlSpecial = /&|<|>|"|'/;
  const htmlSpecialG = /&|<|>|"|'/g;
  assert(htmlSpecial.test("a < b") === true && htmlSpecial.test("plain text") === false, "alt test");

  const ex = htmlSpecial.exec("hi & bye");
  assert(ex[0] === "&" && ex.index === 3, "alt exec");

  const dMatch = /(?:&|<|>)/d.exec("x<y");
  assert(dMatch[0] === "<" && dMatch.indices[0][0] === 1 && dMatch.indices[0][1] === 2, "alt /d indices");

  assertArrayEq(
    'a&b<c>d"e\'f'.match(htmlSpecialG),
    ["&", "<", ">", '"', "'"],
    "alt match global",
  );

  const escMap = { "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" };
  const escapedAscii = '<div class="x">Tom & \'Jerry\'</div>'.replace(htmlSpecialG, (m) => escMap[m]);
  assert(
    escapedAscii === "&lt;div class=&quot;x&quot;&gt;Tom &amp; &#39;Jerry&#39;&lt;/div&gt;",
    "alt replace callback ascii",
  );
  const escapedUnicode = "<span>café & 🚀</span>".replace(htmlSpecialG, "[$&]");
  assert(escapedUnicode === "[<]span[>]café [&] 🚀[<]/span[>]", "alt replace string unicode");

  assertArrayEq("a&b<c>d".split(/&|<|>/), ["a", "b", "c", "d"], "alt split");
  assertArrayEq("aba".split(/a*/), ["", "b", ""], "empty-match split a*");
  assertArrayEq("aba".split(/b*/), ["a", "a"], "empty-match split b*");
  assert("hello 'world'".search(htmlSpecial) === 6, "alt search hit");
  assert("clean".search(htmlSpecial) === -1, "alt search miss");

  let totalLen = 0;
  for (let i = 0; i < 300; i++) {
    const html = '<p id="' + i + '">a & b < c</p>';
    totalLen += html.replace(htmlSpecialG, (m) => escMap[m]).length;
    if (routeRx.test(i & 1 ? "/api/greet/" : "/api/greet")) {
      totalLen += 1;
    }
  }
  assert(totalLen === 16390, "sequences hot loop totalLen=" + totalLen);
  console.log("regexp-sequences: ok");
}

// 3. 3-way and 4-way polymorphic closure/method/array calls + non-plain fallbacks
function polyA(x, y) {
  return x + y + 1;
}
function polyB(x, y) {
  return x * 2 + y;
}
const polyC = (x, y) => x - y + 5;
function polyD(x, y) {
  "use strict";
  return (this === undefined ? 10 : 999) + x + y;
}

class Worker0 {
  run(v) {
    return v + 1;
  }
}
class Worker1 {
  run(v) {
    return v * 2;
  }
}
class Worker2 {
  run(v) {
    return v + 3;
  }
}
class Worker3 {
  run(v) {
    return v - 1;
  }
}

function dispatchHigherOrder(fn, x, y) {
  return fn(x, y);
}

function testPolymorphicCalls() {
  // 3-way branching local
  let sum3 = 0;
  for (let i = 0; i < 360; i++) {
    let fn;
    const m = i % 3;
    if (m === 0) fn = polyA;
    else if (m === 1) fn = polyB;
    else fn = polyC;
    sum3 += fn(i, 3);
  }
  assert(sum3 === 87240, "3-way branch poly sum3=" + sum3);

  // 4-way branching local + array table + 4-class method + higher-order parameter dispatch
  const table4 = [polyA, polyB, polyC, polyD];
  const workers = [new Worker0(), new Worker1(), new Worker2(), new Worker3()];
  let sum4 = 0;
  let sumArr = 0;
  let sumMeth = 0;
  let sumHO = 0;
  for (let i = 0; i < 400; i++) {
    let fn;
    switch (i & 3) {
      case 0:
        fn = polyA;
        break;
      case 1:
        fn = polyB;
        break;
      case 2:
        fn = polyC;
        break;
      default:
        fn = polyD;
        break;
    }
    sum4 += fn(i, 2);
    sumArr += table4[i & 3](i, 2);
    sumMeth += workers[i & 3].run(i);
    sumHO += dispatchHigherOrder(table4[i & 3], i, 2);
  }
  assert(sum4 === 101700, "4-way switch sum4=" + sum4);
  assert(sumArr === 200600, "4-way array receiver semantics sumArr=" + sumArr);
  assert(sumHO === 101700, "4-way higher-order sumHO=" + sumHO);
  assert(sumMeth === 100000, "4-way method sumMeth=" + sumMeth);

  // Mixed sloppy receiver, strict receiver, lexical-this arrow, bound function, Proxy callable, class constructor TypeError, and optional cross-realm
  function sloppyThis(x) {
    return (this === globalThis ? 100 : -100) + x;
  }
  function strictThis(x) {
    "use strict";
    return (this === undefined ? 200 : -200) + x;
  }
  const lexicalOwner = {
    base: 300,
    makeArrow() {
      return (x) => this.base + x;
    },
  };
  const arrowThis = lexicalOwner.makeArrow();
  const boundFn = function (preset, x) {
    return this.tag + preset + x;
  }.bind({ tag: 400 }, 5);
  let proxyHits = 0;
  const proxyFn = new Proxy(
    function (x) {
      return 500 + x;
    },
    {
      apply(target, thisArg, args) {
        proxyHits++;
        return Reflect.apply(target, thisArg, [args[0] + 7]);
      },
    },
  );
  class MustUseNew {
    constructor(x) {
      this.x = x;
    }
  }

  const mixed = [sloppyThis, strictThis, arrowThis, boundFn, proxyFn];
  let mixedSum = 0;
  for (let i = 0; i < 250; i++) {
    mixedSum += dispatchHigherOrder(mixed[i % 5], i, 0);
  }
  assert(proxyHits === 50, "proxy apply hits=" + proxyHits);
  assert(mixedSum === 106725, "mixed callables sum=" + mixedSum);

  let ctorThrew = false;
  try {
    dispatchHigherOrder(MustUseNew, 1, 2);
  } catch (e) {
    ctorThrew = e instanceof TypeError;
  }
  assert(ctorThrew === true, "class constructor without new must throw TypeError");

  if (typeof require === "function") {
    try {
      const vm = require("node:vm");
      const foreignFn = vm.runInNewContext("(function(x) { return (this === globalThis ? 1000 : 0) + x; })");
      assert(foreignFn !== sloppyThis, "foreign fn distinct");
      let foreignSum = 0;
      for (let i = 0; i < 20; i++) {
        foreignSum += dispatchHigherOrder(i & 1 ? foreignFn : sloppyThis, 5, 0);
      }
      assert(foreignSum === 11100, "cross-realm dispatch sum=" + foreignSum);
    } catch (_) {}
  }

  console.log("poly-calls: ok");
}

// 4. Unboxed numeric call & return chains + special IEEE-754 values + non-number deopt
function innerCalc(x) {
  return x * 1.5 + 0.5;
}
function outerCalc(a, b) {
  return a + b * 0.5;
}
function step1(x) {
  return x + 2.25;
}
function step2(x) {
  return x * 2.0;
}
function step3(a, b) {
  return a - b * 0.25;
}
function keepSign(x) {
  return x * 1.0;
}
function combineSpecial(a, b) {
  return a + b;
}

function runChainedLoop(n, injectAt, injectedVal) {
  let acc = 1.0;
  for (let i = 0; i < n; i++) {
    const input = i === injectAt ? injectedVal : i + 0.25;
    acc = outerCalc(innerCalc(input), acc);
  }
  return acc;
}

function addInner(x) {
  return x + 1;
}
function addOuter(a, b) {
  return a + b;
}

function runAddChainedLoop(n, injectAt, injectedVal) {
  let acc = 0;
  for (let i = 0; i < n; i++) {
    const input = i === injectAt ? injectedVal : i;
    acc = addOuter(addInner(input), acc);
  }
  return acc;
}

function testUnboxedNumericChains() {
  // Warmed pure numeric chained call loop
  const pureRes = runChainedLoop(400, -1, 0);
  assert(Math.abs(pureRes - 1195.75) < 1e-9, "pure chained numeric loop=" + pureRes);

  const pureAddRes = runAddChainedLoop(300, -1, 0);
  assert(pureAddRes === 45150, "pure add chained numeric loop=" + pureAddRes);

  // 3-deep nested numeric chain
  let nestedAcc = 0.0;
  for (let i = 0; i < 300; i++) {
    nestedAcc = step3(step2(step1(i * 0.5)), nestedAcc);
  }
  assert(Math.abs(nestedAcc - 242.96) < 1e-6, "3-deep nested numeric chain=" + nestedAcc);

  // IEEE-754 -0, NaN, Infinity, -Infinity preservation across unboxed calls
  for (let i = 0; i < 200; i++) {
    const negZ = keepSign(-0.0);
    assert(Object.is(negZ, -0.0) && 1 / negZ === -Infinity, "-0 preserved at iter " + i);
  }
  assert(Number.isNaN(combineSpecial(NaN, 42.0)), "NaN arg preserved");
  assert(combineSpecial(Infinity, 5.0) === Infinity, "+Infinity preserved");
  assert(combineSpecial(-Infinity, 5.0) === -Infinity, "-Infinity preserved");
  assert(Number.isNaN(combineSpecial(Infinity, -Infinity)), "Inf + -Inf => NaN");

  // Mid-loop non-number deoptimization after warming numeric paths
  const mulStrDeopt = runChainedLoop(10, 8, "str");
  assert(Number.isNaN(mulStrDeopt), "mul string deopt=>NaN");

  const addStrDeopt = runAddChainedLoop(6, 4, "str");
  assert(addStrDeopt === "6str110", "add string return deopt=" + addStrDeopt);

  const undefDeopt = runChainedLoop(10, 8, undefined);
  assert(Number.isNaN(undefDeopt), "undefined deopt=>NaN");

  const nullDeopt = runChainedLoop(4, 2, null);
  assert(typeof nullDeopt === "number" && !Number.isNaN(nullDeopt), "null coercion numeric");

  const objDeopt = outerCalc(innerCalc({ valueOf() { return 4; } }), 10);
  assert(objDeopt === 11.5, "valueOf object coercion=" + objDeopt);

  console.log("unboxed-numeric: ok");
}

function testRecentCacheAndReplaceOnce() {
  // 2-way 256-slot fs_rx_recent collision & short-rope stability + replace_once fast paths
  const dotRe = /(?:^|\/)(?:\.|%2e)/i;
  const foldRe = /[A-Z]+|[^\0-\x7F]/g;
  const specialRe = /^[\s\0]*(blob:|data:|javascript:|vbscript:)(.*)/i;
  const protoHostRe = /^[\s\0]*([\w+.-]{2,}:)?\/\/([^/@]+@)?(.*)/;
  const parsePathRe = /([^#?]*)(\?[^#]*)?(#.*)?/;
  const parseQueryRe = /([^=]+)=?(.*)/;
  const noQRe = /^[^?]*/;
  const multiSlashRe = /\/{2,}/g;
  const trailSlashRe = /\/$/;
  const leadSlashRe = /^\/+/;

  for (let i = 0; i < 64; i++) {
    const ropeUrl = "/api/" + "greet" + "?name=Robin";
    assert(specialRe.exec(ropeUrl) === null, "specialRe miss");
    assert(protoHostRe.exec(ropeUrl) === null, "protoHostRe miss");
    const pp = parsePathRe.exec(ropeUrl);
    assert(pp[1] === "/api/greet" && pp[2] === "?name=Robin", "parsePathRe");
    const pq = parseQueryRe.exec("name=Robin");
    assert(pq[1] === "name" && pq[2] === "Robin", "parseQueryRe");
    const trimmed = "/api/greet".replace(leadSlashRe, "");
    assert(trimmed === "api/greet", "leadSlashRe");
    const ropePath = "/" + trimmed;
    assert(dotRe.test(ropePath) === false, "dotRe rope");
    assert(ropePath.replace(foldRe, (c) => c.toLowerCase()) === "/api/greet", "foldRe");
    assert(ropePath.replace(trailSlashRe, "") === "/api/greet", "trailSlashRe miss");
    assert((ropePath + "/").replace(trailSlashRe, "") === "/api/greet", "trailSlashRe hit");
    const collapsed = (ropePath + "//x?y=1").replace(noQRe, (pn, off, full) => {
      assert(off === 0 && full === "/api/greet//x?y=1", "replaceOnce cb args");
      return pn.replace(multiSlashRe, "/");
    });
    assert(collapsed === "/api/greet/x?y=1", "collapsed=" + collapsed);
  }
}

testNegatedClasses();
testSequencesAndAlternations();
testRecentCacheAndReplaceOnce();
testPolymorphicCalls();
testUnboxedNumericChains();
