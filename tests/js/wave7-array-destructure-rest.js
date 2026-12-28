// Wave 7 Track B: guarded dense-Array destructuring & unescaped ...rest elision.

// 1. Tracer.trace(...args) pattern: destructuring unescaped ...rest
function trace(...args) {
  const [type, fnOrOptions, fnOrEmpty] = args;
  return `${String(type)}|${String(fnOrOptions)}|${String(fnOrEmpty)}`;
}

// Warm past Tier-2 threshold (> 50 iterations)
let traceSum = 0;
for (let i = 0; i < 80; i++) {
  const r = trace("t", i, "e");
  if (r === `t|${i}|e`) traceSum++;
}
console.log("trace-warm:", traceSum);
console.log("trace-0:", trace());
console.log("trace-1:", trace("a"));
console.log("trace-2:", trace("a", "b"));
console.log("trace-3:", trace("a", "b", "c"));
console.log("trace-4:", trace("a", "b", "c", "d"));
console.log("trace-5:", trace("a", "b", "c", "d", "e"));
console.log("trace-8:", trace(1, 2, 3, 4, 5, 6, 7, 8));

// 2. ...rest with positional params, elision, literal default, and ...tail
function withLead(prefix, ...args) {
  const [a = "def", , c = 0, ...tail] = args;
  return `${prefix}:${a}:${c}:[${tail.join(",")}]`;
}
let leadOk = 0;
for (let i = 0; i < 80; i++) {
  if (withLead("p", "x", "skip", i, 9, 10) === `p:x:${i}:[9,10]`) leadOk++;
}
console.log("lead-warm:", leadOk);
console.log("lead-empty:", withLead("p"));
console.log("lead-undef:", withLead("p", undefined, "skip", undefined, 7));

// 3. ...rest destructuring after a prelude statement + captured binding
function capturedRest(...args) {
  const tag = "cap";
  const [first = "none", second] = args;
  const getter = () => `${tag}:${first}:${second}`;
  return getter();
}
console.log("captured:", capturedRest("hello", "world"), capturedRest());

// 4. ...rest indexed-only and .length without destructuring
function indexedRest(head, ...args) {
  if (args.length === 0) return `${head}:empty`;
  return `${head}:${args.length}:${args[0]}:${args[1]}:${args[4]}`;
}
let idxOk = 0;
for (let i = 0; i < 80; i++) {
  if (indexedRest("h", i, 2, 3, 4, 5) === `h:5:${i}:2:5`) idxOk++;
}
console.log("idx-warm:", idxOk);
console.log("idx-0:", indexedRest("h"));
console.log("idx-1:", indexedRest("h", "only"));
console.log("idx-2:", indexedRest("h", "x", "y"));

