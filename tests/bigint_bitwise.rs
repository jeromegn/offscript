use ferroscript::{compile_javascript, execute_javascript};


#[test]
fn bigint_bitwise_not_and_binary_bitwise_use_numeric_coercion() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error('BigInt bitwise: ' + message); }
      check(~0n === -1n && ~1n === -2n && ~-1n === 0n, 'bitwise not signs');
      check(~~1n === 1n && ~0xffffffffffffffffn === -0x10000000000000000n, 'bitwise not large values');
      check(~0x123456789abcdef0fedcba9876543210n === -0x123456789abcdef0fedcba9876543211n, 'bitwise not many limbs');
      check((0x123456789abcdefn | 0x800000000000000n) === 0x923456789abcdefn, 'positive OR');
      check((-1n | 0x123456789abcdefn) === -1n, 'negative OR sign extension');
      check((-0x10000000000000000n | 0xffn) === -0xffffffffffffff01n, 'negative OR limbs');
      check(((-1n ^ -1n) === 0n) && ((-1n & 0n) === 0n), 'zero result normalization');
      check((-1n & ((1n << 48n) - 1n)) === ((1n << 48n) - 1n), 'negative AND masks across limbs');
      check((0x123456789abcdefn & 0xffn) === 0xefn, 'AND');
      check((-2n & 0xfn) === 0xen, 'negative AND');
      check((0x123n ^ 0x55n) === 0x176n && (-1n ^ 0x55n) === -0x56n, 'XOR');
      check((((1n << 24n) - 1n) | (1n << 24n)) === 0x1ffffffn, 'OR across a 24-bit limb');
      check((((1n << 48n) - 1n) & ((1n << 24n) | 7n)) === 0x1000007n, 'AND across two full limbs');
      check((((1n << 48n) - 1n) ^ (1n << 24n)) === 0xfffffeffffffn, 'XOR carries sign-independent limb boundaries');
      check((5n << 1n) === 10n && (-5n << 1n) === -10n, 'left shift');
      check((5n >> 1n) === 2n && (-5n >> 1n) === -3n, 'arithmetic right shift');
      check((((1n << 24n) - 1n) << 1n) === 0x1fffffen, 'left shift carry across a limb');
      check((((1n << 48n) - 1n) >> 24n) === 0xffffffn, 'right shift across limbs');
      check((-( (1n << 24n) + 1n) >> 24n) === -2n, 'negative right shift rounds toward negative infinity across limbs');
      check((-((1n << 48n) - 1n) >> 24n) === -0x1000000n, 'negative right shift with exact low-limb carry');
      check((1n << -1n) === 0n && (-5n >> -1n) === -10n, 'negative shift counts');
      check(((-1n << -1n) === -1n) && ((-7n >> -2n) === -28n), 'negative count reverses shift direction');
      check((1n >> 100n) === 0n && (-1n >> 100n) === -1n, 'large right shift');
      check((0n << 100n) === 0n && (0n >> -100n) === 0n, 'zero remains canonical through shifts');
      check((1n >> 0xffffffffffffffffn) === 0n && (-3n >> 0xffffffffffffffffn) === -1n, 'massive right shift saturates');
      var beyondPreviousShiftCap = 25165824n;
      check(((1n << beyondPreviousShiftCap) >> beyondPreviousShiftCap) === 1n, 'representable shifts are not limited by an arbitrary small cap');
      var unrepresentableShiftCount = false;
      try { 1n << 2147483648n; } catch (error) { unrepresentableShiftCount = error instanceof RangeError; }
      check(unrepresentableShiftCount, 'shift count outside the signed i32 representation throws');

      var primCalls = 0;
      var primitive = {
        [Symbol.toPrimitive]: function(hint) { primCalls++; check(hint === 'number', 'number hint'); return 2n; },
        valueOf: function() { throw new Error('valueOf should not run'); },
        toString: function() { throw new Error('toString should not run'); }
      };
      check((primitive | 1n) === 3n && primCalls === 1, 'Symbol.toPrimitive BigInt');
      var fallback = {
        valueOf: function() { return {}; },
        toString: function() { return 2n; }
      };
      check((1n | fallback) === 3n, 'ordinary ToPrimitive fallback');
      check(({
        [Symbol.toPrimitive]: undefined,
        valueOf: function() { return 2n; }
      } | 1n) === 3n, 'undefined exotic conversion falls back');

      var trace = '', left = {valueOf:function(){trace += 'L'; return 2n;}};
      var right = {valueOf:function(){trace += 'R'; return 1n;}};
      check((left | right) === 3n && trace === 'LR', 'ordered ToNumeric');
      trace = '';
      var evaluated = '';
      function symbolLeft() { evaluated += 'l'; return Symbol(); }
      function numericRight() { evaluated += 'r'; return {valueOf:function(){trace += 'R'; return 1n;}}; }
      try { symbolLeft() | numericRight(); throw new Error('expected Symbol TypeError'); }
      catch (error) { check(error instanceof TypeError && evaluated === 'lr' && trace === '', 'conversion throw ordering'); }
      trace = '';
      var sentinel = {};
      var conversionRight = {valueOf:function(){trace += 'R'; return 1n;}};
      var conversionCaught = false;
      try {
        ({valueOf:function(){throw sentinel;}} | conversionRight);
      } catch (error) { conversionCaught = error === sentinel; }
      check(conversionCaught && trace === '', 'left coercion throw stops right coercion');

      function typeError(run) { var didThrow = false; try { run(); } catch (error) { didThrow = error instanceof TypeError; } return didThrow; }
      check(typeError(function(){ return 1n | 1; }) && typeError(function(){ return 1 | 1n; }), 'mixed numeric types');
      check(typeError(function(){ return 1n >>> 0n; }), 'unsigned BigInt shift rejection');
      check(typeError(function(){ return 0n | {[Symbol.toPrimitive]: 1}; }), 'non-callable exotic conversion');
      check(typeError(function(){ return 0n | {[Symbol.toPrimitive]: function(){ return {}; }}; }), 'object conversion result');
      var caught = false;
      try { 0n | {valueOf:function(){throw sentinel;}}; } catch (error) { caught = error === sentinel; }
      check(caught, 'conversion exception identity');

      var assigned = 0n;
      assigned |= {valueOf:function(){return 3n;}};
      check(assigned === 3n, 'BigInt OR assignment');
      assigned &= 1n;
      check(assigned === 1n, 'BigInt AND assignment');
      assigned ^= 3n;
      check(assigned === 2n, 'BigInt XOR assignment');
      assigned <<= 2n;
      check(assigned === 8n, 'BigInt shift assignment');
      check((-1 | 2) === -1 && (1 << 32) === 1, 'Number bitwise path remains intact');
      check(('-1' >>> '1') === 2147483647 && ('-1' >>> '0') === 4294967295,
            'coercing Number unsigned shift');
      print('BigInt bitwise ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "BigInt bitwise ok\n"
    );
}
