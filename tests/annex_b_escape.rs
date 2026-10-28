use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn annex_b_escape_and_unescape_follow_utf16_and_global_builtin_semantics() {
    let source = r#"
      function check(value, label) { if (!value) throw new Error('Annex B escape: ' + label); }
      function throwsType(callback) { try { callback(); } catch (error) { return error instanceof TypeError; } return false; }
      var escape, unescape;
      check(typeof escape === 'function' && typeof unescape === 'function', 'globals installed');
      check(escape.name === 'escape' && unescape.name === 'unescape' && escape.length === 1 && unescape.length === 1,
        'function metadata');
      check(!Object.prototype.hasOwnProperty.call(escape, 'prototype') &&
        !Object.prototype.hasOwnProperty.call(unescape, 'prototype'), 'nonconstructible builtins');
      check(throwsType(function () { new escape(); }) && throwsType(function () { new unescape(); }),
        'constructor calls rejected');
      var escapeDescriptor = Object.getOwnPropertyDescriptor(globalThis, 'escape');
      var unescapeDescriptor = Object.getOwnPropertyDescriptor(globalThis, 'unescape');
      check(escapeDescriptor.writable && escapeDescriptor.configurable && !escapeDescriptor.enumerable &&
        unescapeDescriptor.writable && unescapeDescriptor.configurable && !unescapeDescriptor.enumerable,
        'global property attributes');

      check(escape('AZaz09@*+-./_') === 'AZaz09@*+-./_', 'unescaped ASCII set');
      check(escape(" !#$%&'(),:;=?[]^`{}|~") ===
        '%20%21%23%24%25%26%27%28%29%2C%3A%3B%3D%3F%5B%5D%5E%60%7B%7D%7C%7E',
        'two-digit uppercase hexadecimal escapes');
      var unicode = 'éΩ😀';
      check(escape(unicode) === '%E9%u03A9%uD83D%uDE00' && unescape(escape(unicode)) === unicode,
        'UTF-16 code-unit handling including surrogate pairs');
      check(unescape('%41%u0042%U0043%ZZ%2') === 'AB%U0043%ZZ%2',
        'valid forms decode and malformed or uppercase-u forms remain unchanged');
      check(unescape('%00%ff%u0000%uFFFF') === '\0ÿ\0\uffff' &&
        unescape('%u1%u0G00%4G%') === '%u1%u0G00%4G%',
        'zero and maximum code units decode; incomplete and nonhex forms remain unchanged');
      check(escape() === 'undefined' && unescape() === 'undefined', 'missing arguments convert as undefined');

      var trace = '';
      var coercible = { [Symbol.toPrimitive]: function (hint) { trace += hint; return 'a b'; } };
      check(escape(coercible) === 'a%20b' && trace === 'string', 'ToString conversion order');
      trace = '';
      check(unescape(coercible) === 'a b' && trace === 'string', 'unescape ToString conversion order');
      check(throwsType(function () { escape(Symbol('x')); }) && throwsType(function () { unescape(Symbol('x')); }),
        'Symbol conversion throws');

      var setterCalls = 0, prior = Object.getOwnPropertyDescriptor(Array.prototype, '0');
      try {
        Object.defineProperty(Array.prototype, '0', { configurable: true, set: function () { setterCalls++; } });
        check(escape('!a') === '%21a' && unescape('%41a') === 'Aa' && setterCalls === 0,
          'segment storage bypasses inherited indexed setters');
      } finally {
        if (prior) Object.defineProperty(Array.prototype, '0', prior); else delete Array.prototype[0];
      }

      var intrinsicString = globalThis.String;
      var intrinsicFromCharCode = intrinsicString.fromCharCode;
      try {
        globalThis.String = function () { throw new Error('mutable global String called'); };
        intrinsicString.fromCharCode = function () { throw new Error('mutable fromCharCode property called'); };
        check(unescape('%41') === 'A', 'unescape uses captured String intrinsics');
      } finally {
        globalThis.String = intrinsicString;
        intrinsicString.fromCharCode = intrinsicFromCharCode;
      }

      var savedEscape = escape, savedUnescape = unescape;
      try {
        escape = function () { return 'user escape'; };
        unescape = function () { return 'user unescape'; };
        check(escape() === 'user escape' && unescape() === 'user unescape',
          'configurable writable globals permit later script declarations or assignments');
      } finally { escape = savedEscape; unescape = savedUnescape; }
      check(typeof globalThis.hexDigit === 'undefined' && typeof globalThis.addSegment === 'undefined',
        'helper names do not leak into the global object');
      print('Annex B escape/unescape ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "Annex B escape/unescape ok\n"
    );
}
