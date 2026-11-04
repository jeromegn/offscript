function assertTier0(value, expected) { if (value !== expected) throw value; }
function makeTier0Object(value, key) {
  var result = { a: value, 'text': '\ud800x\udc00', 2: 6, __proto__: null };
  result.b = value + 1;
  result[key] = result.a + 2;
  result.a += 3;
  return result;
}
function makeTier0Array(value) {
  var result = [value, , undefined, 4];
  result[0]++;
  result[3] *= 2;
  result.extra = 7;
  return result;
}
function updateTier0Object(object, key) {
  var old = object[key]++;
  object[key] += 2;
  return old;
}
function sumTier0(a,b,c,d,e,f) { return a+b+c+d+e+f; }
function invokeTier0(object) { return object['method'](1,2,3,4,5,6); }
function doTier0Math(value) {
  var sum = 0;
  for (var i = 0; i < value; i++) sum += i;
  return sum;
}
var object = makeTier0Object(5, 'dynamic');
assertTier0(object.a, 8);
assertTier0(object.b, 6);
assertTier0(object.dynamic, 7);
assertTier0(object[2], 6);
assertTier0(object.text.charCodeAt(0), 0xd800);
assertTier0(object.text.charCodeAt(2), 0xdc00);
assertTier0(Object.getPrototypeOf(object), null);
var array = makeTier0Array(2);
assertTier0(array.length, 4);
assertTier0(1 in array, false);
assertTier0(2 in array, true);
assertTier0(array[0], 3);
assertTier0(array[3], 8);
assertTier0(array.extra, 7);
var events = '';
var key = { toString: function() { events += 'k'; return 'a'; } };
assertTier0(updateTier0Object(object, key), 8);
assertTier0(events, 'kk');
assertTier0(object.a, 11);
assertTier0(invokeTier0({ method: sumTier0 }), 21);
assertTier0(doTier0Math(100), 4950);
for (var r = 0; r < 5; r++) {
  assertTier0(makeTier0Object(r, 'x').x, r + 2);
  assertTier0(makeTier0Array(r)[0], r + 1);
}
var access = {
  value: 3,
  get current() { return this.value; },
  set current(value) { this.value = value + 1; },
  method(value) { return value + this.value; }
};
for (var m = 0; m < 4; m++) {
  access.current = m;
  assertTier0(access.current, m + 1);
  assertTier0(access.method(2), m + 3);
}
function ownTier0Literal() { return [1, 2, 3]; }
var literalSetterCalls = 0;
var originalPrototypeLength = Array.prototype.length;
Object.defineProperty(Array.prototype, '1', {
  set: function(value) { literalSetterCalls++; }, configurable: true
});
var ownLiteral = ownTier0Literal();
delete Array.prototype[1];
Array.prototype.length = originalPrototypeLength;
assertTier0(literalSetterCalls, 0);
assertTier0(ownLiteral[1], 2);
assertTier0(Object.prototype.hasOwnProperty.call(ownLiteral, 1), true);
print('tier0 objects ok');
