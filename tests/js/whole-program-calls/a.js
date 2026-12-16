// A minified-style library: the one-letter names its functions use recur in
// every other module of the graph (docs/whole-program-call-inlining.md).
var g = Array.isArray, u = 0;
/** @type {(n: any) => boolean} */
var t;
function x(e) { return null != e && void 0 === e.constructor; }
function k(e, r) { return e + r; }
function m(e) { return k(e, 1) * 2; }
t = function (n) { return null !== n && "object" == typeof n && 1 === n.kind; };
export function h(n) { return g(n) ? n.length : -1; }
export function count() { return u; }
export function bump() { u++; }
export { x as isValid, t as isKind, k as add, m as twice, g as isArr };
