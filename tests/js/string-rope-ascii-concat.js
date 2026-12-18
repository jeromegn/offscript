function assertEq(actual, expected, label) {
  if (actual !== expected) {
    throw new Error(label + ': expected ' + JSON.stringify(expected) + ', got ' + JSON.stringify(actual));
  }
}

function assertBytesEq(actual, expected, label) {
  assertEq(actual.length, expected.length, label + ' length');
  for (let i = 0; i < expected.length; i++) {
    if (actual[i] !== expected[i]) {
      throw new Error(label + ' byte[' + i + ']: expected ' + expected[i] + ', got ' + actual[i]);
    }
  }
}

// 1. ASCII rope & flat concatenation across boundary lengths + owner/tail aliasing immutability
{
  const widths = [0, 1, 2, 3, 4, 5, 7, 8, 9, 12, 15, 16, 19, 20, 23, 24, 25, 31, 32, 33, 47, 55, 56, 63, 64, 65, 129, 256, 257];
  const alpha = 'abcdefghijklmnopqrstuvwxyz0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ-_';
  function makeAscii(n) {
    let out = '';
    for (let i = 0; i < n; i++) out += alpha[i & 63];
    return out;
  }
  for (let i = 0; i < widths.length; i++) {
    const a = makeAscii(widths[i]);
    const b = makeAscii(widths[(i * 7 + 3) % widths.length]);
    const c = makeAscii(widths[(i * 5 + 11) % widths.length]);
    const ab = a + b;
    assertEq(ab.length, a.length + b.length, 'ab len ' + i);
    assertEq(ab.slice(0, a.length), a, 'ab prefix ' + i);
    assertEq(ab.slice(a.length), b, 'ab suffix ' + i);
    const abc = a + '::' + b + '::' + c;
    assertEq(abc.length, a.length + b.length + c.length + 4, 'abc len ' + i);
    assertEq(abc.slice(0, a.length), a, 'abc a ' + i);
    assertEq(abc.slice(a.length + 2, a.length + 2 + b.length), b, 'abc b ' + i);
    assertEq(abc.slice(a.length + 2 + b.length + 2), c, 'abc c ' + i);
  }

  // Aliasing across FS_STRING_OWNER spare padding & right-leaf rope tail coalescing
  const baseTag = '<' + 'header';
  const openA = baseTag + '>';
  const openB = baseTag + ' class="top">';
  assertEq(baseTag, '<header', 'baseTag untouched');
  assertEq(openA, '<header>', 'openA');
  assertEq(openB, '<header class="top">', 'openB');

  let attrTag = '<' + 'article';
  const snap0 = attrTag;
  attrTag = attrTag + ' ' + 'class' + '="' + 'card featured' + '"';
  const snap1 = attrTag;
  attrTag = attrTag + ' ' + 'data-sku' + '="' + 'SKU-1000';
  const snap2 = attrTag;
  const branchQuote = attrTag + '"';
  const branchAlt = attrTag + '-ALT"';
  const closed = branchQuote + '>';
  assertEq(snap0, '<article', 'snap0');
  assertEq(snap1, '<article class="card featured"', 'snap1');
  assertEq(snap2, '<article class="card featured" data-sku="SKU-1000', 'snap2');
  assertEq(branchQuote, '<article class="card featured" data-sku="SKU-1000"', 'branchQuote');
  assertEq(branchAlt, '<article class="card featured" data-sku="SKU-1000-ALT"', 'branchAlt');
  assertEq(closed, '<article class="card featured" data-sku="SKU-1000">', 'closed');
}

// 2. Evaluation order & custom toPrimitive returning StaticString vs dynamic rope
{
  const order = [];
  const litObj = {
    [Symbol.toPrimitive](hint) {
      order.push('lit:' + hint);
      return 'STATIC_LIT';
    }
  };
  const ropeObj = {
    valueOf() {
      order.push('rope:val');
      return ('left_dynamic_segment_' + '12345') + ('_right_dynamic_segment_' + '67890');
    }
  };
  const joined = '[' + litObj + '|' + ropeObj + ']';
  assertEq(order.join(','), 'lit:default,rope:val', 'toPrimitive order');
  assertEq(joined, '[STATIC_LIT|left_dynamic_segment_12345_right_dynamic_segment_67890]', 'toPrimitive result');
}

