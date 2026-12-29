'use strict';

function eq(actual, expected, label) {
  if (actual !== expected) {
    throw new Error(
      label + ': expected ' + JSON.stringify(expected) + ', got ' + JSON.stringify(actual)
    );
  }
}

// 1. Exhaustive indexOf / includes / lastIndexOf / startsWith / endsWith across 0..=128 bytes
{
  const alphabet = 'abcdefghijklmnopqrstuvwxyz0123456789-_/.:?&=';
  function makeDyn(n, fillChar) {
    let s = '';
    for (let i = 0; i < n; i++) {
      s += fillChar || alphabet[i % (alphabet.length - 4)];
    }
    // Force flat StringBytes rather than rope for medium lengths
    return ('!' + s).slice(1);
  }

  for (let len = 0; len <= 128; len++) {
    const base = makeDyn(len, 'x');
    eq(base.indexOf(''), 0, 'empty needle len=' + len);
    eq(base.indexOf('', len), len, 'empty needle at end len=' + len);
    eq(base.indexOf('', len + 5), len, 'empty needle past end len=' + len);
    eq(base.includes(''), true, 'includes empty len=' + len);
    eq(base.lastIndexOf(''), len, 'lastIndexOf empty len=' + len);
    eq(base.indexOf('Q'), -1, 'miss 1-byte len=' + len);
    eq(base.indexOf('QQ'), -1, 'miss 2-byte len=' + len);
    eq(base.indexOf('QQQ'), -1, 'miss 3-byte len=' + len);
    eq(base.includes('QQ'), false, 'includes miss 2-byte len=' + len);

    const needles = ['Z', 'ZQ', 'ZQX', 'ZQXWV', 'ZQXWV9876543210!@'];
    for (let ni = 0; ni < needles.length; ni++) {
      const litNeedle = needles[ni];
      const dynNeedle = ('#' + litNeedle).slice(1);
      const nlen = litNeedle.length;
      if (nlen > len) {
        eq(base.indexOf(litNeedle), -1, 'oversize lit ' + nlen + '>' + len);
        eq(base.indexOf(dynNeedle), -1, 'oversize dyn ' + nlen + '>' + len);
        continue;
      }
      // Test boundary positions: 0, 1, 3, 4, 7, 8, 15, 16, 31, 32, 63, 64, and len - nlen
      const positions = [0, 1, 2, 3, 4, 7, 8, 14, 15, 16, 30, 31, 32, 47, 62, 63, 64, len - nlen];
      for (let pi = 0; pi < positions.length; pi++) {
        const pos = positions[pi];
        if (pos < 0 || pos > len - nlen) continue;
        const hay = ('!' + base.slice(0, pos) + litNeedle + base.slice(pos + nlen)).slice(1);
        eq(hay.indexOf(litNeedle), pos, 'lit indexOf len=' + len + ' nlen=' + nlen + ' pos=' + pos);
        eq(hay.indexOf(dynNeedle), pos, 'dyn indexOf len=' + len + ' nlen=' + nlen + ' pos=' + pos);
        eq(hay.includes(litNeedle), true, 'lit includes len=' + len + ' pos=' + pos);
        eq(hay.includes(dynNeedle), true, 'dyn includes len=' + len + ' pos=' + pos);
        eq(hay.indexOf(litNeedle, pos), pos, 'indexOf from pos len=' + len + ' pos=' + pos);
        eq(hay.indexOf(litNeedle, pos + 1), -1, 'indexOf after pos len=' + len + ' pos=' + pos);
        eq(hay.lastIndexOf(litNeedle), pos, 'lit lastIndexOf len=' + len + ' pos=' + pos);
        eq(hay.lastIndexOf(dynNeedle), pos, 'dyn lastIndexOf len=' + len + ' pos=' + pos);
        if (pos > 0) {
          eq(hay.lastIndexOf(litNeedle, pos - 1), -1, 'lastIndexOf before pos=' + pos);
        }
        eq(hay.startsWith(litNeedle), pos === 0, 'startsWith lit pos=' + pos);
        eq(hay.startsWith(dynNeedle), pos === 0, 'startsWith dyn pos=' + pos);
        eq(hay.endsWith(litNeedle), pos === len - nlen, 'endsWith lit pos=' + pos);
        eq(hay.endsWith(dynNeedle), pos === len - nlen, 'endsWith dyn pos=' + pos);
      }
    }
  }

  // Overlapping 2-char pairs across all SIMD lane boundaries (4, 8, 16, 32, 64)
  for (let pad = 0; pad <= 70; pad++) {
    const prefix = makeDyn(pad, 'x');
    const s1 = ('!' + prefix + 'aaab').slice(1);
    eq(s1.indexOf('aab'), pad + 1, 'overlap aaab pad=' + pad);
    eq(s1.indexOf(('#' + 'aab').slice(1)), pad + 1, 'overlap dyn aaab pad=' + pad);
    eq(s1.lastIndexOf('aab'), pad + 1, 'lastIndexOf aaab pad=' + pad);

    const s2 = ('!' + prefix + 'abababac').slice(1);
    eq(s2.indexOf('ababac'), pad + 2, 'overlap abababac pad=' + pad);

    const s3 = ('!' + prefix + '////api').slice(1);
    eq(s3.indexOf('//a'), pad + 2, 'overlap ////api pad=' + pad);
  }

  // Long haystacks (>= 64 bytes) with frequent-first/rare-second and both-frequent anchors
  const longSpaces = ('!' + ' '.repeat(95) + 'X_tail').slice(1);
  eq(longSpaces.indexOf(' X'), 94, 'freq-first rare-second hit');
  eq(longSpaces.indexOf(' Y'), -1, 'freq-first rare-second miss');
  const longCommon = ('!' + 'er_te_st_an_on_in_'.repeat(8) + 'en_target!').slice(1);
  eq(longCommon.indexOf('en_target'), 144, 'both-freq long hit');
  eq(longCommon.indexOf('en_missing'), -1, 'both-freq long miss');

  // Non-zero slice view offsets (count >= 32 and >= capacity/4 keeps String.info start > 0)
  const backing = ('!' + '0123456789abcdef'.repeat(4)).slice(1); // 64 bytes
  const view = backing.slice(11, 55); // 44 bytes, non-zero start offset 11
  eq(view.indexOf('f012'), 4, 'sliced view indexOf');
  eq(view.indexOf(('#' + 'ef01').slice(1), 10), 19, 'sliced view dyn indexOf with start');
  eq(view.lastIndexOf('ef01'), 35, 'sliced view lastIndexOf');

  // Unflattened ropes
  const ropeLeft = ('!' + 'a'.repeat(45) + '/api').slice(1);
  const ropeRight = ('!' + '/greet?name=Robin' + 'b'.repeat(40)).slice(1);
  const rope = ropeLeft + ropeRight;
  eq(rope.indexOf('/api/greet'), 45, 'rope boundary straddle indexOf');
  eq(rope.includes('?name=Robin'), true, 'rope includes');
  eq(rope.lastIndexOf('/greet'), 49, 'rope lastIndexOf');

  // StaticString haystacks (short & > 8 units for i16x8 SIMD single & pair scans)
  const staticHay = '/_next/static/chunks/main-app-1234567890abcdef.js';
  eq(staticHay.indexOf('?'), -1, 'static 1-char miss');
  eq(staticHay.indexOf('.'), 46, 'static 1-char hit');
  eq(staticHay.indexOf('chunks/main'), 14, 'static multi-char hit');
  eq(staticHay.indexOf('chunks/other'), -1, 'static multi-char miss');

  // Latin-1 (0x80..0xFF) & wide UTF-16 needles and haystacks
  const latin1Hay = ('!' + 'caf\u00e9-\u00ff-na\u00efve-\u0080-end').slice(1);
  eq(latin1Hay.indexOf('\u00e9-\u00ff'), 3, 'latin1 pair lit');
  eq(latin1Hay.indexOf(('#' + '\u00efve-\u0080').slice(1)), 9, 'latin1 pair dyn');
  eq(latin1Hay.indexOf('\u0100'), -1, 'wide 1-unit needle on narrow hay');
  eq(latin1Hay.indexOf('\u0100\u0101'), -1, 'wide 2-unit needle on narrow hay');
  eq(latin1Hay.indexOf('ca\u1234\u00e9'), -1, 'wide middle unit needle on narrow hay');

  const wideHay = ('!' + 'alpha-\u20ac\u20ac-\ud83d\ude80-omega').slice(1);
  eq(wideHay.indexOf('\u20ac-\ud83d\ude80'), 7, 'wide hay wide needle');
  eq(wideHay.indexOf(('#' + '-omega').slice(1)), 11, 'wide hay narrow dyn needle');
  eq(wideHay.lastIndexOf('\u20ac'), 7, 'wide hay lastIndexOf');
}

