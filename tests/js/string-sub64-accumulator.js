function check(actual, expected, label) {
  if (actual !== expected) {
    throw new Error(label + ': expected ' + JSON.stringify(expected) + ', got ' + JSON.stringify(actual));
  }
}

// 1. Multi-step < 64B accumulator chains (2-part, 3-part, 4-part, 5-part)
// mirroring HTML element & attribute assembly.
function buildElement(tag, attrs, body) {
  let open = '<' + tag;
  for (let i = 0; i < attrs.length; i++) {
    const pair = attrs[i];
    open = open + ' ' + pair[0] + '="' + pair[1] + '"';
  }
  const start = open + '>';
  const close = '</' + tag + '>';
  return start + body + close;
}

check(
  buildElement('span', [['class', 'sku']], 'SKU-1000'),
  '<span class="sku">SKU-1000</span>',
  'html-span'
);
check(
  buildElement('article', [['class', 'card featured'], ['data-sku', 'SKU-1000']], 'ok'),
  '<article class="card featured" data-sku="SKU-1000">ok</article>',
  'html-article-multi-attr'
);
check(
  buildElement('li', [], 'nvme') + buildElement('li', [], 'dedicated'),
  '<li>nvme</li><li>dedicated</li>',
  'html-li-pair'
);

// 2. Branching / aliasing of intermediate prefixes at 2-part, 3-part, and 5-part steps.
function openTag(tag) {
  return '<' + tag;
}

const snapshots = [];
let acc = openTag('div');
snapshots.push(acc);
const p1 = acc;
acc += ' ';
const p2 = p1 + '!';
check(p1, '<div', 'alias-2part-p1');
check(p2, '<div!', 'alias-2part-p2');
check(acc, '<div ', 'alias-2part-acc');

const p3 = acc;
acc = acc + 'id' + '="' + 'main' + '"';
const p4 = p3 + 'class' + '="' + 'box' + '"';
check(p3, '<div ', 'alias-5part-p3');
check(acc, '<div id="main"', 'alias-5part-acc');
check(p4, '<div class="box"', 'alias-5part-p4');

const p5 = acc;
const branchA = p5 + '>' + 'alpha' + '</div>';
const branchB = p5 + '>' + 'beta!' + '</div>';
check(p5, '<div id="main"', 'alias-3part-p5');
check(branchA, '<div id="main">alpha</div>', 'alias-3part-A');
check(branchB, '<div id="main">beta!</div>', 'alias-3part-B');
check(snapshots[0], '<div', 'alias-snapshot0');

// 3. Adversarial toString() aliasing mid-chain (speculative streaming bailout).
const base = openTag('catalogue');
let stolen = '';
const sideEffect = {
  toString() {
    stolen = base + '-STOLEN';
    return 'val';
  }
};
const afterAlias = base + ' ' + 'k' + '="' + sideEffect;
check(base, '<catalogue', 'adv-base');
check(stolen, '<catalogue-STOLEN', 'adv-stolen');
check(afterAlias, '<catalogue k="val', 'adv-result');

// 4. Self-concatenation on owned sub-64 buffers (2-part and 3-part).
let self2 = openTag('ab');
self2 = self2 + self2;
check(self2, '<ab<ab', 'self-2part');
let self3 = openTag('x');
self3 = self3 + '-' + self3;
check(self3, '<x-<x', 'self-3part');

// 5. ASCII -> Latin-1 -> UTF-16 & surrogate pair transitions mid-accumulator.
const enc = new TextEncoder();
function utf8Hex(str) {
  const bytes = enc.encode(str);
  let out = '';
  for (let i = 0; i < bytes.length; i++) {
    if (i > 0) out += ' ';
    const b = bytes[i];
    out += (b < 16 ? '0' : '') + b.toString(16);
  }
  return out;
}

let mixed = openTag('p>');
const asciiPrefix = mixed;
mixed += 'caf\u00e9'; // ASCII -> Latin-1 (0xe9 => UTF-8 c3 a9)
const latinPrefix = mixed;
check(asciiPrefix, '<p>', 'mixed-ascii-prefix');
check(latinPrefix, '<p>caf\u00e9', 'mixed-latin-prefix');
check(utf8Hex(asciiPrefix), '3c 70 3e', 'utf8-ascii');
check(utf8Hex(latinPrefix), '3c 70 3e 63 61 66 c3 a9', 'utf8-latin1');