// 3. Latin-1 (0x80..0xff) & BMP (0x100..0xffff) across ropes, comparisons, charCodeAt, slice
{
  const planCount = 12;
  const inStock = 11;
  const cat = 'compute';
  const summary = planCount + ' plans \u00b7 ' + inStock + ' in stock \u00b7 filter: ' + cat;
  const wrapped = '<header class="top"><span class="summary">' + summary + '</span><span class="lat">caf\u00e9 \u00ff \u00a3 \u0080</span></header>';
  assertEq(
    wrapped,
    '<header class="top"><span class="summary">12 plans \u00b7 11 in stock \u00b7 filter: compute</span><span class="lat">caf\u00e9 \u00ff \u00a3 \u0080</span></header>',
    'latin1 rope ==='
  );
  assertEq(wrapped.indexOf('\u00b7'), 51, 'latin1 dot index');
  assertEq(wrapped.charCodeAt(51), 0x00b7, 'latin1 dot charCodeAt');
  assertEq(wrapped.slice(42, 82), '12 plans \u00b7 11 in stock \u00b7 filter: compute', 'latin1 slice');

  // Lexicographical < / > across ropes
  const r1 = ('prefix_ascii_segment_0123456789_' + 'middle_caf\u00e9_') + 'suffix_A';
  const r2 = ('prefix_ascii_segment_0123456789_' + 'middle_caf\u00e9_') + 'suffix_B';
  const r3 = ('prefix_ascii_segment_0123456789_' + 'middle_caf\u00ea_') + 'suffix_A';
  assertEq(r1 < r2, true, 'rope < suffix');
  assertEq(r2 > r1, true, 'rope > suffix');
  assertEq(r1 < r3, true, 'rope < latin1');
  assertEq(r1 === ('prefix_ascii_segment_0123456789_middle_caf\u00e9_suffix_A'), true, 'rope === literal');

  // 1-byte owner -> 2-byte BMP promotion without mutating earlier alias
  let narrowOwner = '<' + 'div';
  const narrowSnap = narrowOwner;
  const widePromoted = narrowOwner + '\u2603\u65e5\u672c\u8a9e>';
  assertEq(narrowSnap, '<div', 'narrowSnap untouched on wide promotion');
  assertEq(widePromoted, '<div\u2603\u65e5\u672c\u8a9e>', 'widePromoted value');
  assertEq(widePromoted.charCodeAt(4), 0x2603, 'snowman charCodeAt');
  assertEq(widePromoted.slice(0, 4), '<div', 'narrowed ASCII slice from wide string');

  const bmpRope = ('section_header_0123456789: ' + '\u2603 snowman ') + ('and \u20ac euro ' + 'footer_0123456789');
  assertEq(bmpRope.charCodeAt(27), 0x2603, 'bmpRope snowman');
  assertEq(bmpRope.slice(27, 48), '\u2603 snowman and \u20ac euro ', 'bmpRope slice');
}

