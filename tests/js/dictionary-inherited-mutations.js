// One read site alternates narrow and dictionary receivers, then observes
// changes anywhere in an inherited chain and Proxy [[Get]] receivers.
function check(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ': ' + actual);
}
function wide(proto) {
  var object = Object.create(proto);
  for (var i = 0; i < 70; i++) object['key' + i] = i;
  return object;
}
function read(object) { return object.answer; }
var holder = { answer: 1 };
var middle = Object.create(holder);
var dictionary = wide(middle), compact = Object.create(middle);
var otherDictionary = wide({ answer: 20 });
for (var i = 0; i < 30; i++) {
  check(read(dictionary), 1, 'dictionary inherited');
  check(read(otherDictionary), 20, 'another dictionary prototype at the same site');
  check(read(compact), 1, 'compact inherited at the same site');
}
middle.answer = 2;
check(read(dictionary), 2, 'nearer prototype gains the name');
delete middle.answer;
holder.answer = 3;
check(read(dictionary), 3, 'holder value replaced');
Object.defineProperty(holder, 'answer', {
  configurable: true,
  get: function () { return this.key1 + 10; }
});
check(read(dictionary), 11, 'getter uses original receiver');
Object.defineProperty(dictionary, 'answer', { value: 5, configurable: true });
check(read(dictionary), 5, 'own descriptor shadows cached getter');
delete dictionary.answer;
check(read(dictionary), 11, 'deleting own shadow reveals getter');
delete holder.answer;
for (var i = 0; i < 30; i++) check(read(dictionary), undefined, 'cached absence');
Object.setPrototypeOf(middle, { answer: 6 });
check(read(dictionary), 6, 'intervening prototype replaced after absence');

var gets = 0, lastReceiver;
var proxy = new Proxy({ answer: 7 }, {
  get: function (target, key, receiver) {
    gets++;
    lastReceiver = receiver;
    return Reflect.get(target, key, receiver);
  }
});
Object.setPrototypeOf(middle, proxy);
for (var i = 0; i < 30; i++) {
  check(read(dictionary), 7, 'Proxy prototype');
  check(lastReceiver, dictionary, 'Proxy receiver');
  check(read(compact), 7, 'compact receiver with Proxy prototype');
  check(lastReceiver, compact, 'compact Proxy receiver');
}
check(gets, 60, 'every Proxy read traps');
Object.setPrototypeOf(middle, { answer: 8 });
check(read(dictionary), 8, 'plain prototype after Proxy');
