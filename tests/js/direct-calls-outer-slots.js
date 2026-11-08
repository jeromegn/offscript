// Calls through an enclosing function's environment slot (a nested function
// declaration called from a sibling closure) become guarded direct calls, and
// a body ending in a pair helper returns its pair unboxed. Every case here
// must behave like the ordinary call.
function outer(n) {
  const out = [];
  function a(i, j) {
    return ((i + j) * (i + j + 1) >>> 1) + i + 1;
  }
  function sum() {
    let t = 0;
    for (let i = 0; i < n; i++) {
      for (let j = 0; j < n; j++) {
        t += 1 / a(i, j);
      }
    }
    return t;
  }
  out.push(sum().toFixed(12));
  // Strings and BigInts through the same sites.
  function mixed(x, y) {
    return a(x, y);
  }
  out.push(String(mixed("1", 2)), String(mixed(1, "2")));
  try {
    mixed(1n, 2n);
    out.push("no error");
  } catch (e) {
    out.push(e.constructor.name);
  }
  // Rebinding the slot from another closure: the guard sees the new value.
  function rebind() {
    a = function (i, j) {
      return "rebound " + i + "," + j;
    };
  }
  out.push(String(mixed(2, 3)));
  rebind();
  out.push(String(mixed(2, 3)), String(sum()));
  return out;
}
console.log(outer(5).join("\n"));

// A captured function called by its declaring function (own entries) and by
// a child closure, returning a non-Number on some paths.
function own(values) {
  function pick(x, y) {
    if (x > 2) return x + y;
    if (x > 1) return "s" + y;
    return undefined;
  }
  const child = () => values.map((v) => pick(v, 1) * 2);
  let t = 0;
  for (const v of values) {
    const r = pick(v, v);
    t += typeof r === "number" ? r : 0;
  }
  return [t, child().join(",")];
}
console.log(own([0, 1, 2, 3, 4]).join(" "));

// `>>>` taking a product's split pair: Numbers, coercions and BigInts.
function shifts(x, y) {
  const out = [];
  out.push((x * y) >>> 1, (x * y + 1) >>> 0, (x / y) >>> 2);
  return out.join(",");
}
console.log(shifts(7, 3), shifts("6", 2), shifts(-5, 3), shifts(2 ** 31, 4), shifts(NaN, 1));
try {
  console.log(shifts(3n, 4n));
} catch (e) {
  console.log(e.constructor.name);
}
const product = (a, b) => (a * b) >>> 1;
console.log(product(1.5, 3), product({ valueOf: () => 10 }, 2), product(undefined, 2));

// Shadowing names: two nested functions named `f` in different scopes.
function shadow() {
  function f(x) { return x + 1; }
  function inner() {
    function f(x) { return x * 10; }
    return () => f(2) + f(3);
  }
  const g = () => f(2) + f(3);
  return [g(), inner()()];
}
console.log(shadow().join(" "));
