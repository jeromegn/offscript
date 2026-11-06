function packedCheck(condition, message) {
  if (!condition) throw new Error(message);
}

// Preserve exact static keys and order across packed data and bytecode patches.
var packedObject = { '': 1, '\ud800': 2, '雪': 3, plain: 4 };
var packedKeys = Reflect.ownKeys(packedObject);
packedCheck(packedKeys.length === 4, 'key count');
packedCheck(packedKeys[0] === '' && packedKeys[1] === '\ud800' &&
  packedKeys[2] === '雪' && packedKeys[3] === 'plain', 'key order');

// Cold static keys must become canonical before a Map can intern their text.
function packedCold(object) {
  object.packedColdNameOnly += 1;
  return object.packedColdNameOnly;
}
var packedDynamicKey = 'packedColdName' + 'Only';
var packedMap = new Map();
packedMap.set(packedDynamicKey, 7);
var packedReceiver = {};
packedReceiver[packedDynamicKey] = 40;
for (var packedIndex = 0; packedIndex < 3; packedIndex++) {
  packedCheck(packedCold(packedReceiver) === 41 + packedIndex, 'cold static key');
}
packedCheck(packedMap.get(packedDynamicKey) === 7, 'map key identity');

function packedOuter(value) {
  return function packedInner(increment) { return value + increment; };
}
var packedOne = packedOuter(1);
var packedTwo = packedOuter(2);
packedCheck(packedOne !== packedTwo && packedOne(3) === 4 && packedTwo(3) === 5,
  'nested recipe addresses');
packedCheck(packedOne.name === 'packedInner' && packedOne.length === 1,
  'function metadata');
packedCheck(packedOne.toString().indexOf('return value + increment') !== -1,
  'source metadata');
print('packed data and names ok');
