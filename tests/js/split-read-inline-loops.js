// Split named reads (`o.x` feeding arithmetic) in the loops of a large unit
// function take the own hit inline (src/lookups.rs, `inline_loop_list`): a
// Number in a compact own data slot whose shape the site recorded. Every
// other value or receiver takes the call: strings, objects with valueOf,
// accessors, dictionaries, inherited properties, proxies, BigInts and null.
function eq(a, b, m) { if (!Object.is(a, b)) throw new Error(m + ': ' + a + ' !== ' + b); }

function big(list, filler) {
  let s = 0;
  if (filler) {
    let a = filler.a, b = filler.b, c = filler.c, d = filler.d, e = filler.e;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 2; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 3; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 4; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 5; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 6; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 7; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 8; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 9; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 10; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 11; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 12; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 13; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 14; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 15; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 16; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 17; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 18; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 19; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 20; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 21; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 22; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 23; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 24; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 25; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    filler.out = a + b + c + d + e;
    return 1;
  }
  for (let i = 0; i < list.length; i++) {
    const item = list[i];
    const v = item.x - 0.5;
    s += v * 2;
  }
  return s;
}

function Point(x) { this.x = x; }
var plain = [];
for (var i = 0; i < 40; i++) plain.push({ x: i % 3 });
for (var r = 0; r < 20; r++) eq(big(plain), 39 * 2 - 40, 'plain ' + r);
eq(big(null, { a: 1, b: 2, c: 3, d: 4, e: 5 }) > 0, true, 'filler runs');

// A recorded slot whose value changes, to a Number and to other types.
plain[5].x = 50; eq(big(plain), (39 - 2 + 50) * 2 - 40, 'write seen');
plain[5].x = '7'; eq(big(plain), (39 - 2 + 7) * 2 - 40, 'string slot');
plain[5].x = undefined; eq(big(plain), NaN, 'undefined slot');
plain[5].x = { valueOf: function () { return 4; } }; eq(big(plain), (39 - 2 + 4) * 2 - 40, 'valueOf slot');
plain[5].x = true; eq(big(plain), (39 - 2 + 1) * 2 - 40, 'boolean slot');
plain[5].x = 2;

var dict = { x: 7 }; for (var k = 0; k < 64; k++) dict['k' + k] = k; delete dict.k0;
var acc = {}; var gets = 0;
Object.defineProperty(acc, 'x', { get: function () { gets++; return 9; }, enumerable: true });
var proto = { x: 11 }; var child = Object.create(proto);
var other = { y: 1, x: 13 };
var mixed = [{ x: 1 }, dict, acc, child, other, new Point(3), { x: -0 }, { x: 0.5 }];
var want = (1 + 7 + 9 + 11 + 13 + 3 + 0 + 0.5) * 2 - 8;
for (var r = 0; r < 20; r++) eq(big(mixed), want, 'mixed ' + r);
eq(gets, 20, 'getter per read');
eq(big(['ab']), NaN, 'string receiver');

var turn = [{ x: 4 }, { x: 4 }];
for (var r = 0; r < 20; r++) eq(big(turn), 14, 'turn ' + r);
Object.defineProperty(turn[1], 'x', { get: function () { return 6; } });
eq(big(turn), 18, 'accessor after record');
delete turn[0].x; eq(big(turn), NaN, 'deleted own');
proto.x = 12; eq(big([child]), 23, 'inherited write');

if (typeof Proxy === 'function') {
  var p = new Proxy({}, { get: function (t, key) { return key === 'x' ? 21 : undefined; } });
  eq(big([{ x: 1 }, p]), 1 + 41, 'proxy');
}
var threw = null;
try { big([{ x: 1n }]); } catch (e) { threw = e; }
eq(threw instanceof TypeError, true, 'BigInt mixes throw');
threw = null;
try { big([{ x: 1 }, null]); } catch (e) { threw = e; }
eq(threw instanceof TypeError, true, 'null receiver throws');
print('split read inline loops ok');
