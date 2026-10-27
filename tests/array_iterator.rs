use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn array_iterators_follow_live_generic_array_like_state() {
    let source = r#"
      function check(value, label) { if (!value) throw new Error(label); }
      var values = Array.prototype.values;
      check(values === Array.prototype[Symbol.iterator], 'iterator aliases values');
      check(values.name === 'values' && values.length === 0, 'values metadata');
      var methodDesc = Object.getOwnPropertyDescriptor(Array.prototype, Symbol.iterator);
      check(methodDesc.value === values && methodDesc.writable && !methodDesc.enumerable && methodDesc.configurable, 'iterator descriptor');

      var array = [1, 2], iterator = array[Symbol.iterator]();
      array[0] = 10; array.push(3);
      check(iterator.next().value === 10, 'reads values when next runs');
      check(iterator.next().value === 2 && iterator.next().value === 3, 'observes appended elements');
      check(iterator.next().done && iterator.next().value === undefined, 'stable exhaustion');

      var sparse = new Array(2), holeIterator = sparse.values();
      check(holeIterator.next().value === undefined && holeIterator.next().value === undefined, 'holes yield undefined');

      var hits = 0, proto = Object.create(Array.prototype);
      Object.defineProperty(proto, '0', { get: function () { hits++; return 'inherited'; }, configurable: true });
      var inherited = new Array(1);
      Object.setPrototypeOf(inherited, proto);
      check(inherited.values().next().value === 'inherited' && hits === 1, 'hole lookup reaches inherited getter');

      var trace = '', arrayLike = {};
      Object.defineProperty(arrayLike, 'length', { get: function () { trace += 'l'; return arrayLike.limit; } });
      arrayLike[0] = 'x'; arrayLike.limit = 1;
      var generic = Array.prototype.values.call(arrayLike);
      check(trace === '', 'creation defers length read');
      check(generic.next().value === 'x' && trace === 'l', 'generic length read on next');
      arrayLike[1] = 'y'; arrayLike.limit = 2;
      check(generic.next().value === 'y' && trace === 'll', 'length stays live');
      arrayLike.limit = 1;
      check(generic.next().done && trace === 'lll', 'shrinking length ends iteration');
      arrayLike.limit = 3;
      check(generic.next().done, 'exhausted iterator does not resume');

      var keys = [4].keys(), entries = [4].entries();
      check(keys.next().value === 0, 'keys kind');
      var entry = entries.next().value;
      check(entry[0] === 0 && entry[1] === 4, 'entries kind');

      var arrayIteratorPrototype = Object.getPrototypeOf([].values());
      var iteratorPrototype = Object.getPrototypeOf(arrayIteratorPrototype);
      var stringIteratorPrototype = Object.getPrototypeOf(''[Symbol.iterator]());
      check(Object.getPrototypeOf(stringIteratorPrototype) === iteratorPrototype, 'shared IteratorPrototype ancestry');
      check(arrayIteratorPrototype.next.name === 'next' && arrayIteratorPrototype.next.length === 0, 'next metadata');
      check(Object.prototype.toString.call([].values()) === '[object Array Iterator]', 'array iterator tag');
      var typed = new Uint8Array([7]);
      check(Object.getPrototypeOf(typed.values()) === arrayIteratorPrototype, 'typed arrays share ArrayIteratorPrototype');
      check(typed.values().next().value === 7, 'typed array iterator remains functional');

      var custom = [1, 2], calls = 0;
      custom[Symbol.iterator] = function () {
        return { next: function () { calls++; return calls === 1 ? { value: 9, done: false } : { done: true }; } };
      };
      var from = Array.from(custom);
      check(from.length === 1 && from[0] === 9 && calls === 2, 'Array.from honors custom iterator');

      var arrayPrototype = Array.prototype;
      var originalIterator = Object.getOwnPropertyDescriptor(arrayPrototype, Symbol.iterator);
      var getterCalls = 0, observed = [], observedIndex = 0;
      while (observedIndex < 20) { observed.push(observedIndex); observedIndex++; }
      Object.defineProperty(arrayPrototype, Symbol.iterator, {
        configurable: true,
        get: function () { getterCalls++; observed[1] = 8; return values; }
      });
      var observedFrom = Array.from(observed);
      Object.defineProperty(arrayPrototype, Symbol.iterator, originalIterator);
      check(getterCalls === 1 && observedFrom.length === 20 && observedFrom[0] === 0 && observedFrom[1] === 8, 'iterator getter runs once before values are consumed');

      var arrayIteratorProto = Object.getPrototypeOf([].values());
      var originalNext = Object.getOwnPropertyDescriptor(arrayIteratorProto, 'next');
      var nextCalls = 0;
      Object.defineProperty(arrayIteratorProto, 'next', {
        configurable: true,
        writable: true,
        value: function () { nextCalls++; return nextCalls === 1 ? { value: 77, done: false } : { done: true }; }
      });
      var manyForNext = [], fillIndex = 0;
      while (fillIndex < 20) { manyForNext.push(fillIndex); fillIndex++; }
      var nextFrom = Array.from(manyForNext);
      Object.defineProperty(arrayIteratorProto, 'next', originalNext);
      check(nextCalls === 2 && nextFrom.length === 1 && nextFrom[0] === 77, 'Array.from observes a replaced iterator next');

      var mapThis = {}, mapCalls = 0, mappedSource = [], mapIndex = 0;
      while (mapIndex < 20) { mappedSource.push(mapIndex + 3); mapIndex++; }
      var mapped = Array.from(mappedSource, function (value, index) {
        check(this === mapThis, 'mapFn thisArg');
        mapCalls++;
        return value + index;
      }, mapThis);
      check(mapped[0] === 3 && mapped[1] === 5 && mapCalls === 20, 'Array.from applies mapper with indices');
      var badMapperThrows = false;
      try { Array.from([1], null); } catch (error) { badMapperThrows = error instanceof TypeError; }
      check(badMapperThrows, 'Array.from rejects non-callable mapper');
      check(Array.from([6], undefined)[0] === 6, 'undefined mapFn is omitted');
      var originalNextForClose = Object.getOwnPropertyDescriptor(arrayIteratorProto, 'next');
      var originalReturn = Object.getOwnPropertyDescriptor(arrayIteratorProto, 'return');
      var closeCalls = 0;
      Object.defineProperty(arrayIteratorProto, 'next', {
        configurable: true, writable: true,
        value: function () { return { value: 1, done: false }; }
      });
      Object.defineProperty(arrayIteratorProto, 'return', {
        configurable: true, writable: true,
        value: function () { closeCalls++; return {}; }
      });
      var marker = {}, mapperError;
      try { Array.from([1], function () { throw marker; }); } catch (error) { mapperError = error; }
      Object.defineProperty(arrayIteratorProto, 'next', originalNextForClose);
      if (originalReturn === undefined) delete arrayIteratorProto.return;
      else Object.defineProperty(arrayIteratorProto, 'return', originalReturn);
      check(mapperError === marker && closeCalls === 1, 'Array.from closes the iterator when mapFn throws');

      var fromSparse = Array.from(new Array(2));
      check(fromSparse.length === 2 && 0 in fromSparse && 1 in fromSparse && fromSparse[0] === undefined, 'Array.from materializes holes');

      var threw = false;
      try { Array.prototype.values.call(null); } catch (error) { threw = error instanceof TypeError; }
      check(threw, 'null receiver');
      var astralJoin = Array.prototype.join.call('\ud83d\ude00', '-');
      check(astralJoin.length === 3 && astralJoin.charCodeAt(0) === 0xd83d && astralJoin.charCodeAt(1) === 45 && astralJoin.charCodeAt(2) === 0xde00, 'join uses UTF-16 array-like indices, not string iteration');
      var iteratorTouched = false, nonIterable = { 0: 'x', length: 1 };
      nonIterable[Symbol.iterator] = function () { iteratorTouched = true; throw new Error('join must not iterate'); };
      check(Array.prototype.join.call(nonIterable) === 'x' && !iteratorTouched, 'join ignores Symbol.iterator');
      var joinTrace = '', joinLike = {};
      Object.defineProperty(joinLike, 'length', { get: function () { joinTrace += 'l'; return 1; } });
      Object.defineProperty(joinLike, '0', { get: function () { joinTrace += 'v'; return 'x'; } });
      var joinSeparator = { toString: function () { joinTrace += 's'; return '-'; } };
      check(Array.prototype.join.call(joinLike, joinSeparator) === 'x' && joinTrace === 'lsv', 'join coercion and indexed access order');
      print('array iterator ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "array iterator ok\n"
    );
}
