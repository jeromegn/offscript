'use strict';

function eq(actual, expected, label) {
  if (actual !== expected) {
    throw new Error(label + ': expected ' + JSON.stringify(expected) + ', got ' + JSON.stringify(actual));
  }
}

function assertThrowsCode(fn, code, label) {
  let threw = false;
  try {
    fn();
  } catch (e) {
    threw = true;
    if (!(e instanceof TypeError)) {
      throw new Error(label + ': expected TypeError, got ' + e);
    }
    if (code && e.code !== code) {
      throw new Error(label + ': expected code ' + code + ', got ' + e.code);
    }
  }
  if (!threw) throw new Error(label + ': expected throw');
}

// Always-available codec sanity check (runs under both default and --node).
{
  const enc = new TextEncoder();
  const dec = new TextDecoder('utf-8', { ignoreBOM: true });
  const bytes = enc.encode('hello \u00e9 \u20ac \u{1f680}');
  eq(dec.decode(bytes), 'hello \u00e9 \u20ac \u{1f680}', 'core TextEncoder/TextDecoder');
}

if (typeof Buffer === 'function' && typeof process === 'object' && process !== null) {
  const bufMod = process.getBuiltinModule('node:buffer');
  const { isUtf8, isAscii } = bufMod;

  // --- 1. isUtf8 / isAscii ---
  eq(isUtf8(Buffer.alloc(0)), true, 'isUtf8 empty buf');
  eq(isAscii(Buffer.alloc(0)), true, 'isAscii empty buf');
  eq(isUtf8(new Uint8Array(0)), true, 'isUtf8 empty u8');
  eq(isAscii(new ArrayBuffer(0)), true, 'isAscii empty ab');

  // Short valid ASCII & UTF-8 boundary points
  const validUtf8Cases = [
    [0x00, 0x41, 0x7f],
    [0xc2, 0x80],                   // U+0080
    [0xdf, 0xbf],                   // U+07FF
    [0xe0, 0xa0, 0x80],             // U+0800
    [0xed, 0x9f, 0xbf],             // U+D7FF
    [0xee, 0x80, 0x80],             // U+E000
    [0xef, 0xbf, 0xbf],             // U+FFFF
    [0xf0, 0x90, 0x80, 0x80],       // U+10000
    [0xf4, 0x8f, 0xbf, 0xbf],       // U+10FFFF
  ];
  for (let i = 0; i < validUtf8Cases.length; i++) {
    const b = Buffer.from(validUtf8Cases[i]);
    eq(isUtf8(b), true, 'valid utf8 #' + i);
    eq(isAscii(b), i === 0, 'ascii #' + i);
  }

  // Invalid UTF-8: overlong, surrogates, out-of-range, truncated, stray continuations
  const invalidUtf8Cases = [
    [0x80],
    [0xbf],
    [0xc0, 0x80],                   // overlong NUL
    [0xc1, 0xbf],                   // overlong 0x7F
    [0xe0, 0x80, 0x80],             // overlong 3-byte
    [0xe0, 0x9f, 0xbf],             // overlong 3-byte max
    [0xed, 0xa0, 0x80],             // U+D800 surrogate
    [0xed, 0xbf, 0xbf],             // U+DFFF surrogate
    [0xf0, 0x80, 0x80, 0x80],       // overlong 4-byte
    [0xf0, 0x8f, 0xbf, 0xbf],       // overlong 4-byte max
    [0xf4, 0x90, 0x80, 0x80],       // U+110000
    [0xf5, 0x80, 0x80, 0x80],       // invalid lead 0xF5
    [0xff],
    [0xc2],                         // truncated 2-byte
    [0xe2, 0x82],                   // truncated 3-byte
    [0xf0, 0x9f, 0x9a],             // truncated 4-byte
    [0x41, 0x42, 0xc2],             // ASCII + truncated
    [0xc2, 0x20],                   // bad continuation 2-byte
    [0xe2, 0x82, 0x20],             // bad continuation 3-byte
    [0xf0, 0x9f, 0x9a, 0x20],       // bad continuation 4-byte
  ];
  for (let i = 0; i < invalidUtf8Cases.length; i++) {
    const b = Buffer.from(invalidUtf8Cases[i]);
    eq(isUtf8(b), false, 'invalid utf8 #' + i);
    eq(isAscii(b), false, 'invalid ascii #' + i);
  }

  // Large GC (16 KiB) and Linear (96 KiB) buffers + odd byteOffset subviews
  for (const size of [16384, 98304]) {
    const big = Buffer.alloc(size, 0x61); // 'a'
    eq(isAscii(big), true, 'big ascii ' + size);
    eq(isUtf8(big), true, 'big utf8 ' + size);

    // Put valid 4-byte UTF-8 emoji in middle and near end
    const mid = (size >>> 1) + 3;
    big[mid] = 0xf0; big[mid + 1] = 0x9f; big[mid + 2] = 0x9a; big[mid + 3] = 0x80;
    eq(isAscii(big), false, 'big emoji ascii ' + size);
    eq(isUtf8(big), true, 'big emoji utf8 ' + size);
    // Odd subview excluding the emoji is pure ASCII again
    eq(isAscii(big.subarray(1, mid)), true, 'big subview before emoji ' + size);
    eq(isUtf8(big.subarray(mid, mid + 4)), true, 'big subview exact emoji ' + size);
    // Truncated subview cutting the emoji in half is invalid UTF-8
    eq(isUtf8(big.subarray(mid - 5, mid + 3)), false, 'big subview truncated emoji ' + size);
    eq(isUtf8(big.subarray(mid + 1, mid + 8)), false, 'big subview mid-emoji ' + size);

    // Put invalid surrogate near end
    big[size - 3] = 0xed; big[size - 2] = 0xa0; big[size - 1] = 0x80;
    eq(isUtf8(big), false, 'big trailing surrogate ' + size);
    eq(isUtf8(big.subarray(0, size - 3)), true, 'big without trailing surrogate ' + size);
  }

  // Other TypedArrays & ArrayBuffer
  const u16 = new Uint16Array([0x4241, 0x4443]); // 'ABCD' LE
  eq(isAscii(u16), true, 'isAscii Uint16Array');
  eq(isUtf8(u16), true, 'isUtf8 Uint16Array');
  eq(isAscii(u16.buffer), true, 'isAscii ArrayBuffer');
  eq(isUtf8(u16.buffer), true, 'isUtf8 ArrayBuffer');

  // Detached ArrayBuffer & views (even if bytes were invalid before detach)
  if (typeof ArrayBuffer.prototype.transfer === 'function') {
    const dab = new ArrayBuffer(8);
    const du8 = new Uint8Array(dab);
    du8.fill(0xff);
    const di16 = new Int16Array(dab);
    dab.transfer();
    eq(isUtf8(dab), true, 'detached ArrayBuffer isUtf8');
    eq(isAscii(dab), true, 'detached ArrayBuffer isAscii');
    eq(isUtf8(du8), true, 'detached Uint8Array isUtf8');
    eq(isAscii(du8), true, 'detached Uint8Array isAscii');
    eq(isUtf8(di16), true, 'detached Int16Array isUtf8');
    eq(isAscii(di16), true, 'detached Int16Array isAscii');
  }

  // Invalid argument types
  for (const bad of [null, undefined, 'hello', 42, {}, new DataView(new ArrayBuffer(4))]) {
    assertThrowsCode(() => isUtf8(bad), 'ERR_INVALID_ARG_TYPE', 'isUtf8 bad arg');
    assertThrowsCode(() => isAscii(bad), 'ERR_INVALID_ARG_TYPE', 'isAscii bad arg');
  }

  // --- 2. indexOf / lastIndexOf / includes ---
  {
    const html = Buffer.from('<!DOCTYPE html><html><head><title>Hi</title></head><body><<<<</head>é🚀</body></html>');
    eq(html.indexOf('</head>'), 44, 'indexOf literal');
    eq(html.indexOf('</head>', 45), 61, 'indexOf literal with offset');
    eq(html.indexOf('</head>', 62), -1, 'indexOf literal past last');
    eq(html.lastIndexOf('</head>'), 61, 'lastIndexOf literal');
    eq(html.lastIndexOf('</head>', 60), 44, 'lastIndexOf literal with offset');
    eq(html.includes('</head>'), true, 'includes literal');
    eq(html.includes('</nope>'), false, 'includes missing');
    eq(html.indexOf(Buffer.from('</head>')), 44, 'indexOf Buffer');
    eq(html.lastIndexOf(Buffer.from('</head>')), 61, 'lastIndexOf Buffer');
    eq(html.indexOf(60), 0, 'indexOf byte <');
    eq(html.indexOf(60 + 256, 1), 15, 'indexOf byte wrap');
    eq(html.lastIndexOf(62), html.length - 1, 'lastIndexOf byte >');
    eq(html.indexOf('é🚀'), 68, 'indexOf utf8 non-ascii');
    eq(html.lastIndexOf('é🚀'), 68, 'lastIndexOf utf8 non-ascii');
    eq(html.indexOf(''), 0, 'indexOf empty');
    eq(html.indexOf('', 10), 10, 'indexOf empty at 10');
    eq(html.indexOf('', 9999), html.length, 'indexOf empty past end');
    eq(html.indexOf('', -5), html.length - 5, 'indexOf empty negative');
    eq(html.indexOf('', -9999), 0, 'indexOf empty very negative');
    eq(html.lastIndexOf(''), html.length, 'lastIndexOf empty');
    eq(html.lastIndexOf('', 10), 10, 'lastIndexOf empty at 10');
    eq(html.lastIndexOf('', -9999), 0, 'lastIndexOf empty very negative');
    eq(html.indexOf('html', -10), html.length - 5, 'indexOf negative offset');
    eq(html.indexOf('html', -9999), 10, 'indexOf clamped negative offset');
    eq(html.lastIndexOf('html', -9999), -1, 'lastIndexOf very negative offset');

    // Non-zero byteOffset subview search
    const sub = html.subarray(15, 70);
    eq(sub.indexOf('</head>'), 29, 'subview indexOf');
    eq(sub.lastIndexOf('</head>'), 46, 'subview lastIndexOf');
    const needleSub = Buffer.from('xx</head>yy').subarray(2, 9);
    eq(sub.indexOf(needleSub), 29, 'subview indexOf needle subview');
    eq(sub.lastIndexOf(needleSub), 46, 'subview lastIndexOf needle subview');

    // UCS-2 even alignment (must NOT match at odd byte offset)
    const ucsHay = Buffer.from([0x00, 0x61, 0x00, 0x62, 0x00, 0x61, 0x00]); // 'a' at odd 1, 'b' at odd 3, 'a' at odd 5
    eq(ucsHay.indexOf('a', 0, 'ucs2'), -1, 'ucs2 rejects odd match');
    const ucsHay2 = Buffer.from([0x00, 0x61, 0x00, 0x62, 0x61, 0x00, 0x62, 0x00]); // 'ab' at even 4
    eq(ucsHay2.indexOf('ab', 0, 'ucs2'), 4, 'ucs2 finds even match');
    eq(ucsHay2.lastIndexOf('ab', 7, 'ucs2'), 4, 'ucs2 lastIndexOf even match');

    // Large Linear-backed (96 KiB) haystack search
    const lin = Buffer.alloc(98304, 0x78); // 'x'
    lin.write('</head>', 70003);
    lin.write('</head>', 90005);
    eq(lin.indexOf('</head>'), 70003, 'linear indexOf string');
    eq(lin.indexOf('</head>', 70004), 90005, 'linear indexOf string 2nd');
    eq(lin.lastIndexOf('</head>'), 90005, 'linear lastIndexOf string');
    eq(lin.lastIndexOf('</head>', 90004), 70003, 'linear lastIndexOf string 1st');
    eq(lin.indexOf(Buffer.from('</head>')), 70003, 'linear indexOf buf');
    eq(lin.indexOf(60), 70003, 'linear indexOf byte');
    eq(lin.lastIndexOf(62), 90011, 'linear lastIndexOf byte');
  }

  // --- 3. Buffer.byteLength ---
  {
    eq(Buffer.byteLength(''), 0, 'byteLength empty');
    eq(Buffer.byteLength('hello world'), 11, 'byteLength short ascii');
    eq(Buffer.byteLength('a'.repeat(500)), 500, 'byteLength long ascii');
    eq(Buffer.byteLength('\u007f'), 1, 'byteLength 0x7f');
    eq(Buffer.byteLength('\u0080'), 2, 'byteLength 0x80 latin1');
    eq(Buffer.byteLength('\u00ff'), 2, 'byteLength 0xff latin1');
    eq(Buffer.byteLength('héllo'), 6, 'byteLength latin1 word');
    eq(Buffer.byteLength('\u07ff'), 2, 'byteLength 0x7ff');
    eq(Buffer.byteLength('\u0800'), 3, 'byteLength 0x800');
    eq(Buffer.byteLength('€'), 3, 'byteLength euro');
    eq(Buffer.byteLength('🚀'), 4, 'byteLength astral pair');
    eq(Buffer.byteLength('\ud800'), 3, 'byteLength lone high surrogate');
    eq(Buffer.byteLength('\udc00'), 3, 'byteLength lone low surrogate');
    eq(Buffer.byteLength('\udc00\ud800'), 6, 'byteLength reversed surrogates');
    eq(Buffer.byteLength('\ud800a'), 4, 'byteLength lone high + ascii');
    // Sliced & roped strings (including cross-leaf surrogate pair!)
    const base = 'prefix-' + 'héllo-'.repeat(20) + 'suffix';
    eq(Buffer.byteLength(base), 7 + 20 * 7 + 6, 'byteLength rope latin1');
    eq(Buffer.byteLength(base.slice(0, 7)), 7, 'byteLength ascii slice of latin1');
    const crossLeaf = ('a'.repeat(40) + '\ud83d') + ('\ude80' + 'b'.repeat(40));
    eq(Buffer.byteLength(crossLeaf), 40 + 4 + 40, 'byteLength cross-leaf surrogate pair');
    eq(Buffer.byteLength('a'.repeat(300) + '€' + 'b'.repeat(300)), 603, 'byteLength long wide rope');
    eq(Buffer.byteLength('abcd', 'hex'), 2, 'byteLength hex');
    eq(Buffer.byteLength('ab', 'utf16le'), 4, 'byteLength utf16le');
    eq(Buffer.byteLength('hé', 'latin1'), 2, 'byteLength latin1 enc');
    eq(Buffer.byteLength(new Uint8Array(13)), 13, 'byteLength Uint8Array');
  }

  // --- 4. write / utf8Write / toString / utf8Slice / from / subarray ---
  {
    const buf = Buffer.alloc(16, 0x2e); // '.'
    eq(buf.write('hello', 2, 10, 'utf8'), 5, 'write ascii');
    eq(buf.toString('utf8', 2, 7), 'hello', 'toString slice ascii');
    eq(buf.utf8Slice(0, 9), '..hello..', 'utf8Slice');

    // UTF-8 write truncation must not emit partial multi-byte sequence
    const t = Buffer.alloc(5, 0x58); // 'X'
    eq(t.utf8Write('a€b', 0, 3), 1, 'utf8Write truncate before 3-byte');
    eq(t.toString('utf8', 0, 3), 'aXX', 'utf8Write did not clobber on truncate');
    eq(t.utf8Write('a€b', 0, 4), 4, 'utf8Write fits 1+3');
    eq(t.toString('utf8', 0, 4), 'a€', 'utf8Slice 1+3');

    // BOM preserved in Buffer.prototype.toString('utf8')
    const withBom = Buffer.from([0xef, 0xbb, 0xbf, 0x41]);
    eq(withBom.toString('utf8'), '\ufeffA', 'BOM preserved');
    // Invalid UTF-8 replaced with U+FFFD
    eq(Buffer.from([0x41, 0xff, 0x42]).toString('utf8'), 'A\ufffdB', 'invalid byte -> FFFD');
    // Buffer.from(str) with static literal, dynamic ASCII, Latin-1, wide, rope
    eq(Buffer.from('static-ascii').toString(), 'static-ascii', 'from static ascii');
    eq(Buffer.from('dyn-' + 'ascii-' + 123).toString(), 'dyn-ascii-123', 'from rope ascii');
    eq(Buffer.from('café 🚀').toString(), 'café 🚀', 'from wide utf8');
    eq(Buffer.from('static-ascii') instanceof Buffer, true, 'from instanceof Buffer');

    // Linear-backed (96 KiB) write & slice
    const big = Buffer.alloc(98304);
    eq(big.write('hello linear 🚀', 70000), 17, 'linear write');
    eq(big.toString('utf8', 70000, 70017), 'hello linear 🚀', 'linear toString utf8');
    eq(big.write('pure ascii chunk', 100), 16, 'linear write ascii');
    eq(big.toString('utf8', 100, 116), 'pure ascii chunk', 'linear toString ascii');

    // subarray edge cases
    const src = Buffer.from('0123456789');
    const s1 = src.subarray(2, 6);
    eq(s1 instanceof Buffer, true, 'subarray instanceof Buffer');
    eq(s1.toString(), '2345', 'subarray(2, 6)');
    eq(src.subarray(-3).toString(), '789', 'subarray(-3)');
    eq(src.subarray(-0.5, 3.9).toString(), '012', 'subarray(-0.5, 3.9)');
    eq(src.subarray(NaN, Infinity).toString(), '0123456789', 'subarray(NaN, Inf)');
    eq(src.subarray(-Infinity, -100).length, 0, 'subarray(-Inf, -100)');
    eq(src.subarray(5, 2).length, 0, 'subarray(5, 2)');
    eq(src.subarray({ valueOf() { return 3; } }, { valueOf() { return 6; } }).toString(), '345', 'subarray valueOf');
    s1[0] = 0x5a; // 'Z'
    eq(src[2], 0x5a, 'subarray shares backing');
  }

  // --- 5. process.env (post-load trap-free fast path + all invariants) ---
  {
    const K1 = '__WAVE3C_TEST_A__';
    const K2 = '__WAVE3C_TEST_B__';
    delete process.env[K1];
    delete process.env[K2];

    // Trigger load and repeated reads
    eq(process.env[K1], undefined, 'env missing');
    eq(K1 in process.env, false, 'env missing in');
    process.env[K1] = 'hello';
    for (let i = 0; i < 10; i++) {
      eq(process.env[K1], 'hello', 'env repeat read');
    }
    eq(K1 in process.env, true, 'env present in');
    eq(Object.keys(process.env).includes(K1), true, 'env Object.keys');
    const d = Object.getOwnPropertyDescriptor(process.env, K1);
    eq(d.value, 'hello', 'env desc value');
    eq(d.writable && d.enumerable && d.configurable, true, 'env desc flags');

    // Coercion on set
    process.env[K2] = 12345;
    eq(process.env[K2], '12345', 'env set number coerced');
    process.env[K2] = undefined;
    eq(process.env[K2], 'undefined', 'env set undefined coerced');
    process.env[K2] = null;
    eq(process.env[K2], 'null', 'env set null coerced');

    // defineProperty valid & invalid
    Object.defineProperty(process.env, K2, { value: 99, writable: true, enumerable: true, configurable: true });
    eq(process.env[K2], '99', 'env defineProperty coerced');
    assertThrowsCode(() => {
      Object.defineProperty(process.env, K2, { get() { return 'x'; } });
    }, 'ERR_INVALID_OBJECT_DEFINE_PROPERTY', 'env defineProperty getter');
    assertThrowsCode(() => {
      Object.defineProperty(process.env, K2, { value: 'x', writable: false, enumerable: true, configurable: true });
    }, 'ERR_INVALID_OBJECT_DEFINE_PROPERTY', 'env defineProperty non-writable');
    assertThrowsCode(() => {
      Object.defineProperty(process.env, K2, { value: 'x', writable: true, enumerable: true, configurable: false });
    }, 'ERR_INVALID_OBJECT_DEFINE_PROPERTY', 'env defineProperty non-configurable');

    // Delete present & missing
    eq(delete process.env[K1], true, 'env delete present');
    eq(process.env[K1], undefined, 'env after delete');
    eq(K1 in process.env, false, 'env in after delete');
    eq(delete process.env[K1], true, 'env delete missing');
    eq(delete process.env[K2], true, 'env delete K2');

    // Symbol & prototype behavior
    const sym = Symbol('wave3c');
    eq(process.env[sym], undefined, 'env symbol get');
    eq(sym in process.env, false, 'env symbol has');
    eq(delete process.env[sym], true, 'env symbol delete');
    assertThrowsCode(() => { process.env[sym] = 'x'; }, null, 'env symbol set');
    eq(process.env.toString === Object.prototype.toString, true, 'env toString');
    eq(Reflect.get(process.env, 'toString', {}) === Object.prototype.toString, true, 'env Reflect.get toString');
  }
}

console.log('PASS');
