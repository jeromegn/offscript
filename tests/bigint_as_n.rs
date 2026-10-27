use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn bigint_as_n_converts_in_order_and_truncates_fixed_width_twos_complement() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error('BigInt.asN: ' + message); }
      check(BigInt.asUintN(0, -1n) === 0n && BigInt.asIntN(0, 123n) === 0n, 'zero width');
      check(BigInt.asUintN(1, -1n) === 1n && BigInt.asIntN(1, -1n) === -1n && BigInt.asIntN(1, 1n) === -1n,
        'one bit signed and unsigned');
      check(BigInt.asUintN(8, -1n) === 255n && BigInt.asUintN(8, -2n) === 254n, 'negative unsigned wrapping');
      check(BigInt.asUintN(8, -256n) === 0n && BigInt.asUintN(8, 257n) === 1n, 'modular truncation');
      check(BigInt.asIntN(8, 127n) === 127n && BigInt.asIntN(8, 128n) === -128n &&
        BigInt.asIntN(8, -129n) === 127n && BigInt.asIntN(8, -128n) === -128n, 'signed boundaries');
      check(BigInt.asIntN(25, 1n << 24n) === -(1n << 24n) &&
        BigInt.asUintN(25, -1n) === (1n << 25n) - 1n, 'non-limb-aligned widths');
      check(BigInt.asIntN(64, 1n << 63n) === -(1n << 63n) &&
        BigInt.asUintN(64, -1n) === (1n << 64n) - 1n, '64-bit widths');
      check(BigInt.asUintN(192, -1n) === (1n << 192n) - 1n, 'arbitrary multi-limb width');
      check(BigInt.asIntN(-0.9, -1n) === 0n && BigInt.asUintN(0.9, -1n) === 0n, 'ToIndex truncation');
      check(BigInt.asIntN(NaN, -1n) === 0n && BigInt.asUintN(undefined, 1n) === 0n, 'NaN and undefined widths');
      check(BigInt.asUintN('8', '257') === 1n && BigInt.asIntN(8, true) === 1n && BigInt.asIntN(8, false) === 0n,
        'string and boolean ToBigInt');
      check(BigInt.asIntN(8, Object(257n)) === 1n, 'BigInt wrapper ToPrimitive');

      var order = '';
      var bits = { valueOf: function () { order += 'b'; return 8; } };
      var value = { valueOf: function () { order += 'v'; return 257n; } };
      check(BigInt.asUintN(bits, value) === 1n && order === 'bv', 'ToIndex precedes ToBigInt');
      order = '';
      var forbiddenValue = { valueOf: function () { order += 'v'; return 1n; } };
      var badBits = { valueOf: function () { order += 'b'; return -1; } };
      var rangeRejected = false;
      try { BigInt.asIntN(badBits, forbiddenValue); } catch (error) { rangeRejected = error instanceof RangeError; }
      check(rangeRejected && order === 'b', 'invalid width throws before converting value');

      var numberRejected = false, numberObjectRejected = false, symbolRejected = false;
      try { BigInt.asIntN(8, 1); } catch (error) { numberRejected = error instanceof TypeError; }
      try { BigInt.asIntN(8, new Number(1)); } catch (error) { numberObjectRejected = error instanceof TypeError; }
      try { BigInt.asUintN(8, Symbol()); } catch (error) { symbolRejected = error instanceof TypeError; }
      check(numberRejected && numberObjectRejected && symbolRejected, 'reject Number and Symbol values');
      var sentinel = {};
      var abrupt = false;
      try { BigInt.asUintN(8, { valueOf: function () { throw sentinel; } }); }
      catch (error) { abrupt = error === sentinel; }
      check(abrupt, 'propagate ToBigInt abrupt completion');
      var widthRejected = false;
      try { BigInt.asUintN(8n, 1n); } catch (error) { widthRejected = error instanceof TypeError; }
      check(widthRejected, 'ToIndex rejects BigInt width');

      check(BigInt.asIntN.name === 'asIntN' && BigInt.asIntN.length === 2 &&
        BigInt.asUintN.name === 'asUintN' && BigInt.asUintN.length === 2, 'builtin metadata');
      check(!Object.prototype.hasOwnProperty.call(BigInt.asIntN, 'prototype') &&
        !Object.prototype.hasOwnProperty.call(BigInt.asUintN, 'prototype'), 'no own prototype');
      var constructorRejected = false;
      try { new BigInt.asIntN(8, 1n); } catch (error) { constructorRejected = error instanceof TypeError; }
      check(constructorRejected, 'nonconstructible methods');

      check(BigInt.asIntN(Number.MAX_SAFE_INTEGER, 1n) === 1n &&
        BigInt.asUintN(Number.MAX_SAFE_INTEGER, 1n) === 1n, 'huge widths reuse values that already fit');
      var maxSafeSignedWidthRejected = false, maxSafeUnsignedWidthRejected = false;
      try { BigInt.asIntN(9007199254740992, 0n); } catch (error) { maxSafeSignedWidthRejected = error instanceof RangeError; }
      try { BigInt.asUintN(9007199254740992, 0n); } catch (error) { maxSafeUnsignedWidthRejected = error instanceof RangeError; }
      check(maxSafeSignedWidthRejected && maxSafeUnsignedWidthRejected, 'ToIndex rejects 2^53');
      var allocationBounded = false;
      try { BigInt.asUintN(Number.MAX_SAFE_INTEGER, -1n); } catch (error) { allocationBounded = error instanceof RangeError; }
      check(allocationBounded, 'huge width is rejected before a width-sized allocation');

      var wideBits = 12582913, widePower = 1n << BigInt(wideBits);
      check(BigInt.asUintN(wideBits, widePower) === 0n, 'large unsigned truncation returns compact zero');
      check(BigInt.asIntN(wideBits, -widePower) === 0n, 'large negative signed truncation returns compact zero');
      check(BigInt.asIntN(wideBits, widePower - 1n) === -1n, 'large signed truncation returns compact negative one');
      check(BigInt.asUintN(wideBits, -(widePower - 1n)) === 1n, 'large negative unsigned truncation returns compact one');
      check(BigInt.asIntN(wideBits, -(widePower + 1n)) === -1n, 'large negative signed truncation returns compact negative one');
      print('BigInt.asN ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "BigInt.asN ok\n"
    );
}
