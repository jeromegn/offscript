function check(value, label) { if (!value) throw new Error(label); }

// Array's own name and length, configurable but not writable or enumerable.
var arrayName = Object.getOwnPropertyDescriptor(Array, 'name');
check(arrayName.value === 'Array' && !arrayName.writable && !arrayName.enumerable && arrayName.configurable, 'Array.name');
var arrayLength = Object.getOwnPropertyDescriptor(Array, 'length');
check(arrayLength.value === 1 && !arrayLength.writable && !arrayLength.enumerable && arrayLength.configurable, 'Array.length');

// Each built-in method reports its own name and specification length, and is not a constructor with a prototype.
var methods = [
  ['concat', 1], ['copyWithin', 2], ['fill', 1], ['filter', 1], ['find', 1], ['findIndex', 1],
  ['flat', 0], ['flatMap', 1], ['forEach', 1], ['join', 1], ['map', 1], ['pop', 0], ['push', 1],
  ['reduce', 1], ['reduceRight', 1], ['reverse', 0], ['shift', 0], ['slice', 2], ['some', 1],
  ['sort', 1], ['splice', 2], ['toString', 0], ['unshift', 1]
];
for (var i = 0; i < methods.length; i++) {
  var name = methods[i][0];
  var fn = Array.prototype[name];
  var nameDesc = Object.getOwnPropertyDescriptor(fn, 'name');
  check(nameDesc.value === name && !nameDesc.writable && !nameDesc.enumerable && nameDesc.configurable, name + '.name');
  var lengthDesc = Object.getOwnPropertyDescriptor(fn, 'length');
  check(lengthDesc.value === methods[i][1] && !lengthDesc.writable && !lengthDesc.enumerable && lengthDesc.configurable, name + '.length');
  check(fn.prototype === undefined, name + ' has no prototype');
}

// Array.from keeps its own name and length.
check(Object.getOwnPropertyDescriptor(Array, 'from').value.name === 'from', 'Array.from name');
check(Array.from.length === 1, 'Array.from length');
