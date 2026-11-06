function check(ok) { if (!ok) throw new Error('oxc loop control'); }
function nested() {
  var saved = [];
  outer: for (let i = 0; i < 4; i++) {
    let x = i;
    try {
      for (let j = 0; j < 3; j++) {
        let x = 100 + j;
        if (j === 0) { saved.push(() => x); continue; }
        if (i === 0) continue outer;
        if (i === 1) break outer;
      }
    } finally { saved.push(() => x); }
  }
  return saved.map(f => f()).join(',');
}
function whiles(n) {
  let x = 7;
  var saved = [];
  while (n > 0) {
    let x = n;
    n--;
    if (n === 2) continue;
    saved.push(() => x);
    if (n === 0) break;
  }
  saved.push(() => x);
  return saved.map(f => f()).join(',');
}
function dos() {
  var i = 0, out = [];
  do { i++; if (i < 3) continue; out.push(i); } while (i < 5);
  let x = 8;
  exit: { let x = 9; if (x === 9) break exit; throw new Error('label'); }
  check(x === 8);
  a: b: for (var j = 0; j < 3; j++) { if (j === 0) continue a; break b; }
  check(j === 1);
  for (var k = 0; k < 3; k++) { try { break; } finally { if (k < 2) continue; } }
  check(k === 2);
  return out.join(',');
}
function* suspended() {
  outer: for (let i = 0; i < 3; i++) {
    try {
      let x = i;
      yield () => x;
      if (i === 0) continue outer;
      break outer;
    } finally { yield i + 10; }
  }
  return 99;
}
for (var attempt = 0; attempt < 4; attempt++) {
  check(nested() === '100,0,100,1');
  check(whiles(4) === '4,2,1,7' && whiles(0) === '7');
  check(dos() === '3,4,5');
  var g = suspended();
  check(g.next().value() === 0 && g.next().value === 10);
  check(g.next().value() === 1 && g.next().value === 11);
  check(g.next().value === 99 && g.next().done);
}
print('oxc loop control ok');
