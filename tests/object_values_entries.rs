use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn object_values_and_entries_follow_own_enumerable_property_semantics() {
    let source = r#"
      function check(value, label) { if (!value) throw new Error('Object.values/entries: ' + label); }
      function typeError(fn) { try { fn(); } catch (error) { return error instanceof TypeError; } return false; }

      var methods = [Object.values, Object.entries];
      var names = ['values', 'entries'];
      for (var m = 0; m < methods.length; m++) {
        var fn = methods[m], name = names[m];
        check(typeof fn === 'function' && fn.name === name && fn.length === 1, name + ' metadata');
        check(!Object.prototype.hasOwnProperty.call(fn, 'prototype'), name + ' nonconstructible');
        check(typeError(function () { new fn({}); }), name + ' constructor rejection');
        var descriptor = Object.getOwnPropertyDescriptor(Object, name);
        check(descriptor.writable && !descriptor.enumerable && descriptor.configurable, name + ' descriptor');
        check(typeError(function () { fn(null); }) && typeError(function () { fn(undefined); }), name + ' nullish errors');
      }

      var symbol = Symbol('hidden key');
      var proto = {};
      Object.defineProperty(proto, 'inherited', { enumerable: true, get: function () { throw new Error('inherited getter ran'); } });
      var input = Object.create(proto);
      input[2] = 'two'; input[0] = 'zero'; input.visible = 'visible';
      Object.defineProperty(input, 'hidden', { value: 'hidden', enumerable: false });
      input[symbol] = 'symbol';
      var actualValues = Object.values(input);
      check(actualValues.join('|') === 'zero|two|visible', 'values order and exclusions (' + actualValues.join('|') + ')');
      var pairs = Object.entries(input);
      check(pairs.length === 3 && pairs[0][0] === '0' && pairs[0][1] === 'zero' &&
        pairs[1][0] === '2' && pairs[1][1] === 'two' && pairs[2][0] === 'visible' && pairs[2][1] === 'visible',
        'entries key/value order and exclusions');

      // Snapshot all own string keys, then recheck enumerability before Get.
      var mutable = {};
      Object.defineProperty(mutable, 'first', { enumerable: true, get: function () {
        Object.defineProperty(mutable, 'becomesEnumerable', { enumerable: true });
        delete mutable.removed;
        Object.defineProperty(mutable, 'becomesHidden', { enumerable: false });
        mutable.added = 'late';
        return 'first-value';
      } });
      Object.defineProperty(mutable, 'becomesEnumerable', { value: 'now visible', enumerable: false, configurable: true });
      Object.defineProperty(mutable, 'removed', { value: 'deleted', enumerable: true, configurable: true });
      Object.defineProperty(mutable, 'becomesHidden', { value: 'hidden later', enumerable: true, configurable: true });
      var observed = Object.values(mutable);
      check(observed.join('|') === 'first-value|now visible', 'dynamic descriptor recheck and key snapshot');
      var pairObserved = Object.entries(mutable);
      check(pairObserved.length === 3 && pairObserved[0][0] === 'first' && pairObserved[1][0] === 'becomesEnumerable' &&
        pairObserved[2][0] === 'added', 'entries rechecks each call and snapshots current keys');

      var getterError = {};
      var throwsOnGet = {};
      Object.defineProperty(throwsOnGet, 'x', { enumerable: true, get: function () { throw getterError; } });
      try { Object.values(throwsOnGet); throw new Error('getter exception was swallowed'); }
      catch (error) { check(error === getterError, 'value getter exception propagation'); }
      try { Object.entries(throwsOnGet); throw new Error('entries getter exception was swallowed'); }
      catch (error) { check(error === getterError, 'entries getter exception propagation'); }

      check(Object.values('ab').join(',') === 'a,b', 'primitive string values');
      var stringEntries = Object.entries('ab');
      check(stringEntries.length === 2 && stringEntries[0][0] === '0' && stringEntries[0][1] === 'a' &&
        stringEntries[1][0] === '1' && stringEntries[1][1] === 'b', 'primitive string entries');
      check(Object.values(3).length === 0 && Object.entries(true).length === 0 && Object.values(symbol).length === 0,
        'other primitive boxing');

      var boxedString = Object('xy');
      check(Object.values(boxedString).join(',') === 'x,y' && Object.entries(boxedString)[1][1] === 'y',
        'boxed string properties');

      // Own array keys are snapshotted densely; a hole's inherited getter is
      // excluded, while an own accessor on a dense array is read normally.
      var sparse = [7, , 9], inheritedReads = 0;
      var sparsePrototype = Object.create(Array.prototype);
      Object.defineProperty(sparsePrototype, '1', { enumerable: true, get: function () { inheritedReads++; return 8; } });
      Object.setPrototypeOf(sparse, sparsePrototype);
      Object.defineProperty(sparse, '2', { enumerable: true, configurable: true, get: function () { return this[0] + 2; } });
      check(Object.values(sparse).join(',') === '7,9' && inheritedReads === 0, 'sparse array own keys and accessors');
      var sparseEntries = Object.entries(sparse);
      check(sparseEntries.length === 2 && sparseEntries[0][0] === '0' && sparseEntries[1][0] === '2' && sparseEntries[1][1] === 9,
        'sparse array entries');

      var typed = new Uint8Array([3, 4]);
      check(Object.values(typed).join(',') === '3,4', 'typed array values');
      var typedEntries = Object.entries(typed);
      check(typedEntries.length === 2 && typedEntries[0][0] === '0' && typedEntries[1][0] === '1' && typedEntries[1][1] === 4,
        'typed array entries');
      print('Object.values/entries ok');
    "#;
    for optimized in [false, true] {
        let artifact = compile_javascript_with_options(
            source,
            JavascriptOptions {
                optimize_lookups: optimized,
                optimize_call_arguments: optimized,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            execute_javascript(&artifact.wasm).unwrap(),
            "Object.values/entries ok\n",
            "optimized={optimized}"
        );
    }
}
