// Repeated predicates can share one classification, including in nested branches.
function check(value, message) { if (!value) throw new Error(message); }
function classify(value) {
  const name = typeof value;
  value = null;
  if (name === "object") return 1;
  if (name == "function") return 2;
  if (name !== "string") {
    if (name === "number") return 3;
    if (name === "symbol") return 4;
    if (name === "bigint") return 5;
    if ("boolean" === name) return 6;
    if (name == "undefined") return 7;
  }
  return 8;
}
const kinds = [null, () => 0, NaN, Symbol("s"), 2n, true, undefined, "abc"];
for (let i = 0; i < kinds.length; ++i) check(classify(kinds[i]) === i + 1, "kind " + i);
function update(value) {
  let name = typeof value;
  if (name === "string") name = "number";
  if (name === "object") return null;
  return name;
}
check(update("") === "number" && update(1) === "number" && update(false) === "boolean", "escaping name");

function select(value) {
  let result = "";
  switch (value) {
    case "alpha": result += "A";
    case "z": result += "Z"; break;
    case "": return "empty";
    default: result += "other";
    case "📦": result += "box"; break;
    case "日本語": return "wide";
    case "zz": return "two";
    case "alpha": return "duplicate";
  }
  return result;
}
check(select("xalpha".slice(1)) === "AZ" && select("z") === "Z", "duplicate and fallthrough");
check(select("") === "empty" && select("📦") === "box" && select("日本語") === "wide", "UTF-16 length");
check(select("zz") === "two" && select("aa") === "otherbox" && select("xxxx") === "otherbox", "miss");
check(select(null) === "otherbox" && select(new String("alpha")) === "otherbox", "not primitive");
check(select({toString() { throw new Error("coerced"); }}) === "otherbox", "no coercion");

let observed = 0;
function mixed(value) {
  switch (value) {
    case "aaa": return 1;
    case (++observed, "bbb"): return 2;
    case "ccc": return 3;
    case "ddd": return 4;
  }
}
check(mixed("aaa") === 1 && observed === 0 && mixed("ccc") === 3 && observed === 1, "ordered cases");

// Combine both operand orders with a switch so the length reads use
// the generic property lookup path before the late predicate optimization.
function group(value) {
  if (0 === value.length) return "empty";
  if (value.length === 2) return "pair";
  switch (value) {
    case " ": case "\r": case "\n": case "\t": return "space";
  }
  return "other";
}
check(group([]) === "empty" && group("") === "empty" && group(" ") === "space", "empty or space");
check(group("📦") === "pair" && group([1, 2]) === "pair", "pair");
check(group({length: "0"}) === "other" && group({length: -0}) === "empty", "exact number");
check(group({get length() { ++observed; return 0; }}) === "empty" && observed === 2, "getter once");
const proxy = new Proxy([], {get() { return ++observed === 3 ? NaN : 2; }});
check(group(proxy) === "pair" && observed === 4, "one observable read per comparison");
try { group({get length() { throw 43; }}); throw 0; } catch (e) { check(e === 43, "throw"); }

print("predicate regions ok");
