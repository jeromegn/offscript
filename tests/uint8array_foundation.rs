use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn uint8array_views_share_bytes_and_enforce_integer_index_semantics() {
    let source = r#"
      var step = 0;
      function check(ok) { step++; if (!ok) throw new Error('Uint8Array ' + step); }
      function throwsType(fn) { try { fn(); } catch (e) { return e instanceof TypeError; } return false; }
      function throwsRange(fn) { try { fn(); } catch (e) { return e instanceof RangeError; } return false; }
      var a = new Uint8Array(3);
      check(a.length === 3 && a.byteLength === 3 && a.byteOffset === 0 && a.buffer.byteLength === 3);
      check(a.hasOwnProperty('0') && !a.hasOwnProperty('3') && !a.hasOwnProperty('-0'));
      check(Object.hasOwn(a, '0') && !Object.hasOwn(a, '3') && !Object.hasOwn(a, '-0'));
      var receiver = {};
      check(Reflect.get(a, '0', receiver) === 0 && Reflect.get(a, '3', receiver) === undefined && Reflect.get(a, '-0', receiver) === undefined);
      check(ArrayBuffer.isView(a) && !ArrayBuffer.isView(a.buffer));
      check(a[0] === 0 && a[1] === 0 && a[2] === 0 && a[3] === undefined);
      a[0] = -1; a[1] = 257.9; a[2] = NaN;
      check(a[0] === 255 && a[1] === 1 && a[2] === 0);
      var bytes = new ArrayBuffer(6), v = new Uint8Array(bytes, 1, 3), d = new DataView(bytes);
      d.setUint8(2, 197); check(v[1] === 197);
      v[2] = 33; check(d.getUint8(3) === 33 && v.buffer === bytes && v.byteOffset === 1);
      var converted = 0;
      v[5] = { valueOf: function() { converted++; return 5; } };
      check(converted === 1 && v[5] === undefined && !('5' in v));
      v['01'] = 7; v['-0'] = 8; v['-1'] = 9; v['1.5'] = 10;
      check(v['01'] === 7 && v['-0'] === undefined && v['-1'] === undefined && v['1.5'] === undefined);
      check(!('-0' in v) && !('-1' in v) && ('01' in v));
      v['NaN'] = 11; v['Infinity'] = 12; v['-Infinity'] = 13; v['00'] = 14;
      check(v['NaN'] === undefined && v['Infinity'] === undefined && v['-Infinity'] === undefined && v['00'] === 14);
      check(!('NaN' in v) && !('Infinity' in v) && !('-Infinity' in v) && ('00' in v));
      var keyOrder = '', key = {};
      key[Symbol.toPrimitive] = function(hint) { keyOrder += hint; return '1'; };
      v[key] = { valueOf: function() { keyOrder += 'value'; return 300; } };
      check(keyOrder === 'stringvalue' && v[1] === 44);
      check(Reflect.set(v, '1', 260) && v[1] === 4);
      check(Reflect.set(v, '9', 1) && v[9] === undefined);
      var descriptor = Object.getOwnPropertyDescriptor(v, '1');
      check(descriptor.value === 4 && descriptor.writable && descriptor.enumerable && descriptor.configurable);
      check(Reflect.defineProperty(v, '1', {value: 258}) && v[1] === 2);
      check(!Reflect.defineProperty(v, '1', {writable: false}));
      check(!Reflect.defineProperty(v, '5', {value: 1}));
      check(!delete v[1] && delete v[5]);
      var keys = Object.keys(v);
      check(keys.length === 5 && keys[0] === '0' && keys[1] === '1' && keys[2] === '2' && keys[3] === '01' && keys[4] === '00');
      Object.defineProperty(v, '01', {writable: false}); v['01'] = 22;
      check(v['01'] === 7 && !Object.getOwnPropertyDescriptor(v, '01').writable);
      var setterThis, setterValue;
      Object.defineProperty(v, 'x', {set: function(value) { setterThis = this; setterValue = value; }});
      v.x = 37; check(setterThis === v && setterValue === 37);
      var copy = new Uint8Array(v); copy[0] = 99;
      check(copy.length === 3 && copy.buffer !== v.buffer && v[0] !== 99);
      var large = new Uint8Array(65536); large[65535] = 255;
      var largeCopy = new Uint8Array(large); largeCopy[65535] = 3;
      check(large.length === 65536 && large[65535] === 255 && largeCopy[65535] === 3);
      var source = [1, 257, -1]; var fromArray = new Uint8Array(source);
      check(fromArray.length === 3 && fromArray[0] === 1 && fromArray[1] === 1 && fromArray[2] === 255);
      var order = '', count = 0, iterable = {};
      iterable[Symbol.iterator] = function() { return { next: function() {
        count++; if (count > 2) { order += 'd'; return {done:true}; }
        order += 'n'; var id = count; return {done:false, value:{valueOf:function(){ order += id; return id; }}};
      }}; };
      var fromIterator = new Uint8Array(iterable);
      check(order === 'nnd12' && fromIterator.length === 2 && fromIterator[0] === 1 && fromIterator[1] === 2);
      check(throwsType(function() { Uint8Array(1); }) && throwsRange(function() { new Uint8Array(-1); }));
      check(throwsRange(function() { new Uint8Array(bytes, 7); }));
      check(throwsType(function() { v[0] = 1n; }));
      var resizable = new ArrayBuffer(6, { maxByteLength: 10 });
      var tracking = new Uint8Array(resizable, 2), fixed = new Uint8Array(resizable, 2, 3);
      tracking[0] = 12; tracking[1] = 13; resizable.resize(3);
      check(tracking.length === 1 && fixed.length === 0 && fixed.byteOffset === 0 && fixed[0] === undefined);
      check(!fixed.hasOwnProperty('0') && !Object.hasOwn(fixed, '0') && Reflect.get(fixed, '0') === undefined);
      resizable.resize(8); check(tracking.length === 6 && fixed.length === 3 && fixed.byteOffset === 2 && fixed[0] === 12 && fixed[1] === 0);
      check(fixed.hasOwnProperty('0') && Object.hasOwn(fixed, '0') && Reflect.get(fixed, '0') === 12);
      tracking[0] = {valueOf: function() { resizable.resize(0); return 99; }};
      check(tracking.length === 0 && tracking[0] === undefined);
      resizable.resize(6); check(tracking.length === 4 && tracking[0] === 0);
      var resizeDuring = new ArrayBuffer(4, { maxByteLength: 8 }), calls = '';
      var offset = { valueOf: function(){ calls += 'o'; resizeDuring.resize(2); return 1; } };
      var length = { valueOf: function(){ calls += 'l'; resizeDuring.resize(6); return 4; } };
      var resized = new Uint8Array(resizeDuring, offset, length);
      check(calls === 'ol' && resized.length === 4 && resized.byteOffset === 1);
      check(Object.prototype.toString.call(v) === '[object Uint8Array]');
      print('uint8array foundation ok');
    "#;
    for optimize_lookups in [false, true] {
        let artifact = compile_javascript_with_options(
            source,
            JavascriptOptions { optimize_lookups, ..Default::default() },
        ).unwrap();
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "uint8array foundation ok\n");
    }
}