// 2. Negative-atom caching, O(1) hash/atom equality, Map/Set, obj[key], and .length
{
  const obj = { '/api/greet': 42, StaticKey: 99, a: 1, b: 2, c: 3 };
  const dict = { x: 1, y: 2, '/api/dynamic_hit': 777 };
  delete dict.x; // transition to dictionary mode

  const mapSmall = new Map();
  mapSmall.set('/api/greet', 'static-route');
  mapSmall.set(('!' + '/user/profile/1').slice(1), 'u1');
  mapSmall.set(('!' + '/user/profile/2').slice(1), 'u2');

  const mapLarge = new Map();
  const setLarge = new Set();
  for (let i = 0; i < 80; i++) {
    const k = '/item/entry-' + (1000 + i);
    mapLarge.set(k, i * 10);
    setLarge.add(k);
  }
  mapLarge.set('/api/greet', 12345);
  setLarge.add('/api/greet');

  // Dynamic string NOT in static table: exercise .length before and after negative-atom stamping
  const nonStatic = ('!' + '/api/greet?name=Robin_' + 'x'.repeat(50)).slice(1);
  eq(nonStatic.length, 72, 'length before lookup');
  for (let r = 0; r < 20; r++) {
    eq(obj[nonStatic], undefined, 'shaped obj miss #' + r);
    eq(dict[nonStatic], undefined, 'dict obj miss #' + r);
    eq(nonStatic === '/api/greet', false, 'nonStatic === literal #' + r);
    eq(nonStatic === 'StaticKey', false, 'nonStatic === StaticKey #' + r);
    eq(mapSmall.get(nonStatic), undefined, 'mapSmall miss #' + r);
    eq(mapLarge.get(nonStatic), undefined, 'mapLarge miss #' + r);
    eq(setLarge.has(nonStatic), false, 'setLarge miss #' + r);
    eq(nonStatic.length, 72, 'length preserved after negative-atom #' + r);
  }
  dict[nonStatic] = 'stored-dynamic';
  eq(dict[nonStatic], 'stored-dynamic', 'dict hit with negative-atom key');
  const nonStaticCopy = ('?' + '/api/greet?name=Robin_' + 'x'.repeat(50)).slice(1);
  eq(nonStatic === nonStaticCopy, true, 'equal 72B nonStatic strings');
  eq(dict[nonStaticCopy], 'stored-dynamic', 'dict hit via fresh equal dynamic string');

  // Dynamic string that IS in static table: positive atom upgrade + .length preservation
  const dynStatic = ('/' + 'api') + ('/' + 'greet');
  eq(dynStatic.length, 10, 'dynStatic length before');
  for (let r = 0; r < 20; r++) {
    eq(obj[dynStatic], 42, 'obj[dynStatic] #' + r);
    eq(dynStatic === '/api/greet', true, 'dynStatic === /api/greet #' + r);
    eq(dynStatic === '/api/other', false, 'dynStatic !== /api/other #' + r);
    eq(mapSmall.get(dynStatic), 'static-route', 'mapSmall.get(dynStatic) #' + r);
    eq(mapLarge.get(dynStatic), 12345, 'mapLarge.get(dynStatic) #' + r);
    eq(setLarge.has(dynStatic), true, 'setLarge.has(dynStatic) #' + r);
    eq(dynStatic.length, 10, 'dynStatic length after #' + r);
  }

  // Asymmetric comparison: atomized positive dynamic string vs same-length negative-atom dynamic string
  const sameLenNonStatic = ('!' + '/api/greex').slice(1); // length 10, not in static table
  eq(obj[sameLenNonStatic], undefined, 'stamp negative atom on 10B string');
  eq(dynStatic === sameLenNonStatic, false, 'positive atom !== negative atom');
  eq(sameLenNonStatic === dynStatic, false, 'negative atom !== positive atom');
  eq(mapSmall.get(sameLenNonStatic), undefined, 'mapSmall asymmetric miss');

  // Exhaustive flat string equality across all packed-word sizes (1..=65 bytes) and slice offsets
  const eqLengths = [1, 2, 3, 4, 5, 6, 7, 8, 9, 12, 15, 16, 17, 23, 24, 25, 31, 32, 33, 63, 64, 65];
  for (let li = 0; li < eqLengths.length; li++) {
    const L = eqLengths[li];
    let raw = '';
    for (let k = 0; k < L; k++) raw += String.fromCharCode(65 + ((k * 7) % 26));
    const a = ('!' + raw).slice(1);
    const b = ('____________' + raw + '____________').slice(12, 12 + L);
    eq(a === b, true, 'flat eq L=' + L);
    // Near-misses at first, second, middle, penultimate, and last byte
    const positions = [0, 1, L >> 1, L - 2, L - 1];
    for (let pi = 0; pi < positions.length; pi++) {
      const p = positions[pi];
      if (p < 0 || p >= L) continue;
      const diff = ('?' + raw.slice(0, p) + '#' + raw.slice(p + 1)).slice(1);
      eq(a === diff, false, 'flat neq L=' + L + ' at=' + p);
      // Also test after populating Map hashes
      const m = new Map();
      m.set(a, 1);
      eq(m.get(b), 1, 'map hit L=' + L);
      eq(m.get(diff), undefined, 'map miss L=' + L + ' at=' + p);
    }
  }
}

