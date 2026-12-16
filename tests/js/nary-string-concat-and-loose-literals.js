// `+` chains from their first string operand on (src/oxc.rs string chains),
// loose equality with non-numeric string literals, typeof predicates and
// minified constants. Each line prints a result fixed by the specification.
var log = [];
function show(label, value) { console.log(label + ": " + String(value)); }

// Operands before the first string are summed as numbers.
show("prefix sum", 1 + 2 + "px");
var one = 1, two = 2;
show("prefix vars", one + two + "px");
show("string first", "a" + one + two);
show("middle", one + "-" + two + three());
function three() { return 3; }
show("literals", "a" + "b" + "c");
show("empty literals", "" + one + "" + two + "");
show("template anchor", one + two + `x`);
show("dynamic template", one + `${two}` + "z");
show("nested right", "a" + (one + "b") + two);
show("typeof anchor", typeof one + one + two);

// ToPrimitive with the default hint (valueOf first), then ToString.
var valueFirst = { valueOf() { return 1; }, toString() { return "x"; } };
show("valueOf", valueFirst + "");
show("valueOf chain", "<" + valueFirst + ">" + valueFirst);
show("template uses toString", `${valueFirst}`);
var dateLike = { [Symbol.toPrimitive](hint) { return "hint:" + hint; } };
show("hint", "[" + dateLike + "]");

// Evaluation and conversion order across a long chain.
function tracked(name) {
  return { valueOf() { log.push("conv " + name); return name; } };
}
function evaluate(name) { log.push("eval " + name); return tracked(name); }
var result = evaluate("a") + "|" + evaluate("b") + evaluate("c") + "|" + evaluate("d") + evaluate("e") + evaluate("f") + "|" + evaluate("g");
show("order result", result);
show("order", log.join(","));
log = [];
result = evaluate("p") + evaluate("q") + "|" + evaluate("r");
show("prefix order result", result);
show("prefix order", log.join(","));
log = [];
result = evaluate("s") + "" + evaluate("t");
show("empty anchor order", log.join(",") + " " + result);

// Conversion errors keep their position.
log = [];
try {
  var s = evaluate("before") + "x" + Symbol("no") + evaluate("after");
  show("symbol", "no error");
} catch (error) {
  show("symbol", error instanceof TypeError);
  show("symbol order", log.join(","));
}
log = [];
try {
  var thrower = { valueOf() { throw new RangeError("stop"); } };
  var t = "a" + thrower + evaluate("unreached");
} catch (error) {
  show("throw order", error.name + " " + log.length);
}

// Kinds and lengths: Latin-1, UTF-16, long appends, owners.
var latin = "é";
var wide = "中";
show("latin", "a" + latin + "b" + latin + "c");
show("wide", "a" + wide + "b" + latin + "c" + wide);
var built = "";
for (var i = 0; i < 300; i++) built = built + "<" + i + ">" + (i % 7) + ";";
show("loop length", built.length);
show("loop tail", built.slice(-12));
var shared = "ab" + one;
var first = shared + "x" + "y";
var second = shared + "z" + one + "w";
show("owner first", first);
show("owner second", second);
show("owner base", shared);
var big = "";
for (var j = 0; j < 2000; j++) big = "<" + j + big + ">";
show("prepend", big.length + " " + big.slice(0, 8) + " " + big.slice(-4));
var compound = "x";
compound += "y";
compound += `${one}`;
compound += typeof compound;
show("compound", compound);
var numberBase = 5;
numberBase += "";
show("compound number", numberBase + " " + typeof numberBase);
show("many parts", "a" + one + "b" + two + "c" + one + "d" + two + "e" + one + "f" + two + "g" + one + "h");
var j0 = "";
var de = "value";
show("empty variable", (de + j0) + "|" + (j0 + de) + "|" + (j0 + j0).length);

// Loose equality with non-numeric literals.
var values = [undefined, null, true, false, 0, 1, NaN, "key", "kez", "", 10n, Symbol("key"),
  { toString() { return "key"; } }, ["key"], new String("key"), function key() {}];
show("== key", values.map(function (v) { return "key" == v; }).join(" "));
show("!= key", values.map(function (v) { return v != "key"; }).join(" "));
show("== NaN", values.map(function (v) { return v == "NaN"; }).join(" ") + " " + ("NaN" == "NaN"));
show("numeric kept", [0 == "0", 1 == "1e0", Infinity == "Infinity", -Infinity == "-Infinity",
  0 == "", 0 == " ", 1 == " 1 ", true == "1", 16 == "0x10"].join(" "));
var keyCount = 0;
var props = { key: 1, ref: 2, children: 3, other: 4 };
for (var name in props) {
  if ("key" == name || "ref" == name) keyCount++;
  else if ("o" == name[0] && "t" == name[1]) keyCount += 10;
}
show("for-in", keyCount);
function kind(e) {
  var w = typeof e;
  if ("object" != w) return "function" == w ? "fn" : "string" == w ? "str" : "other";
  return "obj";
}
show("kinds", [kind({}), kind(null), kind(kind), kind("s"), kind(1), kind(undefined)].join(" "));

// typeof predicates against constants.
var samples = [undefined, null, true, 0, "", {}, [], kind, Symbol(), 1n];
show("typeof object", samples.map(function (v) { return typeof v == "object"; }).join(" "));
show("typeof undefined", samples.map(function (v) { return typeof v === "undefined"; }).join(" "));
show("typeof boolean", samples.map(function (v) { return typeof v != "boolean"; }).join(" "));
show("typeof function", samples.map(function (v) { return "function" === typeof v; }).join(" "));
var branchCount = 0;
for (var k = 0; k < samples.length; k++) {
  if (typeof samples[k] == "object") branchCount += 1;
  if (!(typeof samples[k] === "function")) branchCount += 100;
  if (typeof samples[k] == "boolean") branchCount += 10000;
}
show("typeof branches", branchCount);

// Minified constants.
var flags = [!0, !1, !0 === true, !1 === false, void 0 === undefined, void 0 !== null, !NaN, !-0];
show("constants", flags.join(" "));
var target = { flag: true };
show("immediate compare", (!0 === target.flag) + " " + (!1 === target.flag) + " " + (void 0 !== target.missing));
show("in", ["flag" in target, "nope" in target, !("flag" in target)].join(" "));
if ("flag" in target) show("in branch", "yes");
var truthy = [[], kind, {}, "", 0, 1, "x", null];
show("truthiness", truthy.map(function (v) { return v ? 1 : 0; }).join(""));
show("not", truthy.map(function (v) { return !v; }).join(" "));

// undefined and null parts in every position of each call width.
var u, n = null;
show("undefined parts", ["a" + u, u + "a", "a" + one + " " + u, "a" + u + "b" + u + n,
  u + "-" + n + "-" + u + "-" + n + "-" + u, "x" + u + u + u + u + u + u + u + u + u].join("|"));
