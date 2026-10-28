use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn string_to_upper_case_uses_full_unicode_default_mapping() {
    let source = r#"
      function check(value, label) { if (!value) throw new Error('toUpperCase: ' + label); }
      function throwsTypeError(fn) { try { fn(); } catch (error) { return error instanceof TypeError; } return false; }

      var method = String.prototype.toUpperCase;
      var descriptor = Object.getOwnPropertyDescriptor(String.prototype, 'toUpperCase');
      check(method.name === 'toUpperCase' && method.length === 0, 'name and length');
      check(!Object.prototype.hasOwnProperty.call(method, 'prototype'), 'nonconstructible');
      check(descriptor.writable && !descriptor.enumerable && descriptor.configurable, 'descriptor');
      check(throwsTypeError(function () { new method(); }), 'constructor rejection');
      check(throwsTypeError(function () { method.call(null); }) &&
        throwsTypeError(function () { method.call(undefined); }), 'nullish receiver');

      check('abc xyz'.toUpperCase() === 'ABC XYZ', 'ASCII fast path');
      check('straße'.toUpperCase() === 'STRASSE', 'sharp s expansion');
      check('\uFB03'.toUpperCase() === 'FFI', 'three scalar ligature expansion');
      check('\u0149\u1F80'.toUpperCase() === '\u02BCN\u1F08\u0399', 'multi-scalar default mappings');
      check('\u{10428}'.toUpperCase() === '\u{10400}', 'supplementary-plane mapping');
      check('\uD800x\uDC00'.toUpperCase() === '\uD800X\uDC00', 'lone surrogates preserved');
      check('ALREADY UPPER'.toUpperCase() === 'ALREADY UPPER', 'unchanged input result');
      var sharpSExpansion = -__es.uppercase_scalar(0xDF);
      check(__es.uppercase_expansion_length(sharpSExpansion) === 2 &&
        __es.uppercase_expansion_value(sharpSExpansion, 0) === 0x53 &&
        __es.uppercase_expansion_value(sharpSExpansion, 1) === 0x53, 'positive expansion entry indexing');
      check(__es.uppercase_expansion_length(0) === 0 &&
        __es.uppercase_expansion_length(1000000) === 0 &&
        __es.uppercase_expansion_value(sharpSExpansion, 2) === 0,
        'invalid expansion ids and indexes do not read outside the table');

      var primitiveConversions = 0;
      var sourceObject = { [Symbol.toPrimitive]: function (hint) {
        primitiveConversions++;
        check(hint === 'string', 'ToString hint');
        return 'ß';
      }};
      check(method.call(sourceObject) === 'SS' && primitiveConversions === 1, 'one ordered coercion');

      var oldCharCodeAt = String.prototype.charCodeAt;
      var oldSlice = String.prototype.slice;
      var oldJoin = Array.prototype.join;
      var oldDefineArrayDataProperty = __es.define_array_data_property;
      var oldUppercaseScalar = __es.uppercase_scalar;
      String.prototype.charCodeAt = function () { throw new Error('mutable charCodeAt observed'); };
      String.prototype.slice = function () { throw new Error('mutable slice observed'); };
      Array.prototype.join = function () { throw new Error('mutable join observed'); };
      __es.define_array_data_property = function () { throw new Error('mutable array helper observed'); };
      __es.uppercase_scalar = function () { throw new Error('mutable uppercase helper observed'); };
      var capturedIntrinsicsResult = method.call('aßz');
      String.prototype.charCodeAt = oldCharCodeAt;
      String.prototype.slice = oldSlice;
      Array.prototype.join = oldJoin;
      __es.define_array_data_property = oldDefineArrayDataProperty;
      __es.uppercase_scalar = oldUppercaseScalar;
      check(capturedIntrinsicsResult === 'ASSZ', 'captured mutable intrinsics');

      print('String.prototype.toUpperCase ok');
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
            "String.prototype.toUpperCase ok\n",
            "optimized={optimized}"
        );
    }
}
