// CreateDynamicFunction's argument handling, for the separately compiled
// runtime only (docs/runtime-split.md). Function, AsyncFunction,
// GeneratorFunction and AsyncGeneratorFunction call this with their
// arguments as an array; __fsDynamicCompile compiles the source as a unit in
// the running store, applies newTarget's prototype and returns the function.
function __fsDynamicFunction(kind, args, newTarget) {
  var count = args.length, parameters = "", body = "";
  for (var i = 0; i < count - 1; i++) {
    // Template literals apply ToString, which rejects Symbols.
    parameters = i === 0 ? `${args[i]}` : parameters + "," + `${args[i]}`;
  }
  if (count > 0) body = `${args[count - 1]}`;
  return __fsDynamicCompile(kind, parameters, body, newTarget);
}
