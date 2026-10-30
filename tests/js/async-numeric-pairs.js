// Numeric locals proven before the async split can feed addition helpers
// that return an unboxed number with its box; the split must keep both.
async function breaks() {
  var out = "";
  outer: for (var i = 0; i < 4; i++) {
    for (var j = 0; j < 4; j++) {
      await j;
      if (j === 2) continue outer;
      if (i === 2) break outer;
      out += i + "" + j + " ";
    }
  }
  return out;
}
async function mixed() {
  var total = 0, text = "";
  for (var k = 0; k < 3; k++) {
    total = total + k + 0.5;
    text = text + (await k) + total;
  }
  return text + "|" + total;
}
Promise.all([breaks(), mixed()]).then(([a, b]) => {
  if (a !== "00 01 10 11 ") throw new Error("breaks " + a);
  if (b !== "00.51224.5|4.5") throw new Error("mixed " + b);
  print("async numeric pairs ok");
});
