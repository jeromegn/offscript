// let/const bindings that no closure can reach are renamed and kept in Wasm
// locals with checked TDZ access; captured ones keep their environments.
function check(label, actual, expected) {
  if (actual !== expected) throw new Error(label + ": " + actual + " !== " + expected);
}
function thrown(f) {
  try { f(); return "none"; } catch (e) { return e.name + ":" + e.message; }
}

// Block, loop and function-body bindings in one function.
function sum(n) {
  let total = 0;
  for (let i = 0; i < n; i++) {
    const square = i * i;
    let next = square + 1;
    total += next;
  }
  return total;
}
check("sum", sum(10), 295);

// Per-iteration copies: closures capture a fresh binding each iteration,
// including one updated by the loop's increment expression.
function captured() {
  const fs = [];
  for (let i = 0; i < 3; i++) fs.push(() => i);
  for (let j = 0; j < 3; j++) { fs.push(() => j); j += 0; }
  return fs.map(f => f()).join();
}
check("captured", captured(), "0,1,2,0,1,2");
function capturedBlock() {
  const fs = [];
  for (var k = 0; k < 3; k++) { let copy = k; fs.push(() => copy); }
  return fs.map(f => f()).join();
}
check("captured block", capturedBlock(), "0,1,2");

// TDZ: reads, typeof, writes and self-references before initialization,
// also when a loop re-enters the block.
function tdz() {
  const seen = [thrown(() => 0)];
  try { early; } catch (e) { seen.push(e.name + ":" + e.message); }
  try { typeof early; } catch (e) { seen.push("typeof " + e.name); }
  try { early = 1; } catch (e) { seen.push("write " + e.name); }
  let early = 2;
  seen.push(early);
  try { let self = self + 1; } catch (e) { seen.push("self " + e.name); }
  for (var k = 0; k < 2; k++) {
    try { seen.push(again); } catch (e) { seen.push("again " + e.name); }
    let again = k;
    seen.push(again);
  }
  return seen.join("|");
}
check("tdz", tdz(),
  "none|ReferenceError:early|typeof ReferenceError|write ReferenceError|2|self ReferenceError|again ReferenceError|0|again ReferenceError|1");

// const bindings reject every kind of assignment after their TDZ check.
function constants() {
  const c = 1;
  const out = [thrown(() => 0)];
  try { c = 2; } catch (e) { out.push(e.name); }
  try { c += 2; } catch (e) { out.push(e.name); }
  try { c++; } catch (e) { out.push(e.name); }
  try { [c] = [3]; } catch (e) { out.push(e.name); }
  for (const v of [1]) { try { v = 2; } catch (e) { out.push("of " + e.name); } }
  return out.join() + ":" + c;
}
check("constants", constants(), "none,TypeError,TypeError,TypeError,TypeError,of TypeError:1");

// Updates and compound assignments of let bindings.
function updates() { let i = 0; i++; i += 2; ++i; i **= 2; return i; }
check("updates", updates(), 16);

// Labelled break and continue across nested lexical loops.
function labels() {
  let r = 0;
  outer: for (let i = 0; i < 5; i++) {
    for (let j = 0; j < 5; j++) {
      if (j == 3) continue outer;
      if (i == 3) break outer;
      r += i * 10 + j;
    }
  }
  block: { const inner = r; if (inner > 0) break block; r = -1; }
  return r;
}
check("labels", labels(), 99);

// Abrupt completions through try/finally inside lexical loops.
function finals() {
  const log = [];
  for (let i = 0; i < 4; i++) {
    try {
      if (i == 1) continue;
      if (i == 3) break;
      log.push("t" + i);
    } finally {
      const tag = "f" + i;
      log.push(tag);
    }
  }
  const early = () => { for (const x of [1, 2]) { try { return x; } finally { log.push("r" + x); } } };
  log.push(early());
  return log.join();
}
check("finals", finals(), "t0,f0,f1,t2,f2,f3,r1,1");

// Destructuring, shorthand properties and deletion.
function shapes() {
  const {p, q: [r1, r2]} = {p: 1, q: [2, 3]};
  let [u, ...v] = [4, 5, 6];
  const a = 7, b = 8;
  return JSON.stringify({p, a, b}) + (p + r1 + r2 + u + v.length) + delete u;
}
check("shapes", shapes(), '{"p":1,"a":7,"b":8}12false');