// 4. Astral surrogate pairs split ACROSS rope leaf boundaries + lone surrogates
{
  // U+1F680 ROCKET = \uD83D\uDE80 -> UTF-8 [0xF0, 0x9F, 0x9A, 0x80]
  const leftWithHigh = '0123456789abcdef_lead_' + '\uD83D';
  const rightWithLow = '\uDE80' + '_trail_0123456789abcdef';
  const splitAstralRope = leftWithHigh + rightWithLow;
  assertEq(splitAstralRope.length, 22 + 2 + 23, 'splitAstralRope UTF-16 length');
  assertEq(splitAstralRope.codePointAt(22), 0x1f680, 'splitAstralRope codePointAt');
  assertEq(splitAstralRope.slice(20, 26), 'd_\uD83D\uDE80_t', 'splitAstralRope slice across pair');

  const enc = new TextEncoder();
  const astralUtf8 = enc.encode(splitAstralRope);
  // 22 ASCII + 4-byte rocket + 23 ASCII = 49 UTF-8 bytes
  assertEq(astralUtf8.length, 49, 'splitAstralRope UTF-8 byte length');
  assertBytesEq(astralUtf8.subarray(22, 26), [0xf0, 0x9f, 0x9a, 0x80], 'splitAstralRope 4-byte UTF-8 sequence');

  // Unpaired high surrogate followed by ASCII across rope boundary -> U+FFFD [0xEF, 0xBF, 0xBD]
  const loneHighRope = leftWithHigh + '_plain_ascii_0123456789';
  const loneUtf8 = enc.encode(loneHighRope);
  assertBytesEq(loneUtf8.subarray(22, 25), [0xef, 0xbf, 0xbd], 'unpaired high surrogate -> U+FFFD');
}

// 5. Deep 10,000-step concat loops (bounded rope depth, linear execution, exact contents)
{
  let tinyLoop = '';
  for (let i = 0; i < 10000; i++) {
    tinyLoop += (i & 1) ? 'a' : 'b';
  }
  assertEq(tinyLoop.length, 10000, '10k tiny append len');
  assertEq(tinyLoop.slice(0, 6), 'bababa', '10k tiny append head');
  assertEq(tinyLoop.slice(9994), 'bababa', '10k tiny append tail');

  let medLoop = '';
  for (let i = 0; i < 10000; i++) {
    medLoop += '<item id="0000">';
  }
  assertEq(medLoop.length, 160000, '10k medium append len');
  assertEq(medLoop.slice(0, 16), '<item id="0000">', '10k medium append head');
  assertEq(medLoop.slice(159984), '<item id="0000">', '10k medium append tail');

  let prepLoop = '';
  for (let i = 0; i < 10000; i++) {
    prepLoop = '[pre_012345]' + prepLoop;
  }
  assertEq(prepLoop.length, 120000, '10k prepend len');
  assertEq(prepLoop.slice(0, 24), '[pre_012345][pre_012345]', '10k prepend head');
  assertEq(prepLoop.slice(-12), '[pre_012345]', '10k prepend tail');

  let ropePlusTiny = ('initial_rope_left_0123456789' + '_initial_rope_right_0123456789');
  for (let i = 0; i < 10000; i++) {
    ropePlusTiny += 'x';
  }
  assertEq(ropePlusTiny.length, 58 + 10000, '10k rope+tiny len');
  assertEq(ropePlusTiny.slice(0, 28), 'initial_rope_left_0123456789', '10k rope+tiny head');
  assertEq(ropePlusTiny.slice(-5), 'xxxxx', '10k rope+tiny tail');
}

