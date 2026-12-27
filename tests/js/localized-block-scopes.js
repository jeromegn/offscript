function eq(a, b, msg) {
  if (a !== b) throw new Error((msg || "mismatch") + ": " + a + " !== " + b);
}

// 1. Uncaptured root/block/for..in lexicals with an inner non-capturing closure
function normalizeLike(obj) {
  const isHtmlTag = obj.tag === "meta" || obj.tag === "script";
  const out = {};
  for (const prop in obj.props) {
    const isData = prop.startsWith("data-");
    const isConfig = prop === "key";
    let key = prop;
    if (isHtmlTag && !isConfig && !isData) {
      key = prop.replace(/[A-Z]/g, (letter) => letter.toLowerCase());
    }
    const value = obj.props[prop];
    if (value !== undefined) {
      const str = String(value);
      const preserveString = isData || (obj.tag === "meta" && key === "content");
      out[key] = str === "" ? (preserveString ? str : true) : value;
    }
  }
  return out;
}
const res = normalizeLike({ tag: "meta", props: { fetchPriority: "high", "data-x": "", content: "" } });
eq(res.fetchpriority, "high", "normalizeLike lower");
eq(res["data-x"], "", "normalizeLike data");
eq(res.content, "", "normalizeLike content");

// 2. Mixed captured + uncaptured siblings in block, for-loop, and for..of
function mixedBlock(x) {
  const fns = [];
  {
    const cap = x + 10;
    const uncapA = x + 20;
    let uncapB = uncapA * 2;
    uncapB += 1;
    fns.push(() => cap);
    eq(uncapB, (x + 20) * 2 + 1, "mixedBlock uncapB");
  }
  return fns[0]();
}
eq(mixedBlock(5), 15, "mixedBlock");

function mixedForLoop() {
  const fns = [];
  let sum = 0;
  for (let cap = 0, uncap = 10; cap < 4; cap++, uncap += 5) {
    const localUncap = uncap + cap;
    sum += localUncap;
    fns.push(() => cap);
  }
  return [fns.map((f) => f()).join(","), sum].join("|");
}
eq(mixedForLoop(), "0,1,2,3|76", "mixedForLoop");

function mixedForOf() {
  const fns = [];
  let sum = 0;
  for (const [cap, uncap] of [[1, 10], [2, 20], [3, 30]]) {
    sum += uncap;
    fns.push(() => cap);
  }
  return [fns.map((f) => f()).join(","), sum].join("|");
}
eq(mixedForOf(), "1,2,3|60", "mixedForOf");

// 3. TDZ ReferenceError preserves exact variable name; const write throws TypeError
function tdzCheck(flag) {
  if (flag) {
    const readEarly = () => 0;
    void readEarly;
    const tmp = uniqueTdzBindingName;
    const uniqueTdzBindingName = 42;
    return tmp;
  }
  return 0;
}
let tdzErr = "";
try {
  tdzCheck(true);
} catch (e) {
  tdzErr = e.name + ":" + e.message;
}
eq(tdzErr.startsWith("ReferenceError:"), true, "tdz ReferenceError");
eq(tdzErr.includes("uniqueTdzBindingName"), true, "tdz name: " + tdzErr);

function constWriteCheck() {
  {
    const immutableLocalBinding = 1;
    try {
      immutableLocalBinding = 2;
      return "no-error";
    } catch (e) {
      return e.name + ":" + immutableLocalBinding;
    }
  }
}
eq(constWriteCheck(), "TypeError:1", "constWriteCheck");

// 4. Shadowing across nested blocks (captured outer + uncaptured inner & vice versa)
function shadowMix(v) {
  const fns = [];
  {
    const x = v + 1;
    fns.push(() => x);
    {
      const x = v + 2;
      eq(x, v + 2, "inner uncaptured shadow");
    }
    eq(x, v + 1, "outer captured after shadow");
  }
  {
    const y = v + 3;
    {
      const y = v + 4;
      fns.push(() => y);
    }
    eq(y, v + 3, "outer uncaptured after captured inner shadow");
  }
  return fns.map((f) => f()).join(",");
}
eq(shadowMix(10), "11,14", "shadowMix");

// 5. Sloppy-mode `delete` inside a closure must observe outer block binding
globalThis.__delProbe = "alive";
function sloppyDeleteGuard() {
  let fn;
  {
    const __delProbe = "block";
    const unrelatedUncap = 99;
    fn = function () {
      return delete __delProbe;
    };
    eq(unrelatedUncap, 99, "unrelatedUncap");
    eq(__delProbe, "block", "block __delProbe");
  }
  return fn();
}
eq(sloppyDeleteGuard(), false, "delete block binding returns false");
eq(globalThis.__delProbe, "alive", "globalThis.__delProbe untouched");
delete globalThis.__delProbe;

// 6. Opaque `with` inside inner closure still sees outer block bindings
function withGuard(n) {
  let f;
  {
    const secretVal = n * 3;
    const uncapBefore = n + 1;
    eq(uncapBefore, n + 1, "uncapBefore");
    f = function (obj) {
      with (obj) {
        return secretVal + extra;
      }
    };
  }
  return f({ extra: 4 });
}
eq(withGuard(7), 25, "withGuard");

print("localized block scopes ok");