// 3-part Latin-1 transition from ASCII owned buffer
let midLatin = openTag('span>');
midLatin = midLatin + '12 plans \u00b7 ' + 'ok</span>';
check(midLatin, '<span>12 plans \u00b7 ok</span>', 'mid-latin1-3part');
check(utf8Hex(' \u00b7 '), '20 c2 b7 20', 'utf8-middot');
check(utf8Hex(midLatin).indexOf('c2 b7') > 0, true, 'utf8-mid-latin1-contains-c2b7');

// Latin-1 -> UTF-16 BMP (\u2603) -> surrogate pair (\uD83D\uDE00)
mixed += '\u2603';
const bmpPrefix = mixed;
mixed = mixed + ' ' + '\uD83D\uDE00' + '</p>';
check(latinPrefix, '<p>caf\u00e9', 'mixed-latin-still-intact');
check(bmpPrefix, '<p>caf\u00e9\u2603', 'mixed-bmp');
check(mixed, '<p>caf\u00e9\u2603 \uD83D\uDE00</p>', 'mixed-surrogate');
check(utf8Hex(mixed), '3c 70 3e 63 61 66 c3 a9 e2 98 83 20 f0 9f 98 80 3c 2f 70 3e', 'utf8-full-mixed');

// 6. Crossing the 64-byte boundary cleanly (lengths 1..140, 2-part and 3-part).
let grow = '';
const chunks = [];
const kept = [];
for (let i = 0; i < 45; i++) {
  const letter = String.fromCharCode(65 + (i % 26));
  const digit = String(i % 10);
  grow = grow + letter + digit + '_';
  chunks.push(letter, digit, '_');
  if (i === 10 || i === 20 || i === 21 || i === 22 || i === 44) {
    kept.push(grow);
  }
}
const expected = chunks.join('');
check(grow.length, 135, 'cross64-len');
check(grow === expected, true, 'cross64-eq');
check(grow.slice(60, 69), expected.slice(60, 69), 'cross64-slice');
check(grow.indexOf(expected.slice(62, 70)), 62, 'cross64-indexOf');
const lengths = [33, 63, 66, 69, 135];
for (let i = 0; i < kept.length; i++) {
  check(kept[i], expected.slice(0, lengths[i]), 'cross64-kept-' + i);
}

const at62 = openTag('x'.repeat(61));
const at64 = at62 + 'a' + 'b';
const at65 = at64 + 'c';
check(at62.slice(-3), 'xxx', 'capacity-old-prefix');
check(at64.length, 64, 'capacity-exact-fit');
check(at64.slice(-3), 'xab', 'capacity-full-prefix');
check(at65.slice(-3), 'abc', 'capacity-overflow');
check((at62 + 'z').slice(-3), 'xxz', 'capacity-branch');

const labels = ['start', 'literal-join-segment', 'caf\u00e9', 'end'];
check('|' + labels.join('|'), '|start|literal-join-segment|caf\u00e9|end', 'literal-join');
check('__foo,bar__'.indexOf(['foo', 'bar']), 2, 'joined-indexOf-needle');
check('e\u0301'.normalize(['NFC']), '\u00e9', 'joined-normalize-form');

// 7. Object property lookup & equality with accumulated keys (short & >64B).
const map = Object.create(null);
const keys = [];
for (let i = 0; i < 20; i++) {
  let k = 'prop' + '_';
  k = k + 'k' + i + '_tail';
  if (i >= 15) k = k + '_extra_padding_to_cross_sixty_four_bytes_threshold_123456789012345';
  map[k] = i * 3 + 1;
  keys.push(k);
}
for (let i = 0; i < keys.length; i++) {
  const freshKey = ('pro' + 'p_k') + i + '_tail' + (i >= 15 ? '_extra_padding_to_cross_sixty_four_bytes_threshold_123456789012345' : '');
  check(freshKey === keys[i], true, 'key-eq-' + i);
  check(map[freshKey], i * 3 + 1, 'key-lookup-' + i);
}

console.log('string-sub64-accumulator ok');
