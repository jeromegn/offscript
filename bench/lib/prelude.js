// Uniform environment loaded before every workload on every engine
// (Ferroscript, QuickJS-NG, V8 through Deno), as part of one classic script.
var __bench_global = (typeof globalThis !== 'undefined') ? globalThis : this;
if (typeof print === 'undefined') {
  __bench_global.print = function (s) { console.log(s); };
}
// Sub-millisecond clock where the engine has one; Date.now() elsewhere
// (Ferroscript has no `performance`). The object is captured now, because
// page-style workloads replace the global `performance` with a stub.
var __bench_perf = (typeof performance !== 'undefined' && typeof performance.now === 'function') ? performance : null;
var __bench_now = __bench_perf
  ? function () { return __bench_perf.now(); }
  : function () { return Date.now(); };
// The same pseudo-random stream on every engine (the generator Octane's
// base.js uses), so inputs and results do not depend on the engine.
(function () {
  var seed = 49734321;
  Math.random = function () {
    seed = ((seed + 0x7ed55d16) + (seed << 12)) & 0xffffffff;
    seed = ((seed ^ 0xc761c23c) ^ (seed >>> 19)) & 0xffffffff;
    seed = ((seed + 0x165667b1) + (seed << 5)) & 0xffffffff;
    seed = ((seed + 0xd3a2646c) ^ (seed << 9)) & 0xffffffff;
    seed = ((seed + 0xfd7046c5) + (seed << 3)) & 0xffffffff;
    seed = ((seed ^ 0xb55a4f09) ^ (seed >>> 16)) & 0xffffffff;
    return (seed & 0xfffffff) / 0x10000000;
  };
})();
