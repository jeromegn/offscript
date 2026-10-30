// Method reads on Arrays and primitive strings through per-site holder caches.
var out = [];
function first(a) { return a.indexOf(2); }
function code(s) { return s.charCodeAt(1); }
function sliced(s) { return s.slice(1, 3); }
for (var i = 0; i < 3; i++) out.push(first([1, 2, 3]), code("abc"), sliced("hello"));
// Own properties shadow the prototype's method.
var own = [5, 2]; own.indexOf = function () { return "own"; };
out.push(first(own), first([2]));
// Replacing and deleting the prototype's method.
var saved = Array.prototype.indexOf;
Array.prototype.indexOf = function () { return "replaced"; };
out.push(first([1, 2]));
delete Array.prototype.indexOf;
try { first([1, 2]); } catch (e) { out.push(e.constructor.name); }
Array.prototype.indexOf = saved;
out.push(first([0, 2]));
// An accessor on the prototype runs its getter every time.
var calls = 0;
Object.defineProperty(String.prototype, "charCodeAt", { get: function () { calls++; return function () { return "getter"; }; }, configurable: true });
out.push(code("xyz"), code("q"), calls);
delete String.prototype.charCodeAt;
String.prototype.charCodeAt = function (i) { return "plain" + i; };
out.push(code("abc"));
// A different prototype for one array.
var other = [1, 2, 3]; Object.setPrototypeOf(other, { indexOf: function () { return "custom"; } });
out.push(first(other), first([3, 2]));
// A Proxy prototype sees every lookup.
var seen = 0;
var proxied = [1, 2]; Object.setPrototypeOf(proxied, new Proxy(Array.prototype, { get: function (t, k, r) { seen++; return Reflect.get(t, k, r); } }));
out.push(first(proxied), first(proxied), seen);
// Methods inherited from Object.prototype through Array.prototype and String.prototype.
function has(a, k) { return a.hasOwnProperty(k); }
out.push(has([1], 0), has([1], "x"), has("ab", 1), has("ab", "length"));
// Names that are own properties of strings and arrays.
function len(s) { return s.length; }
out.push(len("abcd"), len([1, 2]));
function numeric(s) { return s["1"]; }
out.push(numeric("xyz"), numeric([7, 8]));
// Arrays and strings at one site, with Objects too.
function poly(x) { return x.toString(); }
out.push(poly([1, 2]), poly("s"), poly({}), poly([3]), poly(5), poly("t"));
// A named property on an array after its methods were cached.
var later = [1, 2]; first(later); later.extra = 1; out.push(first(later));
print(out.join(" "));
// Number receivers.
function fixed(n) { return n.toFixed(1); }
var nums = [];
for (var j = 0; j < 3; j++) nums.push(fixed(j + 0.25));
Number.prototype.toFixed = function () { return "patched"; };
nums.push(fixed(1));
Object.defineProperty(Number.prototype, "toFixed", { get: function () { return function () { return "got"; }; }, configurable: true });
nums.push(fixed(2), fixed(NaN));
print(nums.join(" "));
