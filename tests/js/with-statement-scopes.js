// with statements around loops, labels, switch, catch, classes, accessors,
// parameter scopes and closures (docs/with-statement.md).
function same(a, e, l) { if (a !== e) throw new Error(l + ": " + a + " !== " + e); }
var o = { k: "unset", x: "ox" };
var k = "global k";
with (o) { for (k in { a: 1, b: 2 }); }
same(o.k, "b", "for-in target through the object");
same(k, "global k", "global untouched");
with (o) { for (k of [5, 6]); }
same(o.k, 6, "for-of target");
var labelled = [];
l: with (o) { labelled.push(1); break l; }
same(labelled.length, 1, "labelled break");
with (o) { switch (1) { case 1: let z = x; same(z, "ox", "switch lexical"); } }
with (o) { try { throw "t"; } catch (x) { same(x, "t", "catch parameter shadows"); } }
with (o) { class C { m() { return x; } } same(new C().m(), "ox", "class method"); }
with (o) { var arrow = () => [x, typeof arguments]; }
same(arrow().join(), "ox,undefined", "arrow");
with (o) { var lit = { get g() { return x; }, set s(v) { x = v; } }; }
lit.s = "set through literal";
same(o.x, "set through literal", "setter");
same(lit.g, "set through literal", "getter");
o.x = "ox";
with (o) { var defaults = function (a = x) { return a; }; var separate = function (a = x) { var x = "body"; return a + "," + x; }; }
same(defaults(), "ox", "default parameter");
same(separate(), "ox,body", "parameter scope does not see body vars");
var ownVar = { v: "object v" };
with (ownVar) { var ownFn = function () { var v = "own"; return function () { return v; }; }; }
same(ownFn()(), "own", "inner closure over own var");
var sumScope = { total: 0 };
with (sumScope) { [1, 2, 3].forEach(function (n) { total += n; }); }
same(sumScope.total, 6, "callbacks");
function counter() { var c = 0; with ({}) { return function () { return ++c; }; } }
var inc = counter(); inc(); same(inc(), 2, "closure over function var through with");
with ({ print: function () { return this; } }) { var printThis = print(); }
same(typeof printThis, "object", "print shadowed");
print("with scopes ok");
