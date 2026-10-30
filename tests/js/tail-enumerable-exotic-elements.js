function check(value, label) { if (!value) throw new Error(label); }
// propertyIsEnumerable sees dense array elements, String indices and
// RegExp match indices, which are not stored in the property map.
check([[1]].propertyIsEnumerable('0'), 'dense array element');
check(![1].propertyIsEnumerable('length'), 'array length is not enumerable');
check('ab'.propertyIsEnumerable('0'), 'String index');
check(!'ab'.propertyIsEnumerable('5'), 'missing String index');
var match = /b(c)/d.exec('abcd');
check(match.indices.propertyIsEnumerable('0'), 'match indices element');
check(match.indices.propertyIsEnumerable('1'), 'match indices second element');
var descriptor = Object.getOwnPropertyDescriptor(match.indices, '0');
check(descriptor.enumerable && descriptor.writable && descriptor.configurable, 'match indices descriptor');
