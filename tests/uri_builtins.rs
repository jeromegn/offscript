use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn uri_global_builtins_follow_utf8_and_uri_reserved_character_rules() {
    let source = r#"
      function check(value, label) { if (!value) throw new Error('URI builtins: ' + label); }
      function throwsTypeError(fn) { try { fn(); } catch (error) { return error instanceof TypeError; } return false; }
      function throwsURIError(fn) { try { fn(); } catch (error) { return error instanceof URIError; } return false; }

      var names = ['encodeURI', 'encodeURIComponent', 'decodeURI', 'decodeURIComponent'];
      for (var i = 0; i < names.length; i++) {
        var name = names[i];
        var method = globalThis[name];
        var descriptor = Object.getOwnPropertyDescriptor(globalThis, name);
        check(typeof method === 'function' && method.name === name && method.length === 1,
          name + ' name and arity');
        check(!Object.prototype.hasOwnProperty.call(method, 'prototype'), name + ' is nonconstructible');
        check(descriptor.writable && !descriptor.enumerable && descriptor.configurable,
          name + ' global descriptor');
        check(throwsTypeError(function () { new method(); }), name + ' rejects construction');
      }

      check(encodeURI("https://example.test/a b?x=é#frag") ===
        'https://example.test/a%20b?x=%C3%A9#frag', 'encodeURI safe set and UTF-8');
      check(encodeURIComponent(";/?:@&=+$,# 😀") ===
        '%3B%2F%3F%3A%40%26%3D%2B%24%2C%23%20%F0%9F%98%80',
        'encodeURIComponent safe set and surrogate pair');
      check(encodeURI(";/?:@&=+$,#-_.!~*'()") === ";/?:@&=+$,#-_.!~*'()",
        'encodeURI preserves reserved and unescaped punctuation');
      var unchanged = 'https://example.test/path?key=value#fragment';
      check(encodeURI(unchanged) === unchanged && encodeURIComponent('plain-ASCII_123') === 'plain-ASCII_123',
        'safe ASCII no-change fast paths');

      var conversionOrder = '';
      var converted = {
        [Symbol.toPrimitive]: function (hint) {
          conversionOrder += hint;
          return 'a b';
        }
      };
      check(encodeURIComponent(converted) === 'a%20b' && conversionOrder === 'string',
        'one ordered ToString conversion');
      check(throwsTypeError(function () { encodeURI(Symbol('x')); }), 'ToString rejects Symbol');
      check(throwsURIError(function () { encodeURI('\uD800'); }), 'lone high surrogate rejected');
      check(throwsURIError(function () { encodeURIComponent('\uDC00'); }), 'lone low surrogate rejected');

      check(decodeURI('a%20b%2f%3F%C3%A9%F0%9F%98%80') === 'a b%2f%3Fé😀',
        'decodeURI preserves reserved escapes and decodes UTF-8');
      check(decodeURIComponent('%2f%3F%23%C3%A9%F0%9F%98%80') === '/?#é😀',
        'decodeURIComponent decodes reserved escapes and supplementary characters');
      check(decodeURI('\uD800') === '\uD800' && decodeURIComponent('\uDC00') === '\uDC00',
        'no-escape decoding preserves unpaired UTF-16 code units');
      check(decodeURI('%3b%2F%3f%3A%40%26%3D%2B%24%2C%23') ===
        '%3b%2F%3f%3A%40%26%3D%2B%24%2C%23', 'reserved escape spelling preserved');

      var oldCharCodeAt = String.prototype.charCodeAt;
      var oldIndexOf = String.prototype.indexOf;
      var oldJoin = Array.prototype.join;
      var oldDefineArrayDataProperty = __es.define_array_data_property;
      String.prototype.charCodeAt = function () { throw new Error('mutable charCodeAt observed'); };
      String.prototype.indexOf = function () { throw new Error('mutable indexOf observed'); };
      Array.prototype.join = function () { throw new Error('mutable join observed'); };
      __es.define_array_data_property = function () { throw new Error('mutable data-property helper observed'); };
      var captured = decodeURIComponent('%C3%A9');
      String.prototype.charCodeAt = oldCharCodeAt;
      String.prototype.indexOf = oldIndexOf;
      Array.prototype.join = oldJoin;
      __es.define_array_data_property = oldDefineArrayDataProperty;
      check(captured === 'é', 'captured mutable intrinsics');

      var malformed = ['%', '%2', '%GG', '%C0%AF', '%E2%28%A1', '%ED%A0%80',
        '%F4%90%80%80', '%F0%9F', '%80', '%E2%82x'];
      for (var j = 0; j < malformed.length; j++) {
        var bad = malformed[j];
        check(throwsURIError(function () { decodeURI(bad); }), 'decodeURI rejects ' + bad);
        check(throwsURIError(function () { decodeURIComponent(bad); }), 'decodeURIComponent rejects ' + bad);
      }

      print('URI builtins ok');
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
            "URI builtins ok\n",
            "optimized={optimized}"
        );
    }
}