// 3. Bulk concatenation, empty short-circuiting, rope edge slicing, and chunked JSON.stringify
{
  const dyn = ('!' + 'Robin').slice(1);
  const empty = ('!').slice(1);
  eq('' + dyn, 'Robin', 'empty lit + dyn');
  eq(dyn + '', 'Robin', 'dyn + empty lit');
  eq(empty + dyn, 'Robin', 'empty dyn + dyn');
  eq(dyn + empty, 'Robin', 'dyn + empty dyn');
  eq(empty + 'literal', 'literal', 'empty dyn + lit');
  eq('literal' + empty, 'literal', 'lit + empty dyn');
  eq(`prefix${''}`, 'prefix', 'template prefix + empty');
  eq(`${''}suffix`, 'suffix', 'template empty + suffix');
  eq(`${''}middle${''}`, 'middle', 'template empty + middle + empty');
  eq(`${dyn}`, 'Robin', 'template single dyn');
  eq(`${'staticOnly'}`, 'staticOnly', 'template single static');

  // Template embedding a narrow StringRope and Latin-1 StringBytes
  const subRope = ('!' + 'A'.repeat(40)).slice(1) + ('!' + 'B'.repeat(40)).slice(1);
  const latPart = ('!' + 'c\u00e9dille').slice(1);
  const html = `<section class="card">${subRope}<span>${latPart}</span></section>`;
  eq(html.length, 22 + 80 + 6 + 7 + 17, 'template with rope + latin1 length');
  eq(html.includes('AAAAABBBBB'), true, 'template rope boundary');
  eq(html.includes('<span>c\u00e9dille</span>'), true, 'template latin1 content');

  // Rope full-leaf edge slice
  const rightLeaf = ('!' + 'exact_right_leaf_payload_0123456789').slice(1);
  const bigRope = ('!' + 'L'.repeat(50)).slice(1) + rightLeaf;
  const slicedRight = bigRope.slice(50);
  eq(slicedRight, rightLeaf, 'rope full right-leaf slice');

  // Array.prototype.join with 1..40-byte literals & dynamic strings
  const joinParts = ['<!DOCTYPE html>', '<html>', '<head>', '<title>', dyn, '</title>', '</head>', '<body>', subRope, '</body>', '</html>'];
  const joined = joinParts.join('');
  eq(joined.startsWith('<!DOCTYPE html><html><head><title>Robin</title>'), true, 'Array.join prefix');
  eq(joined.endsWith('BBBB</body></html>'), true, 'Array.join suffix');

  // Chunked escaped JSON.stringify: React Flight RSC-style 6 KiB payload + all escape classes
  let rscChunk = '0:["$","div",null,{"className":"hero-card","title":"Hello \\"Robin\\"\\nLine2\\tTabbed\\r\\b\\f\\u0000\\u0007\\u000b\\u001f","items":[';
  for (let i = 0; i < 60; i++) {
    if (i > 0) rscChunk += ',';
    rscChunk += `{"id":${i},"label":"Item #${i} with \\"quotes\\" and\\nnewline and slash \\\\ and plain text span 0123456789abcdef0123456789abcdef"}`;
  }
  rscChunk += ']}]\n';
  eq(rscChunk.length > 6000, true, 'rscChunk > 6 KiB');

  const payload = {
    a: 'short',
    b: '',
    c: 'q"w',
    latin: ('!' + 'caf\u00e9\n"lat\u00ff"' + 'x'.repeat(40)).slice(1),
    wideClean: 'euro-\u20ac-rocket-\ud83d\ude80-' + 'w'.repeat(30),
    wideEscaped: ('!' + 'start\n\u20ac-' + 'w'.repeat(40) + '"mid"\t\ud83d\ude80-' + 'z'.repeat(40)).slice(1),
    rsc: rscChunk,
    staticEsc: 'first"second\\third\nfourth_0123456789abcdef_fifth"end',
  };
  const encoded = JSON.stringify(payload);
  const decoded = JSON.parse(encoded);
  eq(decoded.a, payload.a, 'json short');
  eq(decoded.b, payload.b, 'json empty');
  eq(decoded.c, payload.c, 'json short escaped');
  eq(decoded.latin, payload.latin, 'json latin1 escaped');
  eq(decoded.wideClean, payload.wideClean, 'json wide clean');
  eq(decoded.wideEscaped, payload.wideEscaped, 'json wide chunked escaped');
  eq(decoded.rsc, payload.rsc, 'json 6 KiB RSC chunk roundtrip');
  eq(decoded.staticEsc, payload.staticEsc, 'json static chunked escaped');

  // Lone surrogates vs paired surrogates in JSON.stringify
  eq(JSON.stringify('\ud800'), '"\\ud800"', 'lone high surrogate');
  eq(JSON.stringify('\udfff'), '"\\udfff"', 'lone low surrogate');
  eq(JSON.stringify('\ud800A'), '"\\ud800A"', 'high surrogate + ASCII');
  eq(JSON.stringify('\udc00\ud800'), '"\\udc00\\ud800"', 'reversed surrogates');
  eq(JSON.stringify('\ud83d\ude80'), '"\ud83d\ude80"', 'valid surrogate pair');
  eq(JSON.stringify('prefix\n\ud800_' + 'a'.repeat(32) + '_\ud83d\ude80'), '"prefix\\n\\ud800_' + 'a'.repeat(32) + '_\ud83d\ude80"', 'mixed escape + lone + span + pair');
}

console.log('wave10-string-hash-simd-json ok');