// 5. Dense Array destructuring: reference arrays, RegExp match arrays (parsePath),
// numeric arrays, holey arrays, and ...tail
const PATH_RE = /^([^?#]*)(\?[^#]*)?(#.*)?$/;
function parsePath(input) {
  const match = PATH_RE.exec(input);
  if (!match) return "";
  const [, pathname = "", search = "", hash = ""] = match;
  return `${pathname}|${search}|${hash}`;
}
let pathOk = 0;
for (let i = 0; i < 80; i++) {
  if (parsePath("/a/b?q=1#top") === "/a/b|?q=1|#top") pathOk++;
}
console.log("parsePath-warm:", pathOk);
console.log("parsePath-bare:", parsePath("/only"));
console.log("parsePath-query:", parsePath("/p?x=2"));

function destructNumeric(arr) {
  const [a, b = 99, ...tail] = arr;
  return `${a}|${b}|${tail.length}|${0 in tail}|${tail[0]}|${tail[1]}`;
}
const numArr = [1.5, 2.5, 3.5, 4.5];
let numOk = 0;
for (let i = 0; i < 80; i++) {
  if (destructNumeric(numArr) === "1.5|2.5|2|true|3.5|4.5") numOk++;
}
console.log("num-warm:", numOk);
const holeyNum = [1.5, 2.5, 3.5, 4.5];
delete holeyNum[1];
delete holeyNum[2];
console.log("num-holey:", destructNumeric(holeyNum));

const holeyRef = ["a", , , "d"];
const [hr0, hr1 = "fb", ...hrTail] = holeyRef;
console.log("ref-holey:", hr0, hr1, hrTail.length, 0 in hrTail, hrTail[0], hrTail[1]);

// 6. Custom own [Symbol.iterator] on an Array instance must use slow path
const customArr = [10, 20, 30];
customArr[Symbol.iterator] = function* () {
  yield 100;
  yield 200;
};
const [ca, cb, cc = "def"] = customArr;
console.log("custom-own-iter:", ca, cb, cc);

// 7. Non-array iterables: Set and generator with .return() spy on throwing default
const [sa, sb, ...sRest] = new Set(["s1", "s2", "s3"]);
console.log("set:", sa, sb, sRest.join(","));

let genClosed = 0;
function makeGen() {
  let i = 0;
  return {
    [Symbol.iterator]() { return this; },
    next() {
      i++;
      if (i === 1) return { value: undefined, done: false };
      return { value: i, done: false };
    },
    return() {
      genClosed++;
      return { value: undefined, done: true };
    },
  };
}
function boom() { throw new Error("boom"); }
try {
  const [g0 = boom(), g1] = makeGen();
  console.log("unreachable", g0, g1);
} catch (e) {
  console.log("gen-throw:", e.message, "closed:", genClosed);
}

// 8. Deopt when %ArrayIteratorPrototype%.return is installed
const arrayIterProto = Object.getPrototypeOf([][Symbol.iterator]());
let returnCalls = 0;
arrayIterProto.return = function () {
  returnCalls++;
  return { value: undefined, done: true };
};
{
  const [ra, rb] = [1, 2, 3];
  console.log("ret-arr:", ra, rb, "calls:", returnCalls);
  console.log("ret-trace:", trace("r1", "r2", "r3"), "calls:", returnCalls);
}
delete arrayIterProto.return;

// 9. Deopt when Array.prototype[1] getter is defined (holey array & OOB rest index)
let protoGetterThisLen = -1;
Object.defineProperty(Array.prototype, 1, {
  configurable: true,
  get() {
    protoGetterThisLen = this.length;
    return "from-proto";
  },
});
{
  const holey = ["x", , "z"];
  const [ha, hb, hc] = holey;
  console.log("proto-holey:", ha, hb, hc, "thisLen:", protoGetterThisLen);
  protoGetterThisLen = -1;
  console.log("proto-oob-rest:", indexedRest("h", "first"), "thisLen:", protoGetterThisLen);
}
delete Array.prototype[1];

// 10. Deopt when %ArrayIteratorPrototype%.next is patched
const origNext = arrayIterProto.next;
let nextCalls = 0;
arrayIterProto.next = function () {
  nextCalls++;
  const res = origNext.call(this);
  if (!res.done && typeof res.value === "string") {
    return { value: res.value + "!", done: false };
  }
  return res;
};
{
  const [na, nb] = ["hi", "yo"];
  console.log("patched-next-arr:", na, nb, "calls:", nextCalls);
  console.log("patched-next-trace:", trace("p", "q", "r"));
}
arrayIterProto.next = origNext;

// 11. Deopt when Array.prototype[Symbol.iterator] is patched
const origIter = Array.prototype[Symbol.iterator];
Array.prototype[Symbol.iterator] = function* () {
  yield "override-0";
  yield "override-1";
};
{
  const [ia, ib, ic = "none"] = ["orig0", "orig1", "orig2"];
  console.log("patched-iter-arr:", ia, ib, ic);
  console.log("patched-iter-trace:", trace("x", "y", "z"));
}
Array.prototype[Symbol.iterator] = origIter;
