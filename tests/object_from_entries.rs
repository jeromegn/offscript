use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn object_from_entries_obeys_iteration_key_and_property_semantics() {
    let source = r#"
      function check(value, label) { if (!value) throw new Error('Object.fromEntries: ' + label); }
      function throwsTypeError(fn) { try { fn(); } catch (error) { return error instanceof TypeError; } return false; }

      var method = Object.fromEntries;
      check(typeof method === 'function', 'exists');
      check(method.name === 'fromEntries' && method.length === 1, 'metadata');
      check(!Object.prototype.hasOwnProperty.call(method, 'prototype'), 'not constructible');
      check(throwsTypeError(function () { new method([]); }), 'constructor rejection');
      var methodDescriptor = Object.getOwnPropertyDescriptor(Object, 'fromEntries');
      check(methodDescriptor.writable && !methodDescriptor.enumerable && methodDescriptor.configurable, 'descriptor');
      check(throwsTypeError(function () { method(); }), 'missing iterable');
      check(throwsTypeError(function () { method({}); }), 'non iterable');

      var symbol = Symbol('key');
      var result = method([['x', 1], ['x', 2], [symbol, 3], ['__proto__', 4]]);
      check(result.x === 2, 'string and duplicate keys (' + result.x + '; ' + Object.keys(result).join(',') + ')');
      check(result[symbol] === 3, 'symbol key');
      check(Object.getPrototypeOf(result) === Object.prototype, 'ordinary object prototype');
      check(Object.prototype.hasOwnProperty.call(result, '__proto__') && result.__proto__ === 4, '__proto__ data property');
      check(Object.keys(result).join(',') === 'x,__proto__', 'enumerable string keys');
      var desc = Object.getOwnPropertyDescriptor(result, 'x');
      check(desc.value === 2 && desc.writable && desc.enumerable && desc.configurable, 'created data property attributes');
      desc = Object.getOwnPropertyDescriptor(result, symbol);
      check(desc.value === 3 && desc.writable && desc.enumerable && desc.configurable, 'symbol property attributes');

      // Defining a property must bypass inherited setters.
      Object.defineProperty(Object.prototype, 'fromEntriesSetterCheck', {
        configurable: true,
        set: function () { throw new Error('inherited setter invoked'); }
      });
      var ownData = method([['fromEntriesSetterCheck', 12]]);
      check(Object.prototype.hasOwnProperty.call(ownData, 'fromEntriesSetterCheck') && ownData.fromEntriesSetterCheck === 12,
        'own property definition bypasses inherited setter');
      delete Object.prototype.fromEntriesSetterCheck;

      // Entry processing reads both indexed properties before coercing the key.
      var order = '', key = {};
      key[Symbol.toPrimitive] = function (hint) { order += 'k' + hint; return 'converted'; };
      var entry = {};
      Object.defineProperty(entry, '0', { get: function () { order += '0'; return key; } });
      Object.defineProperty(entry, '1', { get: function () { order += '1'; return 9; } });
      var coerced = method([entry]);
      check(order === '01kstring' && coerced.converted === 9, 'entry and key coercion order');

      function iterableFor(entryValue, close) {
        return { [Symbol.iterator]: function () {
          var done = false;
          return {
            next: function () { if (done) return { done: true }; done = true; return { value: entryValue, done: false }; },
            return: function () { close(); return {}; }
          };
        } };
      }
      var closes = 0, marker = {};
      try { method(iterableFor(null, function () { closes++; })); throw new Error('null entry did not throw'); }
      catch (error) { check(error instanceof TypeError && closes === 1, 'null entry closes'); }
      try { method(iterableFor('ab', function () { closes++; })); throw new Error('primitive entry did not throw'); }
      catch (error) { check(error instanceof TypeError && closes === 2, 'primitive entry closes'); }
      var badKey = {};
      badKey[Symbol.toPrimitive] = function () { throw marker; };
      try { method(iterableFor([badKey, 1], function () { closes++; })); throw new Error('key conversion did not throw'); }
      catch (error) { check(error === marker && closes === 3, 'key conversion closes and preserves error'); }

      try {
        method(iterableFor([badKey, 1], function () { throw new Error('close error'); }));
        throw new Error('expected abrupt key conversion');
      } catch (error) { check(error === marker, 'original throw wins over close error'); }
      var badCloseGetter = { [Symbol.iterator]: function () {
        return { next: function () { return { value: [badKey, 1], done: false }; },
          get return() { throw new Error('close getter error'); } };
      } };
      try { method(badCloseGetter); throw new Error('expected key conversion with close getter'); }
      catch (error) { check(error === marker, 'original throw wins over close getter error'); }

      var valueMarker = {};
      var badValueEntry = {};
      Object.defineProperty(badValueEntry, '0', { value: 'value-error' });
      Object.defineProperty(badValueEntry, '1', { get: function () { throw valueMarker; } });
      try { method(iterableFor(badValueEntry, function () { closes++; })); throw new Error('value access did not throw'); }
      catch (error) { check(error === valueMarker && closes === 4, 'value access closes and preserves error'); }

      // Iterator protocol failures before an entry exists do not close it.
      var nextCloses = 0, nextMarker = {};
      var badNext = { [Symbol.iterator]: function () {
        return { next: function () { throw nextMarker; }, return: function () { nextCloses++; return {}; } };
      } };
      try { method(badNext); throw new Error('next did not throw'); }
      catch (error) { check(error === nextMarker && nextCloses === 0, 'throwing next is not closed'); }
      var doneCloses = 0, doneMarker = {};
      var badDone = { [Symbol.iterator]: function () {
        return { next: function () { var step = {}; Object.defineProperty(step, 'done', { get: function () { throw doneMarker; } }); return step; },
          return: function () { doneCloses++; return {}; } };
      } };
      try { method(badDone); throw new Error('done getter did not throw'); }
      catch (error) { check(error === doneMarker && doneCloses === 0, 'throwing done is not closed'); }

      print('Object.fromEntries ok');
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
            "Object.fromEntries ok\n",
            "optimized={optimized}"
        );
    }
}
