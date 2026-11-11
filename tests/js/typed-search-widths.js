// indexOf, lastIndexOf and includes over every element width.
function check(label, ta, value, from) {
  var args = from === undefined ? [value] : [value, from];
  console.log(label + ': ' + ta.indexOf.apply(ta, args) + ' ' + ta.lastIndexOf.apply(ta, args) + ' ' + ta.includes.apply(ta, args));
}
var i16 = new Int16Array(64); i16[40] = 1; i16[41] = 256; i16[50] = -1;
check('i16 1', i16, 1); check('i16 256', i16, 256); check('i16 -1', i16, -1); check('i16 from', i16, 1, 41); check('i16 0', i16, 0, 40);
var tricky = new Uint16Array(40); for (var k = 0; k < 40; k++) tricky[k] = 0x0100 * (k & 3) + 7; tricky[37] = 0x0307 ^ 0x0400; tricky[38] = 0x0807;
check('u16 low matches', tricky, 0x0807); check('u16 missing', tricky, 0x0907); check('u16 high', tricky, 7);
var odd = new Uint16Array(new ArrayBuffer(70), 2, 34); odd[0] = 0x0500; odd[33] = 5; check('u16 offset', odd, 5);
var i32 = new Int32Array(37); i32[33] = -5; i32[36] = 7; check('i32', i32, -5); check('i32 tail', i32, 7); check('i32 none', i32, 3);
var u32 = new Uint32Array(9); u32[8] = 4294967295; check('u32 max', u32, 4294967295); check('u32 -1', u32, -1);
var f64 = new Float64Array([0, -0, 1.5, NaN, Infinity, 1.5]);
check('f64 1.5', f64, 1.5); check('f64 -0', f64, -0); check('f64 0', f64, 0); check('f64 NaN', f64, NaN); check('f64 inf', f64, Infinity); check('f64 from', f64, 1.5, 3);
var f32 = new Float32Array([0.1, 2.5, -0, NaN, 3e38]);
check('f32 0.1', f32, 0.1); check('f32 f32(0.1)', f32, Math.fround(0.1)); check('f32 2.5', f32, 2.5); check('f32 0', f32, 0); check('f32 NaN', f32, NaN); check('f32 big', f32, 3e38); check('f32 fround', f32, Math.fround(3e38));
var f64b = new Float64Array(new ArrayBuffer(40), 8); f64b[2] = -7.25; check('f64 bytes', f64b, -7.25);
var f32b = new Float32Array(new ArrayBuffer(20), 4); f32b[3] = 0.5; check('f32 bytes', f32b, 0.5);
var big = new BigInt64Array(10); big[9] = -2n; check('big', big, -2n); check('big number', big, -2);
check('i16 string', i16, '1'); check('i16 fraction', i16, 1.5); check('i16 big range', i16, 70000);
