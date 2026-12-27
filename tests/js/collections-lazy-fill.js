// The Map and Set constructors read set/add, then the iterator method, and
// only for an iterable; iteration keeps its own receiver and adder.
function show(label, value) { console.log(label + ': ' + JSON.stringify(value)); }
function attempt(run) {
  try { run(); return 'no error'; }
  catch (error) { return error instanceof Error ? error.name : 'thrown ' + String(error); }
}
var kinds = [
  { name: 'Map', C: Map, adder: 'set', item: function (v) { return [v, v + '!']; } },
  { name: 'Set', C: Set, adder: 'add', item: function (v) { return v; } }
];
kinds.forEach(function (kind) {
  var C = kind.C, adder = kind.adder, item = kind.item, prototype = C.prototype;
  function label(text) { return kind.name + ' ' + text; }
  var original = Object.getOwnPropertyDescriptor(prototype, adder), log = [];
  function withAdder(descriptor, run) {
    Object.defineProperty(prototype, adder, Object.assign({ configurable: true }, descriptor));
    try { return run(); } finally { Object.defineProperty(prototype, adder, original); }
  }
  // An iterator over `values` that logs each observable step.
  function source(values, options) {
    options = options || {};
    var index = 0, result = {};
    Object.defineProperty(result, Symbol.iterator, { get: function () {
      log.push('get iterator');
      return function () {
        log.push('open');
        return {
          get next() {
            log.push('get next');
            return function () {
              log.push('next');
              if (options.next) throw 'next';
              if (index >= values.length) return { done: true };
              var value = values[index++];
              return { done: false, get value() { if (options.value) throw 'value'; return value; } };
            };
          },
          get return() {
            log.push('get return');
            return function () { log.push('return'); if (options.close) throw 'close'; return {}; };
          }
        };
      };
    } });
    return result;
  }
  function logged(run) { log = []; var result = run(); return [result, log.join(', ')]; }

  // Empty calls read neither property.
  show(label('empty'), withAdder({ get: function () { throw 'adder read'; } }, function () {
    return [attempt(function () { new C(); }), attempt(function () { new C(undefined); }),
      attempt(function () { new C(null); }), attempt(function () { new C([]); })];
  }));
  show(label('empty, not callable'), withAdder({ value: 1 }, function () {
    return [new C().size, new C(null).size, attempt(function () { new C([]); })];
  }));
  show(label('without new'), [attempt(function () { C(); }), attempt(function () { C([]); })]);
  var one = new C(), two = new C();
  one[adder](1, 1);
  show(label('empty instances'), [one.size, two.size, one !== two, Object.getPrototypeOf(two) === prototype]);

  show(label('length'), Object.getOwnPropertyDescriptor(C, 'length'));

  // The adder is read and checked before the iterator method.
  show(label('order'), withAdder({ get: function () { log.push('get adder'); return original.value; } }, function () {
    return logged(function () { return new C(source([item(1), item(2)])).size; });
  }));
  show(label('adder throws'), withAdder({ get: function () { throw 'adder'; } }, function () {
    return logged(function () { return attempt(function () { new C(source([])); }); });
  }));
  show(label('adder not callable'), withAdder({ value: {} }, function () {
    return logged(function () { return attempt(function () { new C(source([])); }); });
  }));
  show(label('not iterable'), [attempt(function () { new C(1); }), attempt(function () { new C({}); }),
    attempt(function () { var values = [item(1)]; values[Symbol.iterator] = null; new C(values); }),
    attempt(function () { new C({ get [Symbol.iterator]() { throw 'method'; } }); })]);

  // The adder read first is used throughout, with the new object as receiver.
  var receivers = [];
  var built = withAdder({ writable: true, value: function (a, b) {
    receivers.push(this);
    prototype[adder] = function () { throw 'replaced'; };
    // Another construction has its own receiver and adder.
    var inner = new C();
    original.value.call(inner, 'inner', 0);
    return original.value.call(this, a, b);
  } }, function () { return new C([item('a'), item('b'), item('a')]); });
  show(label('adder once'), [[...built], receivers.length, receivers.every(function (r) { return r === built; })]);

  // Subclasses: an overriding method, nested constructions, and newTarget.
  var Doubled = kind.name === 'Map'
    ? class extends Map { set(k, v) { this.nested = new Doubled(k === 'x' ? [['y', 0], ['z', 0]] : null); return super.set(k + k, v); } }
    : class extends Set { add(v) { this.nested = new Doubled(v === 'x' ? ['y', 'z'] : null); return super.add(v + v); } };
  var doubled = new Doubled([item('x')]);
  show(label('subclass'), [[...doubled], [...doubled.nested], doubled instanceof Doubled, new Doubled().size]);
  function Target() {}
  Target.prototype = Object.create(prototype);
  Target.prototype[adder] = function () { log.push(this instanceof Target); };
  show(label('newTarget'), logged(function () {
    var made = Reflect.construct(C, [[item(1), item(2)]], Target);
    return [Object.getOwnPropertyDescriptor(prototype, 'size').get.call(made), Object.getPrototypeOf(made) === Target.prototype];
  }));

  // The iterator is closed when adding throws, not when stepping it does.
  function failing(options, values) {
    return logged(function () { return attempt(function () { new C(source(values || [item(1), item(2)], options)); }); });
  }
  var throwing = { value: function () { throw 'add'; } };
  show(label('add throws'), withAdder(throwing, function () { return failing(); }));
  show(label('add and return throw'), withAdder(throwing, function () { return failing({ close: true }); }));
  show(label('next throws'), failing({ next: true }));
  show(label('value throws'), failing({ value: true }));

  // Arrays, whose elements may be added directly, and a replaced next.
  show(label('array'), [...new C([item(1), item(2), item(1)])]);
  show(label('array adder throws'), withAdder(throwing, function () { return attempt(function () { new C([item(1)]); }); }));
  var iteratorPrototype = Object.getPrototypeOf([][Symbol.iterator]()), next = iteratorPrototype.next, steps = 0;
  iteratorPrototype.next = function () { steps++; return next.call(this); };
  var patched;
  try { patched = new C([item(1), item(2)]); } finally { iteratorPrototype.next = next; }
  show(label('patched next'), [patched.size, steps]);
  show(label('copy'), [...new C(new C([item(1), item(2)]))]);

  if (kind.name === 'Map') {
    show('Map entry not an object', [failing({}, [1]), failing({ close: true }, [1]), attempt(function () { new Map([1]); })]);
    show('Map entry getter', failing({}, [{ get 0() { log.push('key'); return 1; }, get 1() { log.push('value'); throw 'entry'; } }]));
  }
});
