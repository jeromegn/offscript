// CreateDynamicFunction's argument handling, for the separately compiled
// runtime only (docs/runtime-split.md). Function, AsyncFunction,
// GeneratorFunction and AsyncGeneratorFunction call __es.dynamic_function
// with their arguments as an array; the native __es.dynamic_compile compiles
// the source as a unit in the running store, applies newTarget's prototype
// and returns the function. Both live on the private __es object, not on
// globalThis (tests/js/prelude_globals.js).
(function () {
  var compile = __es.dynamic_compile;
  __es.dynamic_function = function (kind, args, newTarget) {
    var count = args.length, parameters = "", body = "";
    for (var i = 0; i < count - 1; i++) {
      // Template literals apply ToString, which rejects Symbols.
      parameters = i === 0 ? `${args[i]}` : parameters + "," + `${args[i]}`;
    }
    if (count > 0) body = `${args[count - 1]}`;
    return compile(kind, parameters, body, newTarget);
  };
})();
