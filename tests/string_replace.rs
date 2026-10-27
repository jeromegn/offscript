use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn string_replace_literal_protocol_coercion_and_substitution() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error('String.replace: ' + message); }
      check('a.b.a'.replace('.', '$&!') === 'a.!b.a', 'replace first literal match');
      check('abc'.replace('b', '$$-$&-$`-$\'-$1-$<x>') === 'a$-b-a-c-$1-$<x>c', 'replacement tokens without captures');
      check('abc'.replace('', '-') === '-abc', 'empty search');
      check('abc'.replace('z', { toString: function () { return 'x'; } }) === 'abc', 'replacement converts even without a match');

      var order = '';
      var receiver = { toString: function () { order += 'r'; return 'abc'; } };
      var search = { toString: function () { order += 's'; return 'b'; } };
      var replacement = { toString: function () { order += 'p'; return 'X'; } };
      check(String.prototype.replace.call(receiver, search, replacement) === 'aXc' && order === 'rps',
        'receiver then replacement then search coercion');

      var callbackThis, callbackArgs;
      var result = 'aba'.replace('b', function (match, position, input) {
        callbackThis = this;
        callbackArgs = [match, position, input];
        return 'X';
      });
      check(result === 'aXa' && callbackArgs[0] === 'b' && callbackArgs[1] === 1 && callbackArgs[2] === 'aba',
        'callback receives match, position, and input');
      check(callbackThis === globalThis, 'sloppy callback receives global this');
      var strictThis;
      'a'.replace('a', function () { 'use strict'; strictThis = this; return 'x'; });
      check(strictThis === undefined, 'strict callback receives undefined this');

      var protocolOrder = '';
      var customSearch = {};
      customSearch[Symbol.replace] = function (input, replacementValue) {
        protocolOrder += 'm';
        check(input === receiver && replacementValue === replacement, 'protocol receives original arguments');
        return 'custom';
      };
      check(String.prototype.replace.call(receiver, customSearch, replacement) === 'custom' && protocolOrder === 'm',
        'custom @@replace dispatch precedes coercions');
      String.prototype[Symbol.replace] = function () { return 'object wrapper protocol'; };
      check('abc'.replace('x', 'y') === 'abc', 'primitive search skips prototype @@replace');
      check('abc'.replace(Object('x'), 'y') === 'object wrapper protocol', 'object search observes prototype @@replace');
      delete String.prototype[Symbol.replace];

      var badProtocol = {};
      badProtocol[Symbol.replace] = 1;
      var nonCallableRejected = false;
      try { 'abc'.replace(badProtocol, 'x'); } catch (error) { nonCallableRejected = error instanceof TypeError; }
      check(nonCallableRejected, 'non-callable @@replace throws');
      var getterObserved = false;
      var throwingSearch = {};
      Object.defineProperty(throwingSearch, Symbol.replace, { get: function () { getterObserved = true; throw 17; } });
      var abruptPreserved = false;
      try { String.prototype.replace.call(receiver, throwingSearch, replacement); } catch (error) { abruptPreserved = error === 17; }
      check(getterObserved && abruptPreserved && order === 'rps', '@@replace getter runs before string coercions');
      var nullReceiverRejected = false;
      try { String.prototype.replace.call(null, customSearch, replacement); } catch (error) { nullReceiverRejected = error instanceof TypeError; }
      check(nullReceiverRejected, 'null receiver rejected before protocol lookup');

      check(String.prototype.replace.name === 'replace' && String.prototype.replace.length === 2, 'builtin metadata');
      check(!Object.prototype.hasOwnProperty.call(String.prototype.replace, 'prototype'), 'method is not a constructor');
      var constructorRejected = false;
      try { new String.prototype.replace(); } catch (error) { constructorRejected = error instanceof TypeError; }
      check(constructorRejected, 'cannot construct method');
      print('String.replace ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "String.replace ok\n"
    );
}
