// Same-realm compilation only. This API never creates a context or adds
// authority to the caller. Only the runtime's existing compiler can run it.
const core = __es.node_core;
const V = core.validators;

function unsupported(option) {
  throw core.errors.makeNodeError(Error, 'ERR_NOT_IMPLEMENTED',
    'vm.compileFunction does not support ' + option);
}

// Parameters must be individual names. Reject expressions and delimiters
// that a Function constructor would otherwise parse as parameter syntax.
function validName(name) {
  if (!name.length) return false;
  for (let i = 0; i < name.length; i++) {
    const c = name.charCodeAt(i);
    if (c === 36 || c === 95 || (c >= 65 && c <= 90) || (c >= 97 && c <= 122)
      || (i > 0 && c >= 48 && c <= 57)) continue;
    return false;
  }
  return true;
}

export function compileFunction(code, params = [], options = undefined) {
  V.validateString(code, 'code');
  V.validateArray(params, 'params');
  if (options !== undefined) {
    V.validateObject(options, 'options');
    // Reject inherited context options too. Silently ignoring them would
    // compile code in a different realm than the caller requested.
    if ('parsingContext' in options || 'contextExtensions' in options)
      unsupported('contexts');
    for (const key of Reflect.ownKeys(options)) {
      if (key !== 'filename') unsupported(String(key));
    }
    if (options.filename !== undefined) V.validateString(options.filename, 'options.filename');
  }
  const count = params.length;
  const args = new Array(count + 1);
  for (let i = 0; i < count; i++) {
    const name = params[i];
    V.validateString(name, 'params[' + i + ']');
    if (!validName(name)) throw core.errors.ERR_INVALID_ARG_VALUE('params[' + i + ']', name);
    args[i] = name;
  }
  args[count] = code;
  return core.compileFunction(args);
}

export default { compileFunction };
