use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn collection_iterator_next_requires_its_iterator_receiver() {
    let source = r#"
      function check(value, label) { if (!value) throw new Error(label); }
      function rejectsBorrowedNext(iterator, label) {
        var threw = false;
        try { iterator.next.call({}); }
        catch (error) { threw = error instanceof TypeError; }
        check(threw, label);
      }

      var map = new Map([[1, 'one'], [2, 'two']]);
      var mapIterators = [map.keys(), map.values(), map.entries(), map[Symbol.iterator]()];
      for (var i = 0; i < mapIterators.length; i++) {
        rejectsBorrowedNext(mapIterators[i], 'Map iterator brand ' + i);
        check(!mapIterators[i].next().done, 'valid Map iterator receiver ' + i);
      }
      check(mapIterators[0].next.name === 'next' && mapIterators[0].next.length === 0,
        'Map iterator next metadata');
      var iteratorPrototype = Object.getPrototypeOf(Object.getPrototypeOf([][Symbol.iterator]()));
      var mapIteratorPrototype = Object.getPrototypeOf(mapIterators[0]);
      var mapNext = Object.getOwnPropertyDescriptor(mapIteratorPrototype, 'next');
      var mapIdentity = Object.getOwnPropertyDescriptor(iteratorPrototype, Symbol.iterator);
      check(mapNext.value === mapIterators[0].next && mapNext.writable &&
        !mapNext.enumerable && mapNext.configurable,
        'Map iterator prototype next descriptor');
      check(!Object.prototype.hasOwnProperty.call(mapNext.value, 'prototype') &&
        Object.getOwnPropertyNames(mapNext.value).join(',') === 'length,name',
        'Map next is a nonconstructible built-in-shaped method');
      var mapConstructThrew = false;
      try { new mapNext.value(); } catch (error) { mapConstructThrew = error instanceof TypeError; }
      check(mapConstructThrew, 'Map next rejects construction');
      check(Object.getOwnPropertyDescriptor(mapIterators[0], 'next') === undefined &&
        Object.getOwnPropertyDescriptor(mapIterators[0], Symbol.iterator) === undefined,
        'Map iterator methods are inherited');
      check(Object.getPrototypeOf(mapIteratorPrototype) === iteratorPrototype,
        'Map iterator prototype inherits IteratorPrototype');
      var mapTag = Object.getOwnPropertyDescriptor(mapIteratorPrototype, Symbol.toStringTag);
      check(mapTag.value === 'Map Iterator' && !mapTag.writable &&
        !mapTag.enumerable && mapTag.configurable,
        'Map iterator prototype tag descriptor');
      check(mapIdentity.value.name === '[Symbol.iterator]' && mapIdentity.writable &&
        !mapIdentity.enumerable && mapIdentity.configurable,
        'shared iterator identity descriptor');
      check(!Object.prototype.hasOwnProperty.call(mapIdentity.value, 'prototype') &&
        Object.getOwnPropertyNames(mapIdentity.value).join(',') === 'length,name',
        'shared iterator identity is nonconstructible');
      var identityConstructThrew = false;
      try { new mapIdentity.value(); } catch (error) { identityConstructThrew = error instanceof TypeError; }
      check(identityConstructThrew, 'iterator identity rejects construction');
      var undefinedReceiverResult, undefinedReceiverError;
      try { undefinedReceiverResult = mapIdentity.value.call(undefined); }
      catch (error) { undefinedReceiverError = error; }
      check(mapIterators[0][Symbol.iterator]() === mapIterators[0] &&
        undefinedReceiverError === undefined && undefinedReceiverResult === undefined,
        'iterator identity method preserves its receiver');
      var arrayIterator = [1][Symbol.iterator]();
      var stringIterator = 'a'[Symbol.iterator]();
      var generator = (function* () { yield 7; })();
      check(Object.getPrototypeOf(arrayIterator)[Symbol.iterator] === mapIdentity.value,
        'Array inherits shared iterator identity');
      check(Object.getPrototypeOf(stringIterator)[Symbol.iterator] === mapIdentity.value,
        'String inherits shared iterator identity');
      check(Object.getPrototypeOf(Object.getPrototypeOf(Object.getPrototypeOf(generator))) === iteratorPrototype,
        'Generator inherits shared IteratorPrototype');
      check(Object.getOwnPropertyDescriptor(
        Object.getPrototypeOf(Object.getPrototypeOf(generator)), Symbol.iterator) === undefined,
        'GeneratorPrototype inherits rather than shadows iterator identity');
      check(generator[Symbol.iterator] === mapIdentity.value,
        'Generator inherits shared iterator identity');
      check(mapIdentity.value.call(null) === null,
        'shared identity method preserves a null receiver');
      check(arrayIterator[Symbol.iterator]() === arrayIterator,
        'Array iterator identity preserves receiver');
      check(stringIterator[Symbol.iterator]() === stringIterator,
        'String iterator identity preserves receiver');
      check(generator[Symbol.iterator]() === generator,
        'Generator iterator identity preserves receiver');
      check(generator === generator &&
        generator !== (function* () { yield 7; })(),
        'Generator strict equality uses reference identity');
      var promise = Promise.resolve(7);
      check(promise === promise && promise !== Promise.resolve(7),
        'Promise strict equality uses reference identity');
      check(arrayIterator.next().value === 1 && stringIterator.next().value === 'a' &&
        mapIterators[0].next().value === 2 && generator.next().value === 7,
        'array, string, Map and generator iterators retain ordinary iteration');
      check(Object.prototype.toString.call(mapIterators[0]) === '[object Map Iterator]',
        'Map iterator tag');
      check(!mapIterators[0].next.call(mapIterators[1]).done,
        'Map next accepts another branded Map iterator');

      var set = new Set(['one', 'two']);
      var setIterators = [set.keys(), set.values(), set.entries(), set[Symbol.iterator]()];
      for (var j = 0; j < setIterators.length; j++) {
        rejectsBorrowedNext(setIterators[j], 'Set iterator brand ' + j);
        check(!setIterators[j].next().done, 'valid Set iterator receiver ' + j);
      }
      check(!setIterators[0].next.call(setIterators[1]).done,
        'Set next accepts another branded Set iterator');
      check(setIterators[0].next.name === 'next' && setIterators[0].next.length === 0,
        'Set iterator next metadata');
      var setIteratorPrototype = Object.getPrototypeOf(setIterators[0]);
      check(mapIteratorPrototype !== setIteratorPrototype &&
        mapNext.value !== setIteratorPrototype.next,
        'Map and Set iterator prototypes have distinct next methods');
      var setNext = Object.getOwnPropertyDescriptor(setIteratorPrototype, 'next');
      var setTag = Object.getOwnPropertyDescriptor(setIteratorPrototype, Symbol.toStringTag);
      check(Object.getPrototypeOf(setIteratorPrototype) === iteratorPrototype &&
        setNext.value === setIterators[0].next && setNext.writable &&
        !setNext.enumerable && setNext.configurable,
        'Set iterator prototype next descriptor');
      check(!Object.prototype.hasOwnProperty.call(setNext.value, 'prototype') &&
        Object.getOwnPropertyNames(setNext.value).join(',') === 'length,name',
        'Set next is a nonconstructible built-in-shaped method');
      var setConstructThrew = false;
      try { new setNext.value(); } catch (error) { setConstructThrew = error instanceof TypeError; }
      check(setConstructThrew, 'Set next rejects construction');
      check(setTag.value === 'Set Iterator' && !setTag.writable &&
        !setTag.enumerable && setTag.configurable,
        'Set iterator prototype tag descriptor');
      check(Object.getOwnPropertyDescriptor(setIterators[0], 'next') === undefined &&
        Object.getOwnPropertyDescriptor(setIterators[0], Symbol.iterator) === undefined,
        'Set iterator methods are inherited');
      check(Object.prototype.toString.call(setIterators[0]) === '[object Set Iterator]',
        'Set iterator tag');
      var wrongBrandThrew = false;
      try { mapIterators[0].next.call(setIterators[0]); }
      catch (error) { wrongBrandThrew = error instanceof TypeError; }
      check(wrongBrandThrew, 'Map next rejects a Set iterator');

      var mutationSet = new Set([1]), mutationIterator = mutationSet.values();
      var originalSetNext = setIteratorPrototype.next;
      setIteratorPrototype.next = function () { return { value: 9, done: false }; };
      check(mutationIterator.next().value === 9,
        'existing Set iterators observe prototype method replacement');
      setIteratorPrototype.next = originalSetNext;
      mutationIterator.next = function () { return { value: 8, done: false }; };
      check(mutationIterator.next().value === 8 && delete mutationIterator.next &&
        mutationIterator.next === originalSetNext,
        'iterator instances can shadow and restore inherited next');

      var iterator = map.keys();
      var forged = Object.create(iterator), forgedThrew = false;
      try { forged.next(); } catch (error) { forgedThrew = error instanceof TypeError; }
      check(forgedThrew, 'inherited next rejects an object without the iterator slot');
      var exhausted = map.keys();
      exhausted.next(); exhausted.next();
      check(exhausted.next().done && exhausted.next().done,
        'completion releases the Map reference and remains stable');
      print('collection iterator brands ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "collection iterator brands ok\n"
    );
}
