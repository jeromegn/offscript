use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn find_last_methods_follow_callback_order_receiver_and_builtin_shape() {
    let source = r#"
      function check(value, message) {
        if (!value) throw new Error('findLast: ' + message);
      }

      var sparse = [, 'middle', , 'last'];
      var seen = [];
      var found = sparse.findLast(function (value, index, object) {
        seen.push([value, index, object === sparse]);
        return false;
      });
      check(found === undefined && seen.length === 4 &&
        seen[0][0] === 'last' && seen[0][1] === 3 && seen[0][2] &&
        seen[1][0] === undefined && seen[1][1] === 2 &&
        seen[2][0] === 'middle' && seen[2][1] === 1 &&
        seen[3][0] === undefined && seen[3][1] === 0,
        'findLast visits holes from right to left and passes the original object');

      var mutation = [1, 2, 3];
      var mutationTrace = [];
      var index = mutation.findLastIndex(function (value, i) {
        mutationTrace.push(i + ':' + value);
        if (i === 2) mutation[1] = 8;
        return false;
      });
      check(index === -1 && mutationTrace.join(',') === '2:3,1:8,0:1',
        'findLastIndex captures length but reads values live');

      var receiver = { tag: 'receiver' }, receiverMatched = false;
      [5].findLast(function (value) { receiverMatched = this === receiver && value === 5; return true; }, receiver);
      check(receiverMatched, 'findLast binds the optional thisArg');
      var strictUndefined = false, sloppyUndefined = false;
      [1].findLast(function () { 'use strict'; strictUndefined = this === undefined; return true; });
      [1].findLast(function () { sloppyUndefined = this === globalThis; return true; });
      var strictNull = false, sloppyBoxed = false;
      [1].findLast(function () { 'use strict'; strictNull = this === null; return true; }, null);
      [1].findLast(function () { sloppyBoxed = typeof this === 'object' && this.valueOf() === 4; return true; }, 4);
      check(strictUndefined && sloppyUndefined && strictNull && sloppyBoxed,
        'callback calls preserve strict and sloppy this conversion');

      var metadataError = {}, metadataTouched = false;
      function metadataPredicate() { metadataTouched = true; return true; }
      Object.defineProperty(metadataPredicate, 'length', {
        configurable: true,
        get: function () { throw metadataError; }
      });
      Object.defineProperty(metadataPredicate, 'name', {
        configurable: true,
        get: function () { throw metadataError; }
      });
      var metadataErrorThrown = false;
      try { [1].findLast(metadataPredicate, receiver); }
      catch (error) { metadataErrorThrown = error === metadataError; }
      check(metadataTouched && !metadataErrorThrown,
        'thisArg invocation does not inspect callback length or name');

      var oldCall = Function.prototype.call, oldBind = Function.prototype.bind;
      var intrinsicCallWorked = false, poisonedCall = function () { throw metadataError; };
      Function.prototype.call = poisonedCall;
      Function.prototype.bind = poisonedCall;
      try {
        [7].findLast(function (value) { intrinsicCallWorked = this === receiver && value === 7; return true; }, receiver);
      } finally {
        Function.prototype.call = oldCall;
        Function.prototype.bind = oldBind;
      }
      check(intrinsicCallWorked, 'callback invocation ignores mutated call and bind properties');

      var directCallWorked = false;
      function directPredicate(value, index, array) {
        directCallWorked = this === globalThis && value === 8 && index === 0 && array[0] === 8;
        return true;
      }
      Object.defineProperty(directPredicate, 'call', {
        configurable: true,
        get: function () { throw metadataError; }
      });
      Object.defineProperty(directPredicate, 'bind', {
        configurable: true,
        get: function () { throw metadataError; }
      });
      Object.defineProperty(directPredicate, 'length', {
        configurable: true,
        get: function () { throw metadataError; }
      });
      Object.defineProperty(directPredicate, 'name', {
        configurable: true,
        get: function () { throw metadataError; }
      });
      oldCall = Function.prototype.call;
      oldBind = Function.prototype.bind;
      Function.prototype.call = poisonedCall;
      Function.prototype.bind = poisonedCall;
      try { [8].findLast(directPredicate); }
      finally {
        Function.prototype.call = oldCall;
        Function.prototype.bind = oldBind;
      }
      check(directCallWorked, 'no-thisArg path directly calls without reading callback metadata or mutable call/bind');

      var order = '';
      var arrayLike = { get length() { order += 'l'; return 0; } };
      var invalidCallbackThrew = false;
      try { Array.prototype.findLast.call(arrayLike, null); }
      catch (error) { invalidCallbackThrew = error instanceof TypeError; }
      check(invalidCallbackThrew && order === 'l', 'length is read before callback validation');
      var lengthError = {};
      var poisonedLength = { get length() { throw lengthError; } };
      var originalLengthError = false;
      try { Array.prototype.findLastIndex.call(poisonedLength, null); }
      catch (error) { originalLengthError = error === lengthError; }
      check(originalLengthError, 'length getter abrupt completion precedes callback validation');

      var bothReject = false;
      try { [].findLastIndex(false); } catch (error) { bothReject = error instanceof TypeError; }
      check(bothReject, 'findLastIndex rejects a non-callable callback even for empty input');

      var findLastDescriptor = Object.getOwnPropertyDescriptor(Array.prototype, 'findLast');
      var findLastIndexDescriptor = Object.getOwnPropertyDescriptor(Array.prototype, 'findLastIndex');
      check(Array.prototype.findLast.name === 'findLast' && Array.prototype.findLast.length === 1 &&
        Array.prototype.findLastIndex.name === 'findLastIndex' && Array.prototype.findLastIndex.length === 1,
        'builtin names and lengths');
      check(findLastDescriptor.writable && findLastDescriptor.configurable && !findLastDescriptor.enumerable &&
        findLastIndexDescriptor.writable && findLastIndexDescriptor.configurable && !findLastIndexDescriptor.enumerable,
        'builtin property descriptors');
      check(!Object.prototype.hasOwnProperty.call(Array.prototype.findLast, 'prototype') &&
        !Object.prototype.hasOwnProperty.call(Array.prototype.findLastIndex, 'prototype'),
        'builtins are nonconstructible methods');
      var constructThrew = false;
      try { new Array.prototype.findLast(function () {}); }
      catch (error) { constructThrew = error instanceof TypeError; }
      check(constructThrew, 'findLast rejects construction');

      print('array findLast ok');
    "#;

    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "array findLast ok\n"
    );
}
