import { isValid as n, add as e, isKind as o, twice } from "./a.js";
// Another module's own `k`, `x` and `m`, and its alias of Array.isArray.
var T = Array.isArray, S = Array.isArray;
S = function () { return "replaced"; };
function k(e) { return "<" + e + ">"; }
function m(e) { return e * 3; }
function x(e) {
  if (T(e)) {
    var s = "";
    for (var i = 0; i < e.length; i++) s += x(e[i]);
    return s;
  }
  return n(e) ? k(e.type) : o(e) ? "#" + m(e.n) : "" + e;
}
export function render(list) {
  var out = "";
  for (var i = 0; i < 200; i++) out = x(list) + e(i, twice(i));
  return out;
}
// Parameters that shadow the module's names: their calls take whatever they hold.
export function shadow(T, n, k) { return [T(1), n(2), k(3)].join(","); }
export function replaced(v) { return S(v); }
export function arrays(values) {
  var r = [];
  for (var i = 0; i < values.length; i++) {
    try { r.push(T(values[i])); } catch (error) { r.push(error.constructor.name); }
  }
  return r.join(",");
}
export function valid(v) {
  try { return n(v); } catch (error) { return error.message; }
}
