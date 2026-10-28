use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn set_is_superset_of_uses_set_like_keys_and_closes_early() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error('Set.isSupersetOf: ' + message); }
      check(new Set([1, 2]).isSupersetOf(new Set([2, 1])), 'ordinary superset');
      check(new Set().isSupersetOf(new Set()), 'empty superset');
      check(!new Set([1]).isSupersetOf(new Set([1, 2])), 'size short circuit');

      var order = [];
      var tooLarge = {
        get size() { order.push('size'); return 3; },
        get has() { order.push('has'); return function () {}; },
        get keys() { order.push('keys'); return function () { throw new Error('iterator must not be requested'); }; }
      };
      check(!new Set([1, 2]).isSupersetOf(tooLarge) && order.join(',') === 'size,has,keys',
        'Set-like record is read before size comparison');

      order = [];
      var exactOrder = new Set([1]).isSupersetOf({
        get size() { order.push('size'); return {valueOf: function () { order.push('number'); return 1; }}; },
        get has() { order.push('has'); return function () {}; },
        get keys() { order.push('keys'); return function () { order.push('keys-call'); var n = 0; return {
          next: function () { order.push('next'); return n++ === 0 ? {value: 1, done: false} : {done: true}; }
        }; }; }
      });
      check(exactOrder && order.join(',') === 'size,number,has,keys,keys-call,next,next',
        'size is coerced and has validated but never called');

      var closed = 0, calls = 0;
      var like = {
        size: 2,
        has: function () { return false; },
        keys: function () {
          return {
            next: function () { calls++; return {value: calls === 1 ? 1 : 9, done: false}; },
            return: function () { closed++; return {}; }
          };
        }
      };
      check(!new Set([1, 2, 3]).isSupersetOf(like) && calls === 2 && closed === 1,
        'keys iterator is consumed and closed on first missing value');

      var changing = new Set([1, 2]), changeCall = 0;
      var mutatingLike = {size: 2, has: function () {}, keys: function () { return {next: function () {
        changeCall++;
        if (changeCall === 1) { changing.delete(2); changing.add(3); return {value: 1, done: false}; }
        if (changeCall === 2) return {value: 3, done: false};
        return {done: true};
      }}; }};
      check(changing.isSupersetOf(mutatingLike) && changeCall === 3,
        'membership reads live receiver state after iterator mutation');

      var valueReads = 0;
      var valueResult = new Set([5]).isSupersetOf({size: 1, has: function () {}, keys: function () {
        var index = 0;
        return {next: function () {
          if (index++ !== 0) return {done: true};
          return {done: false, get value() { valueReads++; return 5; }};
        }};
      }});
      check(valueResult && valueReads === 1, 'iterator result value is read once');

      var marker = {}, caught;
      try { new Set([1]).isSupersetOf({size: 1, has: function () {}, keys: function () {
        return {next: function () { return {value: 2, done: false}; }, return: function () { throw marker; }};
      }}); } catch (error) { caught = error; }
      check(caught === marker, 'IteratorClose exception propagates');
      var closeGetMarker = {}, closeGetCaught;
      try { new Set([1]).isSupersetOf({size: 1, has: function () {}, keys: function () { return {
        next: function () { return {value: 2, done: false}; },
        get return() { throw closeGetMarker; }
      }; }}); } catch (error) { closeGetCaught = error; }
      check(closeGetCaught === closeGetMarker, 'return getter exception propagates');
      var nonCallableReturn = false;
      try { new Set([1]).isSupersetOf({size: 1, has: function () {}, keys: function () { return {
        next: function () { return {value: 2, done: false}; }, return: 1
      }; }}); } catch (error) { nonCallableReturn = error instanceof TypeError; }
      check(nonCallableReturn, 'non-callable return rejected');
      var primitiveReturn = false;
      try { new Set([1]).isSupersetOf({size: 1, has: function () {}, keys: function () { return {
        next: function () { return {value: 2, done: false}; }, return: function () { return 1; }
      }; }}); } catch (error) { primitiveReturn = error instanceof TypeError; }
      check(primitiveReturn, 'primitive return result rejected');

      function abruptDoesNotClose(kind) {
        var abrupt = {}, closedAbrupt = 0, caughtAbrupt;
        try { new Set([1]).isSupersetOf({size: 1, has: function () {}, keys: function () { return {
          get return() { closedAbrupt++; return function () { return {}; }; },
          next: function () {
            if (kind === 'next') throw abrupt;
            if (kind === 'done') return {get done() { throw abrupt; }};
            return {done: false, get value() { throw abrupt; }};
          }
        }; }}); } catch (error) { caughtAbrupt = error; }
        return caughtAbrupt === abrupt && closedAbrupt === 0;
      }
      check(abruptDoesNotClose('next') && abruptDoesNotClose('done') && abruptDoesNotClose('value'),
        'abrupt next, done and value access do not close iterator');
      check(new Set([0]).isSupersetOf({size: 1, has: function () {}, keys: function () {
        var done = false;
        return {next: function () { if (done) return {done: true}; done = true; return {value: -0, done: false}; }};
      }}), 'negative zero key matches canonical Set zero');

      var wrongReceiver = false;
      try { Set.prototype.isSupersetOf.call({}, {}); } catch (error) { wrongReceiver = error instanceof TypeError; }
      check(wrongReceiver, 'receiver brand checked');
      check(Set.prototype.isSupersetOf.name === 'isSupersetOf' && Set.prototype.isSupersetOf.length === 1,
        'builtin name and length');
      var descriptor = Object.getOwnPropertyDescriptor(Set.prototype, 'isSupersetOf');
      check(descriptor.writable && !descriptor.enumerable && descriptor.configurable, 'method descriptor');
      var constructible = true;
      try { new Set.prototype.isSupersetOf({}); } catch (error) { constructible = !(error instanceof TypeError); }
      check(!constructible, 'method is not constructible');
      print('Set.isSupersetOf ok');
    "#;
    for optimize_lookups in [false, true] {
        let artifact = compile_javascript_with_options(
            source,
            JavascriptOptions { optimize_lookups, ..Default::default() },
        )
        .unwrap();
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "Set.isSupersetOf ok\n");
    }
}
