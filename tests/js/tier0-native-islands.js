// Native expression islands borrow the same cells as bytecode and later tier-ups.
function islands(seed) {
  var log = [];
  var value = seed;
  var a = /a+/g;
  var b = /a+/g;
  a.lastIndex = 1;
  let captured = seed + 1;
  var source = { a: seed, get b() { log.push('get'); return ++value; } };
  var copy = { ...source, method() { return captured + value; }, get answer() { return value; } };
  var array = [0, ...[seed, ++value], , 9];
  function sum(a, b) { return this.offset + a + b; }
  var receiver = { offset: 10, sum: sum };
  var called = receiver.sum(...[seed, ++value]);
  var made = new Array(...[seed, value]);
  class Base { static { var localOnly = 17; this.localOnly = localOnly; } constructor(x) { this.x = x; } get answer() { return this.x + captured; } }
  class Derived extends Base {
    #extra = value;
    constructor(x) { super(x); }
    answerWithExtra() { return super.answer + this.#extra; }
    static read() { return captured; }
  }
  var instance = new Derived(seed);
  var Seen = class { static seen = this.name; };
  var Override = class { static name = 'own'; };
  var Assigned;
  Assigned = class { static seen = this.name; };
  var keyed = { ['dyn' + seed]: class { static seen = this.name; } };
  log.push(Seen.seen, Override.name, Assigned.seen, keyed['dyn' + seed].seen);
  var Named = class { static read() { return captured; } };
  {
    let captured = seed + 100;
    class Block { read() { return captured; } }
    log.push(new Block().read());
  }
  function* gen() { yield captured; yield ++value; }
  async function asyncRead() { return captured + value; }
  var generator = function* () { yield value; };
  var asyncArrow = async () => captured + arguments[0];
  var iterator = gen();
  log.push(iterator.next().value, iterator.next().value, generator().next().value);
  log.push(a !== b, b.lastIndex, copy.method(), copy.answer, array.length, 3 in array, called, made.join(':'), instance.answerWithExtra(), Derived.read(), Named.name, Named.read(), Base.localOnly, typeof localOnly);
  return { log: log.join('|'), read: function() { return captured + value; }, asyncRead: asyncRead, asyncArrow: asyncArrow };
}
for (var i = 0; i < 3; ++i) {
  var result = islands(2);
  print(result.log);
  print(result.read());
  result.asyncRead().then(function(x) { print('async ' + x); });
  result.asyncArrow().then(function(x) { print('arrow ' + x); });
}
__fsDrain();
print("tier0 native islands ok");
