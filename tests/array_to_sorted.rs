use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn to_sorted_uses_stable_merge_sort_for_larger_inputs() {
    let source = r#"
      function check(value, label) { if (!value) throw new Error('Array.toSorted: ' + label); }
      function throwsTypeError(fn) { try { fn(); } catch (error) { return error instanceof TypeError; } return false; }

      var method = Array.prototype.toSorted;
      check(method.name === 'toSorted' && method.length === 1, 'metadata');
      check(!Object.prototype.hasOwnProperty.call(method, 'prototype'), 'not constructible');
      var descriptor = Object.getOwnPropertyDescriptor(Array.prototype, 'toSorted');
      check(descriptor.writable && !descriptor.enumerable && descriptor.configurable, 'method descriptor');
      check(throwsTypeError(function () { new method(); }), 'constructor rejection');

      // IsCallable(compareFn) is checked before ToObject and LengthOfArrayLike.
      var lengthReadsBeforeInvalidComparator = 0;
      var lengthMustNotBeRead = {get length() {
        lengthReadsBeforeInvalidComparator++;
        throw new Error('length read before comparator validation');
      }};
      check(throwsTypeError(function () { method.call(lengthMustNotBeRead, {}); }) &&
        lengthReadsBeforeInvalidComparator === 0,
        'non-callable comparator rejected before reading receiver length');
      check(throwsTypeError(function () { method.call(null, {}); }),
        'non-callable comparator on null receiver throws TypeError');

      // Exercise the merge-sort path, which starts at eight elements. Equal
      // comparator keys must retain their source order.
      var sourceValues = [
        {key: 2, id: 'a'}, {key: 1, id: 'b'}, {key: 2, id: 'c'},
        {key: 1, id: 'd'}, {key: 3, id: 'e'}, {key: 2, id: 'f'},
        {key: 1, id: 'g'}, {key: 3, id: 'h'}, {key: 2, id: 'i'}
      ];
      var sorted = sourceValues.toSorted(function (left, right) { return left.key - right.key; });
      check(sorted !== sourceValues && sourceValues[0].id === 'a', 'fresh result and unchanged receiver');
      check(sorted.map(function (entry) { return entry.id; }).join('') === 'bdgacfieh', 'stable merge sort');
      // Array.prototype.sort uses the same sorting helper, but writes its
      // result back to the receiver. Cover the helper's large merge path and
      // stability through that public entry point as well.
      var inPlaceValues = [
        {key: 2, id: 'a'}, {key: 1, id: 'b'}, {key: 2, id: 'c'},
        {key: 1, id: 'd'}, {key: 3, id: 'e'}, {key: 2, id: 'f'},
        {key: 1, id: 'g'}, {key: 3, id: 'h'}, {key: 2, id: 'i'}
      ];
      var inPlaceResult = inPlaceValues.sort(function (left, right) { return left.key - right.key; });
      check(inPlaceResult === inPlaceValues && inPlaceValues.map(function (entry) { return entry.id; }).join('') === 'bdgacfieh',
        'sort large merge path is stable and returns its receiver');

      var savedInheritedIndex = Object.getOwnPropertyDescriptor(Array.prototype, '1');
      try {
        Object.defineProperty(Array.prototype, '1', {value: 6, writable: true, configurable: true});
        var inheritedValues = [4, , 2, , 1, , 3, , 5];
        inheritedValues.sort(function (left, right) { return left - right; });
        check(inheritedValues.join(',') === '1,2,3,4,5,6,,,',
          'sort collects inherited indexed values and leaves trailing holes');
      } finally {
        if (savedInheritedIndex) Object.defineProperty(Array.prototype, '1', savedInheritedIndex);
        else delete Array.prototype[1];
      }

      var sortAbruptMarker = {};
      try {
        [9, 8, 7, 6, 5, 4, 3, 2, 1].sort(function () { throw sortAbruptMarker; });
        throw new Error('sort comparator exception swallowed');
      } catch (error) {
        check(error === sortAbruptMarker, 'sort comparator exception propagates on merge path');
      }
      // Cover both merge halves, including the internal slice call that omits
      // its end argument for the right half.
      check([8, 7, 6, 5, 4, 3, 2, 1].toSorted().join(',') === '1,2,3,4,5,6,7,8',
        'even-length merge split with omitted slice end');
      var comparatorThis = 'not called';
      [2, 1].toSorted(function (left, right) {
        'use strict';
        comparatorThis = this;
        return left - right;
      });
      check(comparatorThis === undefined, 'comparator is called with undefined this');

      var holey = [, 3, , 1, undefined, 2, , 0, 4];
      var holeySorted = holey.toSorted();
      check(holeySorted.length === 9 && holeySorted.join(',') === '0,1,2,3,4,,,,', 'undefined values sort last and holes become undefined');
      for (var index = 0; index < holeySorted.length; index++) check(Object.hasOwn(holeySorted, index), 'dense result');

      var order = '';
      var generic = {length: {valueOf: function () { order += 'l'; return 9; }}};
      for (var i = 0; i < 9; i++) generic[i] = 9 - i;
      var genericSorted = method.call(generic, function (left, right) { order += 'c'; return left - right; });
      check(order[0] === 'l' && order.indexOf('c') > 0 && genericSorted[0] === 1 && genericSorted[8] === 9,
        'generic receiver and length-before-comparison ordering');

      var speciesMarker = {};
      var speciesReceiver = {
        length: 2,
        0: 2,
        1: 1,
        get constructor() { throw speciesMarker; }
      };
      var speciesResult = method.call(speciesReceiver);
      check(Array.isArray(speciesResult) && speciesResult[0] === 1 && speciesResult[1] === 2,
        'intrinsic Array result without species lookup');

      var marker = {};
      try { sourceValues.toSorted(function () { throw marker; }); throw new Error('comparator exception swallowed'); }
      catch (error) { check(error === marker, 'comparator exception propagates'); }

      var order = '';
      var orderedReceiver = {
        get length() { order += 'l'; return 1; },
        get 0() { order += 'g'; return 10; }
      };
      check(throwsTypeError(function () { method.call(orderedReceiver, {}); }) && order === '',
        'comparator validation precedes length and indexed reads');

      // Sorting must not consult a mutable Array.prototype.slice after the
      // comparator starts running.
      var originalSlice = Array.prototype.slice;
      var altered = false;
      var sliced = [9, 1, 8, 2, 7, 3, 6, 4, 5].toSorted(function (left, right) {
        if (!altered) {
          altered = true;
          Array.prototype.slice = function () { throw new Error('mutable slice observed'); };
        }
        return left - right;
      });
      Array.prototype.slice = originalSlice;
      check(sliced.join(',') === '1,2,3,4,5,6,7,8,9', 'captured internal slice');

      var protectedInput = [8, 1, 7, 2, 6, 3, 5, 4, 9];
      var originalArrayConstructor = Array.prototype.constructor;
      var originalZeroDescriptor = Object.getOwnPropertyDescriptor(Array.prototype, '0');
      var indexedSetterCalls = 0;
      var speciesGetterCalls = 0;
      Object.defineProperty(Array.prototype, '0', {
        configurable: true,
        set: function () { indexedSetterCalls++; }
      });
      var originalDefineArrayDataProperty = __es.define_array_data_property;
      __es.define_array_data_property = function () { throw new Error('mutable data-property helper observed'); };
      Array.prototype.constructor = {
        get [Symbol.species]() { speciesGetterCalls++; throw new Error('species lookup observed'); }
      };
      var protectedResult = protectedInput.toSorted();
      __es.define_array_data_property = originalDefineArrayDataProperty;
      Array.prototype.constructor = originalArrayConstructor;
      if (originalZeroDescriptor) Object.defineProperty(Array.prototype, '0', originalZeroDescriptor);
      else delete Array.prototype[0];
      check(protectedResult[0] === 1 && protectedResult[8] === 9 &&
        Object.prototype.hasOwnProperty.call(protectedResult, '0'), 'own result data properties bypass inherited setters');
      check(indexedSetterCalls === 0 && speciesGetterCalls === 0,
        'internal arrays bypass indexed setters and species constructors');
      print('Array.toSorted ok');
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
            "Array.toSorted ok\n",
            "optimized={optimized}"
        );
    }
}
