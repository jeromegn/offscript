// Locals assigned only Numbers and arithmetic results keep an unboxed pair.
const out = [];
function half(i) { return i / 2; }
function sumCalls(n) { var total = 0; for (var i = 0; i < n; i++) total += half(i); return total; }
out.push(sumCalls(10), sumCalls(0));
function label(i) { return i < 3 ? i : "x" + i; }
function mixed(n) { var total = 0; for (var i = 0; i < n; i++) total += label(i); return total; }
out.push(mixed(6), typeof mixed(6), mixed(3));
function big(n) { var total = 0n; for (var i = 0; i < n; i++) total = total + BigInt(i); return total; }
out.push(String(big(5)), typeof big(5));
function negativeZero() { var t = -0; var u = t * one(); return [Object.is(u, -0), 1 / u]; }
function one() { return 1; }
out.push(negativeZero().join());
function nan() { var t = 0; t += undefinedValue(); return t; }
function undefinedValue() { return undefined; }
out.push(nan());
function compare(n) { var acc = 0; var hits = 0; for (var i = 0; i < n; i++) { acc += half(i); if (acc > 3) hits++; } return [acc, hits].join(); }
out.push(compare(6));
function chained(a, b) { var x = a + b; var y = x * b; var z = y - a; return [x, y, z].join(); }
out.push(chained(2, 3), chained("2", 3), chained(2n, 3n));
function tee(n) { var t = 0; var copies = []; for (var i = 0; i < n; i++) copies.push(t += half(i)); return copies.join(); }
out.push(tee(4));
function strings(n) { var s = ""; for (var i = 0; i < n; i++) s = s + label(i); return s; }
out.push(strings(5));
function objects(n) { var t = 0; for (var i = 0; i < n; i++) t = t + { valueOf() { return i; } }; return t; }
out.push(objects(4));
function swap(n) { var a = 0, b = 1; for (var i = 0; i < n; i++) { var c = a + b * one(); a = b; b = c; } return b; }
out.push(swap(10));
function conditional(n) { var t = 0; for (var i = 0; i < n; i++) { t = i % 2 ? t + half(i) : t - one(); } return t; }
out.push(conditional(7));
print(out.join(" | "));
