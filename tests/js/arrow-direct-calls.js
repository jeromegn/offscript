// An arrow function is a guarded direct-call target when its body never
// reads its receiver (src/call_protocol.rs). One that reads `this`,
// `arguments`, `new.target` or `super` lexically keeps the ordinary call,
// which supplies the receiver the arrow was created with.
function assert(cond, msg) {
  if (!cond) throw new Error("FAIL: " + msg);
}

function makeAdder(k) { return (a) => a + k; }
const add3 = makeAdder(3);
const add10 = makeAdder(10);
function sumWith(f, n) {
  let s = 0;
  for (let i = 0; i < n; i++) s += f(i);
  return s;
}

// 1. A closure that ignores its receiver, called by name and as a parameter.
function sumAdd3(n) {
  let s = 0;
  for (let i = 0; i < n; i++) s += add3(i);
  return s;
}
let total = 0;
for (let round = 0; round < 1500; round++) total += sumAdd3(10) + sumWith(add3, 10);
assert(total === 1500 * 2 * (45 + 30), "closure arrows " + total);
// The same code with another scope: the guard passes, the scope differs.
assert(sumWith(add10, 10) === 45 + 100 && sumWith(add3, 10) === 75, "two closures of one arrow");
// Another function at the same site takes the ordinary call.
assert(sumWith(function (x) { return this === undefined || this === globalThis ? x * 2 : -1; }, 10) === 90, "function at an arrow's site");
assert(sumWith(Math.abs, 4) === 6 && sumWith(String, 3) === "0012", "built-ins at an arrow's site");

// 2. Arrows that read the receiver lexically.
function Counter(step) {
  this.step = step;
  this.bump = (x) => x + this.step;
  this.self = () => this;
}
const counter = new Counter(5);
const other = { step: 1000, bump: counter.bump, self: counter.self };
function runBump(holder, n) {
  let s = 0;
  for (let i = 0; i < n; i++) s += holder.bump(i);
  return s;
}
function runFree(f, n) {
  let s = 0;
  for (let i = 0; i < n; i++) s += f(i);
  return s;
}
let lexical = 0;
for (let round = 0; round < 1500; round++) {
  lexical += runBump(counter, 4) + runBump(other, 4) + runFree(counter.bump, 4);
}
assert(lexical === 1500 * 3 * (6 + 20), "lexical this through a property and a parameter " + lexical);
assert(other.self() === counter && counter.self.call(other) === counter && (0, counter.self)() === counter, "an arrow's this is its creator's");
assert(counter.bump.call({ step: 1 }, 1) === 6 && counter.bump.apply(null, [2]) === 7, "call and apply do not rebind");

// 3. A method site whose target is an arrow that ignores `this`.
const table = { twice: (x) => x * 2, name: "table" };
function runTwice(n) {
  let s = 0;
  for (let i = 0; i < n; i++) s += table.twice(i);
  return s;
}
let twice = 0;
for (let round = 0; round < 1500; round++) twice += runTwice(8);
assert(twice === 1500 * 56, "arrow as a method " + twice);
table.twice = function (x) { return this.name.length + x; };
assert(runTwice(3) === 15 + 3, "the property replaced by a function that reads this");
table.twice = (x) => x * 3;
assert(runTwice(3) === 9, "the property replaced by another arrow");

// 4. Lexical arguments, new.target and super.
function outer() {
  const first = () => arguments[0];
  const count = (x) => arguments.length + x;
  let s = 0;
  for (let i = 0; i < 2000; i++) s += first(99) + count(i);
  return s;
}
assert(outer(7, 8) === 2000 * 7 + 2000 * 2 + 1999000, "lexical arguments");
function Made() {
  const target = () => new.target;
  let same = 0;
  for (let i = 0; i < 2000; i++) if (target() === Made) same++;
  this.same = same;
}
assert(new Made().same === 2000, "lexical new.target");
class Base { value() { return 40; } }
class Derived extends Base {
  constructor() {
    const early = () => this;
    super();
    this.early = early;
  }
  value() {
    const up = (x) => super.value() + x;
    let s = 0;
    for (let i = 0; i < 2000; i++) s += up(2);
    return s;
  }
}
const derived = new Derived();
assert(derived.value() === 2000 * 42 && derived.early() === derived, "lexical super and a derived constructor's this");

// 5. Strictness: a sloppy arrow and a strict caller, and the reverse.
const sloppyArrow = (x) => x + 1;
const strictArrow = (() => { "use strict"; return (x) => x + 2; })();
function strictCaller(f, n) { "use strict"; let s = 0; for (let i = 0; i < n; i++) s += f(i); return s; }
function sloppyCaller(f, n) { let s = 0; for (let i = 0; i < n; i++) s += f(i); return s; }
let mixed = 0;
for (let round = 0; round < 1500; round++) {
  mixed += strictCaller(sloppyArrow, 3) + sloppyCaller(strictArrow, 3) + strictCaller(strictArrow, 3) + sloppyCaller(sloppyArrow, 3);
}
assert(mixed === 1500 * (6 + 9 + 9 + 6), "mixed strictness " + mixed);

// 6. An arrow that throws keeps its frame and the caller's position.
const fail = (o) => o.missing.deep;
function callFail(o) { return fail(o); }
let message = "";
let frames = "";
for (let i = 0; i < 1500; i++) {
  try { callFail({ missing: i < 1499 ? { deep: 1 } : undefined }); }
  catch (error) { message = error.constructor.name; frames = String(error.stack); }
}
assert(message === "TypeError", "the throwing arrow's error");
assert(/fail/.test(frames) && /callFail/.test(frames), "both frames are in the stack: " + frames);

// 7. Async and generator callers.
function* gen(f) { for (let i = 0; i < 3; i++) yield f(i); }
assert([...gen(add3)].join() === "3,4,5", "generator caller");
let settled = -1;
(async (f) => { let s = 0; for (let i = 0; i < 4; i++) s += await f(i); return s; })(add10).then(v => { settled = v; });
(async () => {
  for (let tick = 0; tick < 20; tick++) await null;
  assert(settled === 46, "async caller " + settled);
  console.log("arrow direct calls ok", total, lexical, twice, mixed);
})();
