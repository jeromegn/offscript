// app-number: the arithmetic and formatting page code performs: statistics and
// physics-style float loops, integer algorithms and bit tricks, Math library
// calls, BigInt (factorials, Fibonacci, modular exponentiation, 64-bit hash),
// number <-> string conversions in several radixes and precisions, and
// calendar arithmetic with UTC Date methods on fixed timestamps.
// Transcendental results are folded in with toFixed so ulp-level differences
// between math libraries cannot change the digest.
var __bench = (function () {
  function makeRng(seed) {
    var s = seed >>> 0;
    return function () { s = (Math.imul(s, 1664525) + 1013904223) >>> 0; return s / 4294967296; };
  }
  function mix(h, x) { return Math.imul(h ^ (x | 0), 16777619) >>> 0; }

  function gcd(a, b) { while (b) { var t = a % b; a = b; b = t; } return a; }
  function mulmod(a, b, m) { // exact for m < 2^31 using 16-bit splitting
    var hi = Math.floor(b / 65536), lo = b % 65536;
    return ((a * hi % m) * 65536 + a * lo) % m;
  }
  function powmod(b, e, m) { var r = 1; b %= m; while (e > 0) { if (e & 1) r = mulmod(r, b, m); b = mulmod(b, b, m); e >>>= 1; } return r; }
  function popcount(x) { x = x - ((x >>> 1) & 0x55555555); x = (x & 0x33333333) + ((x >>> 2) & 0x33333333); return Math.imul((x + (x >>> 4)) & 0x0f0f0f0f, 0x01010101) >>> 24; }
  function reverseBits(x) { x = ((x >>> 1) & 0x55555555) | ((x & 0x55555555) << 1); x = ((x >>> 2) & 0x33333333) | ((x & 0x33333333) << 2); x = ((x >>> 4) & 0x0f0f0f0f) | ((x & 0x0f0f0f0f) << 4); x = ((x >>> 8) & 0x00ff00ff) | ((x & 0x00ff00ff) << 8); return ((x >>> 16) | (x << 16)) >>> 0; }

  function floatLoops() {
    var n = 20000, i, sum = 0, mean = 0, m2 = 0, rng = makeRng(5), xs = new Array(n);
    for (i = 0; i < n; i++) xs[i] = rng() * 200 - 100;
    for (i = 0; i < n; i++) { var d = xs[i] - mean; mean += d / (i + 1); m2 += d * (xs[i] - mean); sum += xs[i]; }
    var windowSum = 0, ma = 0;
    for (i = 0; i < n; i++) { windowSum += xs[i]; if (i >= 50) windowSum -= xs[i - 50]; if (i >= 49) ma += windowSum / 50; }
    var integral = 0, h = 1 / 4000;
    for (i = 0; i < 4000; i++) { var x0 = i * h, x1 = x0 + h; integral += (x0 * x0 * x0 - 2 * x0 + 1 + x1 * x1 * x1 - 2 * x1 + 1) * h / 2; }
    var root = 0;
    for (i = 1; i <= 400; i++) { var g = i / 2; for (var k = 0; k < 12; k++) g = 0.5 * (g + i / g); root += g; }
    var px = [], vx = [], py = [], vy = [];
    for (i = 0; i < 200; i++) { px.push(i); vx.push(1 + i % 3); py.push(100); vy.push(0); }
    for (var step = 0; step < 100; step++) for (i = 0; i < 200; i++) { vy[i] -= 9.5 * 0.01; px[i] += vx[i] * 0.01; py[i] += vy[i] * 0.01; if (py[i] < 0) { py[i] = -py[i]; vy[i] = -vy[i] * 0.8; } }
    var energy = 0; for (i = 0; i < 200; i++) energy += 0.5 * (vx[i] * vx[i] + vy[i] * vy[i]) + 9.5 * py[i];
    return [mean.toFixed(9), (m2 / (n - 1)).toFixed(6), sum.toFixed(6), ma.toFixed(6), integral.toFixed(9), root.toFixed(9), energy.toFixed(6)].join(',');
  }

  function mathCalls() {
    var s1 = 0, s2 = 0, s3 = 0, s4 = 0, i;
    for (i = 1; i <= 6000; i++) {
      var x = i / 100;
      s1 += Math.sin(x) * Math.cos(x / 3) + Math.atan2(x, 7);
      s2 += Math.log(x) + Math.exp(-x / 50) + Math.sqrt(x) + Math.hypot(x, 3);
      s3 += Math.floor(x * 1.37) + Math.ceil(x / 3) + Math.round(x * 0.51) + Math.trunc(-x / 7) + Math.sign(Math.sin(i)) + Math.abs(-x) % 5;
      s4 += Math.max(i % 7, i % 11, 3) - Math.min(i % 5, i % 13) + Math.clz32(i) + Math.fround(x / 3) + Math.pow(2, i % 20) + Math.log2(i % 64 + 1);
    }
    return [s1.toFixed(5), s2.toFixed(5), s3, s4.toFixed(5)].join(',');
  }

  function integerLoops() {
    var n = 120000, sieve = new Uint8Array(n + 1), primes = 0, i, j;
    for (i = 2; i <= n; i++) {
      if (sieve[i] === 0) { primes++; for (j = i * i; j <= n; j += i) sieve[j] = 1; }
    }
    var gsum = 0, lcm = 1;
    for (i = 1; i <= 3000; i++) { gsum += gcd(i * 7919 % 10007 + 1, i * 104729 % 9973 + 1); if (i <= 20) lcm = lcm / gcd(lcm, i) * i; }
    var best = 0, bestN = 0;
    for (i = 1; i < 6000; i++) { var c = i, steps = 0; while (c !== 1) { c = c % 2 === 0 ? c / 2 : 3 * c + 1; steps++; } if (steps > best) { best = steps; bestN = i; } }
    var pc = 0, rb = 0, x = 123456789;
    for (i = 0; i < 20000; i++) { x ^= x << 13; x ^= x >>> 17; x ^= x << 5; pc += popcount(x >>> 0); rb = mix(rb, reverseBits(x)); }
    var mp = 0;
    for (i = 1; i <= 300; i++) mp = (mp + powmod(i + 1, 65537, 2147483629)) % 2147483629;
    var digits = 0;
    for (i = 1; i <= 20000; i++) { var v = i * i; while (v > 0) { digits += v % 10; v = Math.floor(v / 10); } }
    return [primes, gsum, lcm, bestN, best, pc, rb, mp, digits, (-7 >> 1), (-7 >>> 28), (5 / 2) | 0, -5 % 3, 2 ** 31 | 0, 2 ** 32 >>> 0].join(',');
  }

  function bigIntWork() {
    var f = 1n, i;
    for (i = 2n; i <= 150n; i++) f *= i;
    var a = 0n, b = 1n;
    for (i = 0; i < 1200; i++) { var t = a + b; a = b; b = t; }
    function modpow(base, exp, mod) { var r = 1n; base %= mod; while (exp > 0n) { if (exp & 1n) r = r * base % mod; base = base * base % mod; exp >>= 1n; } return r; }
    var p = (1n << 127n) - 1n, q = (1n << 89n) - 1n, nmod = p * q, e = 65537n;
    var msg = 0n;
    for (i = 0; i < 12; i++) msg = msg * 1000003n + BigInt(i * 7919 + 17);
    msg %= nmod;
    var enc = modpow(msg, e, nmod), fermat = modpow(3n, p - 1n, p);
    var h = 0xcbf29ce484222325n;
    for (i = 0; i < 400; i++) { h ^= BigInt(i * 31 % 256); h = BigInt.asUintN(64, h * 0x100000001b3n); }
    var big = BigInt('123456789012345678901234567890') * BigInt('987654321098765432109876543210');
    var q2 = big / 97531n, r2 = big % 97531n, neg = -big / 1000n;
    var s = 0n;
    for (i = 0; i < 300; i++) s += BigInt(i) ** 5n - BigInt.asIntN(8, BigInt(i));
    return [f.toString().length, f.toString(16).slice(0, 12), b.toString().slice(0, 20), b.toString().length, enc.toString(16), fermat, h.toString(16), big.toString(), q2 % 1000000n, r2, neg, s, typeof 1n, 7n / 2n, -7n / 2n, 2n ** 64n].join(',');
  }

  function formatting() {
    var rng = makeRng(77), acc = 0, i, parts = [];
    for (i = 0; i < 1500; i++) {
      var n = Math.floor(rng() * 4294967296), f = rng() * 1000 - 300;
      var h = n.toString(16), b = (n % 4096).toString(2), o = n.toString(8), b36 = n.toString(36);
      acc += parseInt(h, 16) === n ? 1 : 0;
      acc += parseInt(b, 2) === n % 4096 ? 1 : 0;
      acc += parseInt(b36, 36) === n ? 1 : 0;
      acc += parseInt(o, 8) === n ? 1 : 0;
      var fx = f.toFixed(i % 8), pr = f.toPrecision(1 + i % 12), ex = f.toExponential(i % 6);
      acc += parseFloat(fx) === Number(fx) ? 1 : 0;
      acc += String(f).length + pr.length + ex.length + parseFloat(pr + 'abc') * 0;
      if (i % 100 === 0) parts.push(h + '/' + b36 + '/' + fx + '/' + pr + '/' + ex + '/' + String(f / 7));
    }
    var misc = [0.1 + 0.2, 1e21, 1e-7, 123456789.123456789, -0, 5e-324, 1 / 3, 255..toString(16), (0.5).toString(2), (-255).toString(36), parseInt('  42px'), parseInt('0x1f'), parseFloat('3.14.15'), Number(''), Number('0b101'), Number('1_0'), +'1e3', (25).toString(2).padStart(8, '0'), Number.MAX_SAFE_INTEGER + 2, (1234.5678).toFixed(2), (1.005).toFixed(2), (-1.5).toFixed(0), (2.5).toFixed(0)];
    return [acc, parts.join(';'), misc.map(String).join(' ')].join('|');
  }

  var DAY = 86400000;
  function dates() {
    var base = Date.UTC(2020, 0, 31, 12, 30, 15), acc = 0, i, out = [];
    function addMonths(ts, m) { var d = new Date(ts), day = d.getUTCDate(); d.setUTCDate(1); d.setUTCMonth(d.getUTCMonth() + m); var last = new Date(Date.UTC(d.getUTCFullYear(), d.getUTCMonth() + 1, 0)).getUTCDate(); d.setUTCDate(Math.min(day, last)); return d.getTime(); }
    function isoWeek(ts) { var d = new Date(ts); var dayNum = (d.getUTCDay() + 6) % 7; d.setUTCDate(d.getUTCDate() - dayNum + 3); var firstThu = Date.UTC(d.getUTCFullYear(), 0, 4); return 1 + Math.round(((d.getTime() - firstThu) / DAY - 3 + ((new Date(firstThu).getUTCDay() + 6) % 7)) / 7); }
    for (i = 0; i < 1500; i++) {
      var ts = addMonths(base, i % 60) + i * 3600000 * 7;
      var d = new Date(ts);
      acc += d.getUTCFullYear() * 372 + d.getUTCMonth() * 31 + d.getUTCDate() + d.getUTCDay() + d.getUTCHours() + isoWeek(ts);
      if (i % 150 === 0) out.push(d.toISOString() + '/' + d.toUTCString() + '/' + d.toJSON());
    }
    var business = 0;
    for (i = 0; i < 2000; i++) { var wd = new Date(base + i * DAY).getUTCDay(); if (wd !== 0 && wd !== 6) business++; }
    var parsed = 0;
    for (i = 0; i < 300; i++) { var iso = new Date(base + i * 1234567891).toISOString(); parsed += Date.parse(iso) === base + i * 1234567891 ? 1 : 0; }
    var leap = 0;
    for (var y = 1900; y <= 2400; y++) if (new Date(Date.UTC(y, 1, 29)).getUTCMonth() === 1) leap++;
    var span = (Date.UTC(2038, 0, 19, 3, 14, 7) - Date.UTC(1970, 0, 1)) / 1000;
    return [acc, business, parsed, leap, span, new Date(NaN).getTime(), isNaN(Date.parse('nonsense')), out.join(';')].join('|');
  }

  return {
    run: function () {
      return { f: floatLoops(), m: mathCalls(), i: integerLoops(), b: bigIntWork(), n: formatting(), d: dates() };
    },
    check: function (o) { return [o.f, o.m, o.i, o.b, o.n, o.d].join('||'); }
  };
})();
