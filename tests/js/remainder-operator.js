// The % operator: int32 fast path, exact fmod otherwise, BigInt and errors.
const out = [];
const show = (v) => Object.is(v, -0) ? "-0" : String(v);
const pairs = [[7, 3], [-7, 3], [7, -3], [-7, -3], [-4, 2], [4, -2], [0, 5], [-0, 5], [5, 0], [-2147483648, -1],
  [2147483647, 2], [-2147483648, 3], [2147483648, 3], [5.5, 2], [-5.5, 2], [1e300, 3], [3, 1e300], [Infinity, 2], [2, Infinity],
  [-2, -Infinity], [NaN, 2], [2, NaN], [0.3, 0.1], [1e-310, 3e-311], [-1e-310, 3e-311], [9007199254740993, 2], [2 ** 53, 3], [-1, 1], [4294967296, 7]];
function rem(a, b) { return a % b; }
function remLocal(n) { let s = 0; for (let i = 0; i < n; i++) s += i % 7; return s; }
function remMixed(n) { let s = 0; for (let i = -n; i < n; i++) s += (i * 1.5) % 4; return s; }
out.push(pairs.map(([a, b]) => show(a % b) + "/" + show(rem(a, b))).join(" "));
out.push(remLocal(100), remMixed(10), show(-6 % 3), show((-6) % (3)));
out.push(String(7n % 3n), String(-7n % 3n), (() => { try { return 7n % 3; } catch (e) { return e.constructor.name; } })());
out.push(show("7" % "4"), show({ valueOf() { return 9; } } % 4), show(null % 3), show(undefined % 3), show(true % 2));
print(out.join(" | "));