// Shadowing: a repeated name keeps its environments; nested functions with
// their own bindings of a name do not see the outer one.
function shadow() {
  let x = "outer";
  { let x = "inner"; check("inner", x, "inner"); }
  function helper() { const x = "helper"; return x; }
  const read = () => x;
  return [x, helper(), read()].join();
}
check("shadow", shadow(), "outer,helper,outer");

// for-in/of heads see the loop bindings in their TDZ.
check("of head", thrown(() => { for (let z of [z]) {} }), "ReferenceError:z");
check("in head", thrown(() => { for (const z in {a: z}) {} }), "ReferenceError:z");
function iterate(o) {
  let keys = "";
  for (const k in o) keys += k;
  for (const [a, b] of [[1, 2]]) keys += a + b;
  const fs = [];
  for (const k in o) fs.push(() => k);
  return keys + fs.map(f => f()).join();
}
check("iterate", iterate({x: 1, y: 2}), "xy3x,y");

// switch case blocks share one environment.
function cases(x) {
  switch (x) {
    case 0: let shared = "zero"; return shared;
    case 1: return thrown(() => shared);
    default: { const t = "block"; return t; }
  }
}
check("cases", [cases(0), cases(1), cases(2)].join(), "zero,ReferenceError:shared,block");

// Generators and async functions keep scope storage across suspension.
function* generate() {
  for (let i = 0; i < 3; i++) {
    const doubled = i * 2;
    yield () => doubled + i;
  }
}
check("generator", [...generate()].map(f => f()).join(), "0,3,6");
async function later() {
  let total = 0;
  for (const v of [1, 2, 3]) { const w = await v; total += w; }
  return total;
}
let asyncResult;
later().then(v => { asyncResult = v; });

// Methods, arrows and class bodies rename their own body bindings.
const object = { method() { const m = 5; let n = m + 1; return n; } };
class Box { get size() { const s = 3; return s; } static make() { let b = new Box(); return b.size; } }
const arrow = () => { let a = 2; { const b = a * 2; a = b; } return a; };
check("methods", [object.method(), Box.make(), arrow()].join(), "6,3,4");

// Repeated names: each binding resolves to the innermost declaration,
// whether that one is renamed or keeps its environment.
function repeated(n) {
  let s = 0;
  for (let i = 0; i < n; i++) s += i;
  for (let i = 0; i < n; i++) { const d = i * 2; s += d; }
  const r = [];
  for (let i = 0; i < 2; i++) { for (let i = 10; i < 12; i++) r.push(i); r.push(i); }
  let x = "outer", f;
  { let x = "inner"; f = () => x; }
  let e = "outer", got;
  try { throw "thrown"; } catch (e) { got = e; }
  let C = "outer";
  const D = class C { static n() { return typeof C; } };
  let g = "outer", fromBlock;
  { function g() { return "fn"; } fromBlock = g(); }
  let v = "outer";
  const fs = [];
  for (const v of [1, 2]) fs.push(() => v);
  for (let v in {a: 1}) r.push(v);
  let z = 1;
  a: { let z = 2; break a; }
  return [s, r.join(" "), x, f(), e, got, C, D.n(), g, fromBlock, v, fs.map(h => h()).join(""), z].join();
}
check("repeated", repeated(10), "135,10 11 0 10 11 1 a,outer,inner,outer,thrown,outer,function,outer,fn,outer,12,1");
function shadowedSwitch(k) {
  let s = "outer";
  switch (k) { case 1: let s = "case"; return s; default: return thrown(() => s); }
}
check("switch shadow", shadowedSwitch(1) + " " + shadowedSwitch(2), "case ReferenceError:s");

// Class static blocks run inline but declare their own bindings.
function staticShadow() {
  let y = 1;
  const z = "outer";
  let seen;
  class C { static { let y = 2; const z = "inner"; seen = z + y; } }
  return [y, z, seen].join();
}
check("static block", staticShadow(), "1,outer,inner2");

// Script-level blocks and loops.
let scriptTotal = 0;
for (let i = 0; i < 4; i++) { const step = i; scriptTotal += step; }
{ let blockOnly = 10; scriptTotal += blockOnly; }
check("script", scriptTotal, 16);
check("script scope", typeof blockOnly, "undefined");

Promise.resolve().then(() => Promise.resolve()).then(() => {
  check("async", asyncResult, 6);
  print("lexical locals ok");
});
