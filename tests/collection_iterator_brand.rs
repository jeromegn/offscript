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
      var mapNext = Object.getOwnPropertyDescriptor(mapIterators[0], 'next');
      var mapIdentity = Object.getOwnPropertyDescriptor(mapIterators[0], Symbol.iterator);
      check(mapNext.writable && mapNext.enumerable && mapNext.configurable,
        'Map iterator next own-property descriptor');
      check(mapIdentity.value.name === '[Symbol.iterator]' && mapIdentity.writable &&
        mapIdentity.enumerable && mapIdentity.configurable,
        'Map iterator identity own-property descriptor');
      check(mapIdentity.value.call(undefined) === undefined,
        'iterator identity method preserves an undefined receiver');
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
      var wrongBrandThrew = false;
      try { mapIterators[0].next.call(setIterators[0]); }
      catch (error) { wrongBrandThrew = error instanceof TypeError; }
      check(wrongBrandThrew, 'Map next rejects a Set iterator');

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
