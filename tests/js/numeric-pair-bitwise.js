// Bitwise operators reading arithmetic pair locals (Numbers, Strings, BigInts) without boxing them.
function mixed(v) {
  var s = 0;
  for (var k = 0; k < 2; k++) s = s + v;
  return [s >> 1, s | 0, s & 3, 7 ^ s, s << 2, s >>> 1, 1 << s, 100 >> s].join();
}
var out = [mixed(5), mixed("3"), mixed(2.5), mixed(-7.75), mixed(""), mixed(1e10)];
try { out.push(mixed(4n)); } catch (e) { out.push(e.constructor.name); }
function shifts(v) { var s = 1; s = s * v; var t = s - 1; return (s >> 1) + (t & 255) + (s << 3); }
out.push(shifts(3), shifts(0.5), shifts(-2));
try { out.push(shifts(3n)); } catch (e) { out.push(e.constructor.name); }
print(out.join(" | "));
