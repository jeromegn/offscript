use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn bigint_views_preserve_signedness_modulo_and_coercion_order() {
    let source = r#"
      var step = 0;
      function check(ok) { step++; if (!ok) throw new Error('DataView BigInt ' + step); }
      function throwsType(fn) { try { fn(); } catch (e) { return e instanceof TypeError; } return false; }
      function throwsRange(fn) { try { fn(); } catch (e) { return e instanceof RangeError; } return false; }
      function throwsSyntax(fn) { try { fn(); } catch (e) { return e instanceof SyntaxError; } return false; }
      check(0n === -0n && 1n === 1n && -1n === -1n);
      check(1n !== -1n && 18446744073709551616n !== 0n && 42n !== 42);
      check(18446744073709551616n === 18446744073709551616n);
      var a = new DataView(new ArrayBuffer(24)), b = new DataView(a.buffer, 2, 16);
      check(a.getBigInt64(0) === 0n && a.getBigUint64(0) === 0n);
      check(a.setBigUint64(0, 0xffffffffffffffffn) === undefined);
      check(a.getBigUint64(0) === 18446744073709551615n && a.getBigInt64(0) === -1n);
      a.setBigInt64(0, -9223372036854775808n);
      check(a.getBigInt64(0) === -9223372036854775808n && a.getBigUint64(0) === 9223372036854775808n);
      check(a.getUint32(0) === 0x80000000 && a.getUint32(4) === 0);
      b.setBigUint64(0, 0x0123456789abcdefn, true);
      check(b.getBigUint64(0, true) === 0x0123456789abcdefn && b.getUint8(0) === 0xef && b.getUint8(7) === 1);
      b.setBigUint64(0, 18446744073709551616n);
      check(b.getBigUint64(0) === 0n);
      b.setBigInt64(0, -18446744073709551617n);
      check(b.getBigInt64(0) === -1n && b.getBigUint64(0) === 18446744073709551615n);
      b.setBigUint64(0, '18446744073709551617');
      check(b.getBigUint64(0) === 1n);
      b.setBigUint64(0, 0x100000000000000000000000000002an);
      check(b.getBigUint64(0) === 42n);
      b.setBigInt64(0, -0x100000000000000000000000000002an);
      check(b.getBigInt64(0) === -42n);
      b.setBigInt64(0, true); check(b.getBigInt64(0) === 1n);
      b.setBigInt64(0, false); check(b.getBigInt64(0) === 0n);
      check(throwsType(function() { b.setBigInt64(0, 1); }));
      check(throwsType(function() { b.setBigInt64(0, null); }));
      check(throwsType(function() { b.setBigInt64(0, undefined); }));
      check(throwsType(function() { b.setBigInt64(0, Symbol()); }));
      check(throwsSyntax(function() { b.setBigInt64(0, '1.5'); }));
      var order = '', index = { valueOf: function() { order += 'i'; return 15; } };
      var value = { valueOf: function() { order += 'v'; return 42n; } };
      check(throwsRange(function() { b.setBigUint64(index, value); }) && order === 'iv');
      order = '';
      index = { valueOf: function() { order += 'i'; return -1; } };
      check(throwsRange(function() { b.setBigInt64(index, value); }) && order === 'i');
      order = '';
      check(throwsType(function() { DataView.prototype.getBigInt64.call({}, { valueOf: function() { order += 'i'; return 0; } }); }) && order === '');
      var buffer = new ArrayBuffer(8, { maxByteLength: 16 }), view = new DataView(buffer, 0, 8);
      var shrink = { valueOf: function() { buffer.resize(2); return 0n; } };
      check(throwsType(function() { view.setBigUint64(0, shrink); }));
      var large = new DataView(new ArrayBuffer(65536));
      large.setBigInt64(65528, -1n, true);
      check(large.getBigInt64(65528, true) === -1n);
      check(DataView.prototype.setBigUint64.name === 'setBigUint64' && DataView.prototype.setBigUint64.length === 2);
      check(throwsType(function() { new DataView.prototype.getBigInt64(0); }));
      print('dataview bigint ok');
    "#;
    for optimize_lookups in [false, true] {
        let artifact = compile_javascript_with_options(
            source,
            JavascriptOptions { optimize_lookups, ..Default::default() },
        ).unwrap();
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "dataview bigint ok\n");
    }
}
