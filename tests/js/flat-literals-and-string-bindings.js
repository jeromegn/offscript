// Pooled empty and character literals (flat primitives), wide object
// literals with per-site shapes, and `+` on proven string bindings
// (docs/flat-constant-strings.md).

// Empty and one-character literals in every kind of use.
function literals(x) {
  var empty = "", lt = "<", quote = '"', e9 = "é", smile = "😀";
  var o = {};
  o[lt] = 1; o[""] = 2; o["<"] += 10;
  return [
    empty + x, lt + x + ">", quote + x + quote, e9 + x, smile + x,
    empty === "", lt === "<", lt == "<", typeof lt, lt.length, empty.length,
    lt.charCodeAt(0), e9.charCodeAt(0), smile.length, o["<"], o[""],
    Object.keys(o).join("|"), new String("<") == "<", ("<" + "").length,
    "<".concat("x"), ["a", "b"].join(""), "a<b".split("<").join("+"),
  ].join(",");
}
console.log(literals("p"), literals(1), literals(null));
var appended = "<";
for (var i = 0; i < 3; i++) appended += "ab";
console.log(appended, "<", "<".length, appended.slice(0, 1) === "<");

// Wide literals: one shape per site, values per call, independent objects.
function vnode(type, props, key) {
  return { type: type, props: props, key: key, ref: undefined, __k: null, __: null, __b: 0, __e: null, __c: null, constructor: undefined, __v: ++counter, __i: -1, __u: 0 };
}
var counter = 0;
function other(a) { return { u: a, t: 1, s: 2, r: 3, q: 4, p: 5, o: 6 }; }
var nodes = [];
for (var i = 0; i < 5; i++) { nodes.push(vnode("div", { i: i }, "k" + i)); nodes.push(other(i)); }
nodes[0].extra = 1;
delete nodes[2].type;
console.log(JSON.stringify(nodes[0]), JSON.stringify(nodes[2]), JSON.stringify(nodes[9]));
console.log(Object.keys(nodes[4]).join(), Object.getPrototypeOf(nodes[4]) === Object.prototype, nodes[6].__v, "type" in nodes[2], nodes[8].props.i);
var wide = function (g) { return { a: 1, b: 2, c: 3, d: 4, e: 5, f: 6, get g() { return g; } }; };
console.log(wide(7).g, wide(8).g, Object.keys(wide(1)).length);

// `+` with bindings that always hold strings.
function render(w, pe) {
  var fe = "<" + w;
  fe = w ? fe + " class" : fe + "!";
  var ve = "</" + w + ">", me = fe + ">";
  return me + pe + ve;
}
var tricky = { valueOf: function () { return 4; }, toString: function () { return "T"; } };
console.log(render("div", 5), render("", 5), render("i", tricky), render("b", [1, 2]), render("s", null));
function accumulate(parts) {
  var s = "";
  for (var i = 0; i < parts.length; i++) s += parts[i];
  return s + 1 + 2;
}
console.log(accumulate([1, 2, 3]), accumulate([]), accumulate([tricky, undefined]));

// Not proven strings: these stay numeric where JavaScript says so.
function hoisted() { var r = read(); var s = "a"; function read() { return s + 1; } return r; }
function reassigned() { var s = "x"; s = 3; return s + 1; }
function uninitialized() { var n = 1, s; var t = s + n; s = "a"; return [t, s + n]; }
function shadowed() { var s = "a"; return (function (s) { return s + 1; })(1); }
function block() { let s = "a"; { let s = 1; return s + 1; } }
function destructured() { var s = "a"; [s] = [1]; return s + 1; }
function counted() { var s = "a"; s++; return s + 1; }
function closure() { var s = "a"; var set = function () { s = 2; }; set(); return s + 1; }
function compound() { var s = "a"; s -= 1; return s + 1; }
function evaluated() { var s = "a"; with ({}) { s = 5; } return s + 1; }
function loopRead() { var out = []; for (var i = 0; i < 2; i++) { if (i) out.push(t + 1); var t = "t"; } return out.join(); }
function catches() { var s = "a"; try { throw 4; } catch (s) { return s + 1; } }
function forIn() { var s = "a"; for (s in { 7: 0 }) {} return s + 1; }
function laterBlock() { if (true) { var s = "a"; } return s + 1; }
function tdz() { try { return s + 1; } catch (e) { return e.constructor.name; } let s = "a"; }
console.log(hoisted(), reassigned(), uninitialized(), shadowed(), block(), destructured(), counted(), closure());
console.log(compound(), evaluated(), loopRead(), catches(), forIn(), laterBlock(), tdz());
function conditional(flag, n) {
  var s = flag ? "y" : "n", t = s || "z", u = (n, "q");
  return [s + n + n, t + n, u + n];
}
console.log(conditional(true, 1).join(), conditional(false, 2).join());
