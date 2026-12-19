function same(actual, expected) {
  if (actual !== expected) throw new Error("join mismatch");
}

const view = "start:suffix/end".slice(6, 12);
const rope = "a".repeat(100) + view + "b".repeat(65);
for (const sep of ["", "-", "...", "é", "🙂", view, rope]) {
  for (const n of [0, 1, 2, 3, 4, 8, 15, 16, 17, 32, 128]) {
    const v = "v".repeat(n);
    const target = "x" + sep + view + sep + v + sep + rope + sep + "z";
    const dense = ["x", view, v, rope, "z"];
    same(dense.join(sep), target);
    Object.defineProperty(dense, "extra", { value: 1 });
    same(dense.join(sep), target);
    same(["x", view, v, rope, { toString() { return "z"; } }].join(sep), target);
    same([v, "λ", n, "🚲", view].join(sep), v + sep + "λ" + sep + n + sep + "🚲" + sep + view);
  }
  same([, "a", undefined, null, "b", ,].join(sep), sep + "a" + sep + sep + sep + "b" + sep);
  same(["", "", ""].join(sep), sep + sep);
  same([view].join(sep), view);
}
same(["é", "\ud83d", "\udeb2", "abc"].join(""), "é🚲abc");
same(["\ud83d", "\udeb2"].join(" "), "\ud83d \udeb2");

let trace = "";
const list = {
  get length() { trace += "L"; return 3; },
  get 0() { trace += "0"; return { toString() { trace += "A"; list[1] = "after"; return "first"; } }; },
  1: "before",
  get 2() { trace += "2"; return "last"; }
};
const sep = { toString() { trace += "S"; return ""; } };
same(Array.prototype.join.call(list, sep), "firstafterlast");
same(trace, "LS0A2");
trace = "";
same([].join(sep), "");
same(trace, "S");

const mutable = ["a", "b", "c"];
same(mutable.join({ toString() {
  mutable.length = 1;
  mutable[0] = "changed";
  return "|";
} }), "changed||");

const abort = {};
trace = "";
try {
  ["x", { toString() { throw abort; } }, { toString() { trace += "bad"; } }].join(sep);
  throw new Error("missing throw");
} catch (error) {
  if (error !== abort) throw error;
}
same(trace, "S");
for (const separator of ["", ":", " aa ", "É", "🙂"]) {
  same([null].join(separator), "");
  same([undefined, null, undefined].join(separator), separator + separator);
  same([null, "a", undefined, "b", null].join(separator), separator + "a" + separator + separator + "b" + separator);
  same([undefined, "x", null, "λ", undefined].join(separator), separator + "x" + separator + separator + "λ" + separator);
  same([null, false, undefined, true].join(separator), separator + "false" + separator + separator + "true");
  same([undefined, { toString() { return null; } }, null].join(separator), separator + "null" + separator);
}

// An explicit undefined cell hides an inherited value. A hole observes it.
let inheritedReads = 0;
const proto = Object.create(Array.prototype);
Object.defineProperty(proto, 1, { get() {
  inheritedReads++;
  return "inherited";
} });
const sparse = ["a", undefined, "b"];
Object.setPrototypeOf(sparse, proto);
same(sparse.join(":"), "a::b");
same(inheritedReads, 0);
delete sparse[1];
same(sparse.join(":"), "a:inherited:b");
same(inheritedReads, 1);

const changing = [null, "ok", undefined, null];
same(changing.join({ toString() {
  changing[1] = "🚲";
  changing[2] = "tail";
  return "|";
} }), "|🚲|tail|");
const late = [null, { toString() { late[2] = "next"; return "now"; } }, undefined];
same(late.join(":"), ":now:next");
console.log("ok");
