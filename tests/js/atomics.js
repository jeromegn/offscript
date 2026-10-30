// Atomics on shared and ordinary integer typed arrays, wait and notify in one
// agent (docs/atomics.md). Agents are covered by Test262 in the executor.
function same(a, b, m) { if (!Object.is(a, b)) throw new Error(m + ': ' + String(a) + ' !== ' + String(b)); }
function throws(C, f, m) { try { f(); } catch (e) { if (e instanceof C) return; throw new Error(m + ': wrong error ' + e); } throw new Error(m + ': no error'); }
var sab = new SharedArrayBuffer(64);
[Int8Array, Uint8Array, Int16Array, Uint16Array, Int32Array, Uint32Array].forEach(function (TA) {
  var view = new TA(sab, 8, 4); var plain = new TA(new ArrayBuffer(16), 0, 4);
  [view, plain].forEach(function (v) {
    v.fill(0);
    same(Atomics.add(v, 1, 10), 0, TA.name + ' add'); same(v[1], 10, TA.name + ' add result');
    same(Atomics.sub(v, 1, 11), 10, TA.name + ' sub'); same(v[1], TA.name.indexOf('Uint') === 0 ? Math.pow(2, TA.BYTES_PER_ELEMENT * 8) - 1 : -1, TA.name + ' sub wraps');
    var before = v[1]; same(Atomics.and(v, 1, 6), before, TA.name + ' and'); same(v[1], 6, TA.name + ' and result');
    same(Atomics.or(v, 1, 1), 6, 'or'); same(Atomics.xor(v, 1, 2), 7, 'xor'); same(v[1], 5, 'xor result');
    same(Atomics.exchange(v, 1, 9), 5, 'exchange'); same(Atomics.load(v, 1), 9, 'load');
    same(Atomics.compareExchange(v, 1, 9, 3), 9, 'cmpxchg'); same(v[1], 3, 'cmpxchg stored');
    same(Atomics.compareExchange(v, 1, 9, 4), 3, 'cmpxchg miss'); same(v[1], 3, 'cmpxchg kept');
    same(Atomics.store(v, 2, 3.7), 3, 'store returns ToIntegerOrInfinity'); same(Atomics.store(v, 2, -0), 0, 'store -0');
    same(Atomics.store(v, 2, Math.pow(2, 40) + 5), Math.pow(2, 40) + 5, 'store big'); same(v[2], 5, 'store big wraps');
    throws(RangeError, function () { Atomics.load(v, 4); }, 'range');
  });
});
var i8 = new Int8Array(sab); i8[0] = -1; same(Atomics.compareExchange(i8, 0, 255, 1), -1, 'cmpxchg compares bytes'); same(i8[0], 1, 'cmpxchg bytes stored');
var p8 = new Int8Array(4); p8[0] = -1; same(Atomics.compareExchange(p8, 0, 255, 1), -1, 'plain cmpxchg compares bytes'); same(p8[0], 1, 'plain bytes stored');
var sab64 = new SharedArrayBuffer(64); var b64 = new BigInt64Array(sab64, 16, 2);
same(Atomics.add(b64, 0, 5n), 0n, 'bigint add'); same(Atomics.sub(b64, 0, 6n), 5n, 'bigint sub'); same(b64[0], -1n, 'bigint wraps');
var bu = new BigUint64Array(sab64, 16, 2); same(Atomics.load(bu, 0), 18446744073709551615n, 'biguint load');
same(Atomics.compareExchange(bu, 0, -1n, 7n), 18446744073709551615n, 'biguint cmpxchg mod 2^64'); same(bu[0], 7n, 'biguint cmpxchg stored');
throws(TypeError, function () { Atomics.add(new Float64Array(sab), 0, 1); }, 'float');
throws(TypeError, function () { Atomics.add(new Uint8ClampedArray(sab), 0, 1); }, 'clamped');
throws(TypeError, function () { Atomics.add([1], 0, 1); }, 'array');
same(Atomics.isLockFree(4), true, 'lockfree 4'); same(Atomics.isLockFree(3), false, 'lockfree 3');
same(Atomics.pause(), undefined, 'pause'); throws(TypeError, function () { Atomics.pause(1.5); }, 'pause fraction');
var i32 = new Int32Array(sab, 32, 2);
same(Atomics.notify(i32, 0, 1), 0, 'notify nobody');
same(Atomics.notify(new Int32Array(4), 0), 0, 'notify plain');
same(Atomics.wait(i32, 0, 1), 'not-equal', 'wait not-equal');
var start = Date.now(); same(Atomics.wait(i32, 0, 0, 50), 'timed-out', 'wait timeout'); if (Date.now() - start < 40) throw new Error('too fast');
same(Atomics.wait(new BigInt64Array(sab, 48, 1), 0, 0n, 0), 'timed-out', 'wait64');
throws(TypeError, function () { Atomics.wait(new Int32Array(4), 0, 0, 0); }, 'wait plain');
throws(TypeError, function () { Atomics.wait(new Int16Array(sab), 0, 0, 0); }, 'wait int16');
same(Object.prototype.toString.call(Atomics), '[object Atomics]', 'tag');
print('atomics ok');
