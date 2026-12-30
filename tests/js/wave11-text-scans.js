'use strict';

// Text scans that Wasmtime vectorizes, checked against plain loops: every
// length around a vector, every position of the match, and starts that are not
// aligned to it. No test may read past a string into its neighbour.

function eq(actual, expected, label) {
  if (actual !== expected) {
    throw new Error(label + ': expected ' + JSON.stringify(expected) + ', got ' + JSON.stringify(actual));
  }
}

function flat(length, fill) {
  let text = '';
  for (let i = 0; i < length; i++) text += String.fromCharCode(fill(i));
  // Joining makes the text flat, without the literal's static storage.
  return [text.slice(0, length >> 1), text.slice(length >> 1)].join('');
}

function indexOfSlow(text, needle, from) {
  for (let i = from; i + needle.length <= text.length; i++) {
    let j = 0;
    while (j < needle.length && text.charCodeAt(i + j) === needle.charCodeAt(j)) j++;
    if (j === needle.length) return i;
  }
  return -1;
}

// 1. Needles of two and more units.
{
  const lengths = [0, 1, 2, 3, 7, 8, 9, 15, 16, 17, 18, 31, 32, 33, 47, 48, 49, 64, 65, 100];
  for (const length of lengths) {
    for (let at = 0; at < length; at++) {
      for (const needle of ['ab', 'abc', 'abcdefgh', '..', 'a\u00e9']) {
        // Decoys: the first unit alone just before, the second alone after.
        let text = flat(length, (i) => (i === at - 1 ? 97 : i % 11 === 3 ? 98 : 120));
        text = text.slice(0, at) + needle + text.slice(at);
        for (const from of [0, 1, at, at + 1]) {
          eq(text.indexOf(needle, from), indexOfSlow(text, needle, from), length + '/' + at + '/' + needle);
        }
        const part = ('#' + text + 'ab..abc').slice(1, 1 + text.length);
        eq(part.indexOf(needle), indexOfSlow(part, needle, 0), 'part ' + length + '/' + at);
        const cut = text.slice(0, at + needle.length - 1);
        eq(cut.indexOf(needle), indexOfSlow(cut, needle, 0), 'cut ' + length + '/' + at);
        eq(text.includes(needle), true, 'includes');
      }
    }
  }
  // The needle continues in the text that follows a slice.
  const joined = 'xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxab';
  eq(joined.slice(0, 31).indexOf('ab'), -1, 'needle cut by the slice');
  eq(joined.indexOf('ab'), 30, 'needle at the end');
  eq('\u4e2d' + joined === '' ? 0 : ('\u4e2d' + joined).indexOf('ab'), 31, 'wide text');
}

// 2. JSON strings: every escape at every position, dense and sparse, one-byte
// and wide, short and longer than any buffer reserve.
{
  const names = { 8: '\\b', 9: '\\t', 10: '\\n', 12: '\\f', 13: '\\r', 34: '\\"', 92: '\\\\' };
  const quoteSlow = (text) => {
    let out = '"';
    for (let i = 0; i < text.length; i++) {
      const c = text.charCodeAt(i);
      if (names[c]) out += names[c];
      else if (c < 32) out += '\\u' + ('000' + c.toString(16)).slice(-4);
      else if (c >= 0xd800 && c < 0xdc00 && i + 1 < text.length && text.charCodeAt(i + 1) >= 0xdc00 && text.charCodeAt(i + 1) < 0xe000) {
        out += text[i] + text[++i];
      } else if (c >= 0xd800 && c < 0xe000) out += '\\u' + c.toString(16);
      else out += text[i];
    }
    return out + '"';
  };
  const check = (text, label) => {
    eq(JSON.stringify(text), quoteSlow(text), label);
    eq(JSON.stringify([text, 1, text]), '[' + quoteSlow(text) + ',1,' + quoteSlow(text) + ']', label + ' array');
    const key = {};
    key[text] = text;
    eq(JSON.stringify(key), '{' + quoteSlow(text) + ':' + quoteSlow(text) + '}', label + ' object');
    eq(JSON.parse(JSON.stringify(text)), text, label + ' round trip');
  };
  for (const length of [0, 1, 2, 15, 16, 17, 23, 24, 25, 31, 32, 33, 63, 64, 65]) {
    check(flat(length, (i) => 97 + (i % 26)), 'plain ' + length);
    check(flat(length, () => 34), 'quotes ' + length);
    check(flat(length, (i) => i % 32), 'controls ' + length);
    check(flat(length, (i) => 128 + (i % 128)), 'latin1 ' + length);
    for (let at = 0; at < length; at++) {
      for (const c of [0, 10, 31, 32, 34, 91, 92, 93, 127, 128, 159, 255, 0x2028, 0xd800]) {
        check(flat(length, (i) => (i === at ? c : 98)), 'one of ' + length + ' at ' + at + ' is ' + c);
      }
    }
  }
  check(flat(5000, (i) => (i % 3 ? 34 : 97)), 'dense and long');
  check(flat(5000, (i) => (i % 97 ? 97 : 10)), 'sparse and long');
  check('\u4e2d' + flat(300, (i) => (i % 5 ? 92 : 97)), 'wide');
  check('\ud83d\ude00'.repeat(40) + '\ud83d', 'surrogates');
}

