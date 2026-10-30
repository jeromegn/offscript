// A declared function or generator is named by its binding identifier.
function check(value, label) { if (!value) throw new Error(label); }
function func() {}
function* gen() {}
async function asyncFunc() {}
check(func.name === 'func', 'function declaration name: ' + func.name);
check(gen.name === 'gen', 'generator declaration name: ' + gen.name);
check(asyncFunc.name === 'asyncFunc', 'async declaration name: ' + asyncFunc.name);
var before = Object.getOwnPropertyDescriptor(func, 'name');
check(before.writable === false && before.enumerable === false && before.configurable === true, 'function name attributes');
func.name = 'changed';
check(func.name === 'func', 'function name is not writable');
