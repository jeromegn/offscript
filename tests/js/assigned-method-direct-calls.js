// Calls through a property name that one assigned function or literal method
// has are direct when the value read is that function; anything else takes
// the ordinary call.
function Q(x) { this.x = x; }
Q.prototype.value = function () { return this.x; };
var literal = {
  twice: function (a) { return a * 2; },
  thrice(a) { return a * 3; },
  self: function () { return typeof this; },
};
var ns = {};
ns.plus = function (a, b) { return a + b; };

function calls(q, o, n) {
  return [q.value(), o.twice(2), o.thrice(2), n.plus(1, 2)].join(",");
}
console.log(calls(new Q(7), literal, ns));

// The same sites with other values under the same names.
var other = { value: function () { return "other"; }.bind(null), twice: Math.abs, thrice: (a) => -a };
console.log(calls(other, other, { plus: String.prototype.concat.bind("s") }));

// Rebinding the property after the site ran.
Q.prototype.value = function () { return -this.x; };
ns.plus = function (a, b) { return a - b; };
console.log(calls(new Q(7), literal, ns));

// Receivers: a sloppy function sees an object, a primitive receiver is wrapped.
console.log(literal.self(), literal.self.call(5), literal.self.call(undefined) === "object");
Number.prototype.kind = function () { return typeof this; };
String.prototype.strictKind = function () { "use strict"; return typeof this; };
console.log((5).kind(), "s".strictKind());

// Closures with the same code and different scopes.
function maker(k) { var o = {}; o.get = function () { return k; }; return o; }
var a = maker(1), b = maker(2);
function read(o) { return o.get(); }
console.log(read(a), read(b), read(a));

// A getter that returns the function, and a throwing callee.
var holder = { get twice() { return literal.twice; } };
console.log(holder.twice(21));
var thrower = {}; thrower.fail = function () { throw new Error("thrown"); };
try { thrower.fail(); } catch (e) { console.log(e.message); }

// Not callable.
var bad = {}; bad.twice = 3;
try { bad.twice(1); } catch (e) { console.log(e instanceof TypeError); }
