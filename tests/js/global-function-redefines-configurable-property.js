// CreateGlobalFunctionBinding: a function declaration over an existing configurable
// global property (a built-in such as parseInt, configurable and not enumerable)
// redefines it as a fresh data property, writable and enumerable and not
// configurable. A var declaration over the same property leaves its attributes.
function check(value, label) { if (!value) throw new Error(label); }
var before = Object.getOwnPropertyDescriptor(globalThis, 'isNaN');
check(before.enumerable === false && before.configurable === true, 'built-in global starts configurable');
var parseIntBefore = Object.getOwnPropertyDescriptor(globalThis, 'parseInt');
check(typeof parseIntBefore.value === 'function', 'built-in parseInt is a function');
function parseInt() { return 42; }
var parseIntAfter = Object.getOwnPropertyDescriptor(globalThis, 'parseInt');
check(parseIntAfter.enumerable === true, 'redefined property is enumerable');
check(parseIntAfter.configurable === false, 'redefined property is not configurable');
check(parseIntAfter.writable === true, 'redefined property is writable');
check(globalThis.parseInt() === 42 && parseInt() === 42, 'the new function is the value');
var threw = false;
try { Object.defineProperty(globalThis, 'parseInt', { value: 1, configurable: true }); }
catch (error) { threw = error instanceof TypeError; }
check(threw, 'the redefined property cannot be made configurable again');
var isNaNBefore = Object.getOwnPropertyDescriptor(globalThis, 'isNaN');
var isNaN;
var isNaNAfter = Object.getOwnPropertyDescriptor(globalThis, 'isNaN');
check(isNaNAfter.enumerable === isNaNBefore.enumerable && isNaNAfter.configurable === isNaNBefore.configurable,
      'a var declaration keeps the attributes');
