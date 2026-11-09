function check(ok, message) { if (!ok) throw new Error(message); }
check(Function.prototype.toString.call(Math.imul).indexOf('function imul(') === 0,
      'native source before name reflection');
// The startup name lookup must preserve names before and after reflection.
var methods = [
    [Object.keys, 'keys', 1], [Object.defineProperty, 'defineProperty', 3],
    [Function.prototype.call, 'call', 1], [Array.prototype.map, 'map', 1],
    [String.prototype.charAt, 'charAt', 1], [Math.abs, 'abs', 1],
    [Reflect.get, 'get', 2], [Promise.resolve, 'resolve', 1],
    [Uint8Array.prototype.set, 'set', 1], [Map.prototype.get, 'get', 1],
    [Set.prototype.add, 'add', 1], [RegExp.prototype.test, 'test', 1]
];
for (var i = 0; i < methods.length; i++) {
    var fn = methods[i][0], name = methods[i][1];
    check(fn.name === name && fn.length === methods[i][2], name + ' metadata');
    var keys = Reflect.ownKeys(fn);
    check(keys[0] === 'length' && keys[1] === 'name', name + ' key order');
    var descriptor = Object.getOwnPropertyDescriptor(fn, 'name');
    check(descriptor.value === name && descriptor.configurable &&
          !descriptor.writable && !descriptor.enumerable, name + ' descriptor');
    Object.defineProperty(fn, 'name', {value: '\u03bb' + i});
    check(fn.name === '\u03bb' + i, name + ' rename');
    delete fn.name;
    check(!Object.prototype.hasOwnProperty.call(fn, 'name'), name + ' delete');
}
var emptyName = Object.getOwnPropertyDescriptor(Function.prototype, 'name');
check(emptyName.value === '', 'empty name');
var later = function \u03bb(a, b) {};
check(later.name === '\u03bb' && later.length === 2, 'unit name table');