// 3. The line separators in a class: the escape that makes JSON safe in a
// script, and the classes around it that must not be mistaken for it.
{
  const escapes = { '&': '\\u0026', '>': '\\u003e', '<': '\\u003c', '\u2028': '\\u2028', '\u2029': '\\u2029' };
  const literal = /[&><\u2028\u2029]/g;
  const raw = new RegExp('[&><\u2028\u2029]', 'g');
  const escapeSlow = (text) => {
    let out = '';
    for (const c of text) out += escapes[c] || c;
    return out;
  };
  for (const length of [1, 2, 15, 16, 17, 31, 32, 33, 80]) {
    for (let at = 0; at < length; at++) {
      for (const c of ['&', '<', '>', '=', '\u2028', '\u2029', '\u2027', '\u202a', '\u00a0', '\u00ff', '\ufeff']) {
        const text = flat(length, (i) => (i === at ? c.charCodeAt(0) : 100));
        eq(text.replace(literal, (m) => escapes[m]), escapeSlow(text), 'literal ' + length + '/' + at);
        eq(text.replace(raw, (m) => escapes[m]), escapeSlow(text), 'constructor ' + length + '/' + at);
        eq(/[&><\u2028\u2029]/.test(text), escapeSlow(text) !== text, 'test');
        eq(text.search(literal), escapeSlow(text) === text ? -1 : at, 'search');
      }
    }
  }
  const units = ['\n', '\r', '\t', ' ', 'a', 'A', '-', '\u00a0', '\u1680', '\u2027', '\u2028', '\u2029', '\u202a', '\u3000', '\ufeff', '\u4e2d'];
  const matches = (re) => units.map((u) => (re.test(u) ? 1 : 0)).join('');
  eq(matches(/[\u2028\u2029]/), '0000000000110000', 'only the separators');
  eq(matches(/[^\u2028\u2029]/), '1111111111001111', 'all but the separators');
  eq(matches(/[a\u2028\u2029]/i), '0000110000110000', 'ignoring case');
  eq(matches(/[a\u2028\u2029]/u), '0000100000110000', 'unicode');
  eq(matches(/[\u2028]/), '0000000000100000', 'one separator');
  eq(matches(/[\u2028a]/), '0000100000100000', 'one separator and a letter');
  eq(matches(/[^\u2029]/), '1111111111101111', 'all but one separator');
  eq(matches(/[\u2028-\u2029]/), '0000000000110000', 'a range of both');
  eq(matches(/[\u2027-\u2029]/), '0000000001110000', 'a range from before');
  eq(matches(/[ -\u2028]/), '0001111111100000', 'a range to one');
  eq(matches(/[\u2028\u2029-]/), '0000001000110000', 'a final dash');
  eq(matches(/[\s\u2028\u2029]/), '1111000110110110', 'with the spaces');
  eq(matches(/[\S\u2028\u2029]/), '0000111001111001', 'with all but the spaces');
  eq(matches(/[^\s\u2028\u2029]/), '0000111001001001', 'neither spaces nor separators');
  eq(matches(/[^\S\u2028\u2029]/), '1111000110000110', 'spaces but no separators');
  eq(matches(/[\u2028\u2029\w]/), '0000110000110000', 'with a word class');
  eq(matches(/[\u2028\u2029\n\r]/), '1100000000110000', 'the line terminators');
  eq(matches(/a|[\u2028\u2029]/), '0000100000110000', 'an alternative');
  eq(matches(/\u2028|\u2029/), '0000000000110000', 'two alternatives');
  eq(matches(/[\u202\u2028\u2029]/), '0000000000110000', 'an incomplete escape');
  eq('a\u2028\u2028b\u2029c'.replace(/[\u2028\u2029]+/g, '|'), 'a|b|c', 'repeated');
  eq('x\u2028y'.split(/[\u2028\u2029]/).length, 2, 'split');
  const sticky = /[<\u2028\u2029]/y;
  sticky.lastIndex = 1;
  eq(sticky.test('a<b'), true, 'sticky match');
  sticky.lastIndex = 0;
  eq(sticky.test('a<b'), false, 'sticky mismatch');
}

console.log('text scans ok');