// 6. Zero-flatten UTF-8 encoding (TextEncoder.encode, encodeInto, and SSR HTML rope)
{
  const enc = new TextEncoder();
  const dec = new TextDecoder();

  let cards = '';
  for (let i = 0; i < 12; i++) {
    const sku = 'SKU-' + String(1000 + i);
    const title = 'Cloud Instance Plan #' + (i + 1);
    const cls = (i % 4 === 0) ? 'card featured' : 'card';
    const card = '<article class="' + cls + '" data-sku="' + sku + '">'
      + '<header><h3>' + title + '</h3><span class="sku">' + sku + '</span></header>'
      + '<p class="price">$' + ((1200 + i * 450) / 100).toFixed(2) + '/mo</p>'
      + '<ul class="tags"><li>nvme</li><li>dedicated</li></ul>'
      + '<footer><span class="ok">' + ((i * 7) % 19) + ' available</span></footer>'
      + '</article>';
    cards += card;
  }

  // All-ASCII SSR rope
  const asciiPage = '<!doctype html><div class="layout"><main class="grid">' + cards + '</main></div>';
  const asciiBytes = enc.encode(asciiPage);
  assertEq(asciiBytes.length, asciiPage.length, 'asciiPage UTF-8 length === char length');
  assertEq(dec.decode(asciiBytes), asciiPage, 'asciiPage UTF-8 roundtrip');

  // Mixed ASCII + Latin-1 SSR rope (' · ' U+00B7 x 2 -> +2 UTF-8 bytes)
  const latinHeader = '<header class="top"><strong>Offscript Storefront</strong><span class="summary">'
    + (12 + ' plans \u00b7 ' + 11 + ' in stock \u00b7 filter: ' + 'compute')
    + '</span></header>';
  const latinPage = '<!doctype html><div class="layout">' + latinHeader + '<main class="grid">' + cards + '</main></div>';
  const latinBytes = enc.encode(latinPage);
  assertEq(latinBytes.length, latinPage.length + 2, 'latinPage UTF-8 length (+2 for two U+00B7)');
  assertEq(dec.decode(latinBytes), latinPage, 'latinPage UTF-8 roundtrip');

  // encodeInto partial capacity truncation on ASCII & Latin-1 ropes (including split 2-byte boundary)
  const smallAscii = new Uint8Array(50);
  const resAscii = enc.encodeInto(asciiPage, smallAscii);
  assertEq(resAscii.read, 50, 'encodeInto ascii read');
  assertEq(resAscii.written, 50, 'encodeInto ascii written');
  assertEq(dec.decode(smallAscii), asciiPage.slice(0, 50), 'encodeInto ascii prefix');

  // Position U+00B7 right at the last byte of destination buffer so 2-byte UTF-8 cannot fit
  const dotRope = ('0123456789abcdef_prefix_' + '12 plans') + ('\u00b7_suffix_0123456789abcdef');
  // '0123456789abcdef_prefix_12 plans' is 32 ASCII bytes; '\u00b7' needs 2 UTF-8 bytes (33..34).
  const tightBuf = new Uint8Array(33);
  tightBuf[32] = 0x7f;
  const resTight = enc.encodeInto(dotRope, tightBuf);
  assertEq(resTight.read, 32, 'encodeInto stops before 2-byte Latin-1 when 1 byte left');
  assertEq(resTight.written, 32, 'encodeInto written 32');
  assertEq(tightBuf[32], 0x7f, 'encodeInto leaves trailing byte untouched');

  const fitBuf = new Uint8Array(34);
  const resFit = enc.encodeInto(dotRope, fitBuf);
  assertEq(resFit.read, 33, 'encodeInto fits 2-byte Latin-1 when 2 bytes left');
  assertEq(resFit.written, 34, 'encodeInto written 34');
  assertEq(fitBuf[32], 0xc2, 'U+00B7 lead UTF-8 byte');
  assertEq(fitBuf[33], 0xb7, 'U+00B7 trail UTF-8 byte');

  // Deep (> 64 left-spine depth) unflattened ASCII and Latin-1 ropes through UTF-8 encoder
  let deepAscii = '';
  let deepLatin = '';
  for (let i = 0; i < 120; i++) {
    deepAscii += '<div class="deep-segment-012345">';
    deepLatin += '<div class="caf\u00e9-segment-01234">';
  }
  const deepAsciiBytes = enc.encode(deepAscii);
  assertEq(deepAsciiBytes.length, 120 * 33, 'deepAscii UTF-8 length');
  assertEq(dec.decode(deepAsciiBytes), deepAscii, 'deepAscii UTF-8 roundtrip');
  const deepLatinBytes = enc.encode(deepLatin);
  assertEq(deepLatinBytes.length, 120 * 33, 'deepLatin UTF-8 length (+1 per U+00E9)');
  assertEq(dec.decode(deepLatinBytes), deepLatin, 'deepLatin UTF-8 roundtrip');
}

console.log('string-rope-ascii-concat: ok');
