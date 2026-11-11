// Call sites of DataView accessors and of `set`: the direct cases and every
// way out of them (other receivers, replaced methods, conversions, ranges).
function attempt(label, f) {
  try { console.log(label + ': ' + f()); } catch (e) { console.log(label + ': ' + e.name); }
}
function loop(dv, n) {
  var total = 0;
  for (var i = 0; i < n; i++) {
    dv.setFloat64((i & 3) * 8, i + 0.5);
    dv.setInt32(32 + (i & 1) * 4, -i, true);
    dv.setUint16(40, i * 3);
    dv.setUint8(42, i);
    total += dv.getFloat64((i & 3) * 8) + dv.getInt32(32 + (i & 1) * 4, true) + dv.getUint16(40) + dv.getInt8(42);
  }
  return total;
}
var dv = new DataView(new ArrayBuffer(48));
console.log('loop ' + loop(dv, 300));
console.log('bytes ' + Array.prototype.join.call(new Uint8Array(dv.buffer, 32, 12), ','));
attempt('getFloat32 little', function () { dv.setFloat32(0, -2.5, true); return dv.getFloat32(0, true) + ' ' + dv.getFloat32(0); });
attempt('getUint32', function () { dv.setUint32(4, 4294967295); return dv.getUint32(4) + ' ' + dv.getInt32(4) + ' ' + dv.getUint32(4, true); });
attempt('setInt16 big', function () { dv.setInt16(8, 70000); return dv.getInt16(8) + ' ' + dv.getUint16(8); });
attempt('setInt8 NaN', function () { dv.setInt8(9, NaN); dv.setUint8(10, -1.9); dv.setInt8(11, 1e20); return dv.getUint8(9) + ' ' + dv.getUint8(10) + ' ' + dv.getInt8(11); });
attempt('little object', function () { dv.setInt16(12, 258, { valueOf: function () { return 0; } }); return dv.getUint8(12) + ' ' + dv.getUint8(13); });
attempt('index string', function () { dv.setFloat64('16', 7); return dv.getFloat64('16'); });
attempt('index fraction', function () { dv.setUint8(1.7, 200); return dv.getUint8(1); });
attempt('index -0', function () { dv.setUint8(-0, 3); return dv.getUint8(-0); });
attempt('value object', function () { var order = []; dv.setInt32({ valueOf: function () { order.push('index'); return 20; } }, { valueOf: function () { order.push('value'); return 9; } }); return order.join() + ' ' + dv.getInt32(20); });
attempt('end', function () { return dv.getFloat64(40); });
attempt('past end', function () { return dv.getFloat64(41); });
attempt('set past end', function () { return dv.setInt32(45, 1); });
attempt('negative', function () { return dv.setInt8(-1, 1); });
attempt('huge index', function () { return dv.getUint8(2 ** 40); });
attempt('offset view', function () { var v = new DataView(dv.buffer, 40, 4); v.setUint16(2, 0xABCD); return v.getUint16(2) + ' ' + dv.getUint16(42); });
attempt('non dataview receiver', function () { return DataView.prototype.getInt8.call(new Uint8Array(4), 0); });
attempt('object with getInt8', function () { var o = { getInt8: function (i) { return 'own ' + i; } }; return o.getInt8(5); });
attempt('replaced method', function () { var v = new DataView(new ArrayBuffer(8)); v.setFloat64 = function (i, x) { return 'replaced ' + i + ' ' + x; }; return v.setFloat64(0, 1); });
attempt('prototype replaced', function () { var saved = DataView.prototype.getUint8; DataView.prototype.getUint8 = function () { return 'patched'; }; var r = new DataView(new ArrayBuffer(2)).getUint8(0); DataView.prototype.getUint8 = saved; return r; });
attempt('detached', function () { var v = new DataView(new ArrayBuffer(8)); v.buffer.transfer(); return v.getFloat64(0); });
attempt('resizable', function () { var b = new ArrayBuffer(8, { maxByteLength: 16 }); var v = new DataView(b); v.setFloat64(0, 4.25); b.resize(16); var w = new DataView(b, 8); w.setInt32(4, 11); return v.getFloat64(0) + ' ' + w.getInt32(4) + ' ' + v.byteLength; });
attempt('shared', function () { var v = new DataView(new SharedArrayBuffer(8)); v.setUint32(0, 0xdeadbeef); return v.getUint32(0).toString(16) + ' ' + v.getUint8(0); });
attempt('bigint', function () { var v = new DataView(new ArrayBuffer(8)); v.setBigInt64(0, -5n, true); return v.getBigInt64(0, true) + ' ' + v.getInt32(0, true); });
attempt('wide storage', function () { var f = new Float64Array(2); f[1] = 3.5; var v = new DataView(f.buffer); return v.getFloat64(8, true) + ' ' + v.getUint8(15); });
// `set` call sites: Maps, typed arrays and other receivers.
var m = new Map(); m.set('a', 1).set('b', 2); console.log('map ' + m.get('a') + m.get('b') + m.size);
var t = new Int16Array(6); t.set(new Int16Array([1, 2]), 4); t.set([7, 8], 0); console.log('typed ' + t.join());
var w = new WeakMap(); var key = {}; w.set(key, 'v'); console.log('weakmap ' + w.get(key));
var custom = { set: function (a, b) { return 'custom ' + a + b; } }; console.log(custom.set(1, 2));
attempt('typed set offset object', function () { var u = new Uint8Array(4); u.set(new Uint8Array([5]), { valueOf: function () { return 3; } }); return u.join(); });
attempt('typed set other kind', function () { var u = new Uint8Array(4); u.set(new Int8Array([-1, 2]), 1); return u.join(); });
attempt('typed set too large', function () { return new Uint8Array(2).set(new Uint8Array(2), 1); });
attempt('typed set on non-typed', function () { return Int8Array.prototype.set.call({}, new Int8Array(1), 0); });
