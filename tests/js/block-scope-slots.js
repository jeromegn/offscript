function same(actual, expected, label) {
  if (!Object.is(actual, expected)) throw new Error(label + ': ' + actual + ' != ' + expected);
}
function captures() {
  let bodies = [], heads = [], mixed = [], unrelated = [], ofHeads = [], inHeads = [];
  for (let i = 0; i < 4; i++) {
    let body = i * 2;
    bodies.push(function() { return body; });
    heads.push(function() { return i; });
    { let captured = i, plain = i + 10;
      mixed.push(function() { return captured; });
      same(plain, i + 10, 'mixed uncaptured binding');
    }
    { let temporary = i + 3;
      unrelated.push(function() { return bodies.length; });
      same(temporary, i + 3, 'slot block with unrelated closure');
    }
  }
  same(bodies.map(function(f) { return f(); }).join(','), '0,2,4,6', 'body closures');
  same(heads.map(function(f) { return f(); }).join(','), '0,1,2,3', 'head closures');
  same(mixed.map(function(f) { return f(); }).join(','), '0,1,2,3', 'mixed closures');
  same(unrelated[0](), 4, 'closure skips slot environments');
  for (let value of [3, 6, 9]) ofHeads.push(function() { return value; });
  for (let key in {a: 1, b: 2}) inHeads.push(function() { return key; });
  same(ofHeads.map(function(f) { return f(); }).join(','), '3,6,9', 'for of head closures');
  same(inHeads.map(function(f) { return f(); }).join(','), 'a,b', 'for in head closures');
}
function tdz() {
  let errors = 0;
  let value = 99, head = 0, item = [1], key = {a: 1}, b = 99;
  for (let turn = 0; turn < 3; turn++) {
    try { { same(value, 99, 'unreachable'); let value = turn; } }
    catch (e) { same(e instanceof ReferenceError, true, 'plain block TDZ'); errors++; }
    try { { value = turn; let value; } }
    catch (e) { same(e instanceof ReferenceError, true, 'write TDZ'); errors++; }
    try { { typeof value; let value; } }
    catch (e) { same(e instanceof ReferenceError, true, 'typeof TDZ'); errors++; }
    try { for (let head = head; false;) {} }
    catch (e) { same(e instanceof ReferenceError, true, 'for head TDZ'); errors++; }
    try { for (let item of item) {} }
    catch (e) { same(e instanceof ReferenceError, true, 'for of head TDZ'); errors++; }
    try { for (let key in key) {} }
    catch (e) { same(e instanceof ReferenceError, true, 'for in head TDZ'); errors++; }
    try { switch (1) { case 0: let value = 8; break; case 1: value; } }
    catch (e) { same(e instanceof ReferenceError, true, 'switch skips declaration'); errors++; }
    try { try { throw []; } catch ([a = b, b = 2]) {} }
    catch (e) { same(e instanceof ReferenceError, true, 'catch pattern TDZ'); errors++; }
  }
  same(errors, 24, 'TDZ count');
  same(value, 99, 'TDZ write does not reach outer binding');
  let iterations = 0, bodyTdz = 0;
  while (iterations++ < 3) {
    try { repeated; } catch (e) { same(e instanceof ReferenceError, true, 'loop body TDZ'); bodyTdz++; }
    let repeated = iterations;
    same(repeated, iterations, 'loop body initialized');
  }
  same(bodyTdz, 3, 'each body entry resets TDZ');
  let stale = 0, staleErrors = 0;
  for (let turn = 0; turn < 3; turn++) {
    try {
      if (turn) stale += value;
      let value = {payload: turn};
      if (!turn) throw 0;
    } catch (e) { if (turn) { same(e instanceof ReferenceError, true, 'fresh TDZ after throw'); staleErrors++; } }
  }
  same(staleErrors, 2, 'both entries after throw start uninitialized');
  let effects = 0;
  { const fixed = 3; try { fixed = ++effects; } catch (e) { same(e instanceof TypeError, true, 'const assignment'); } }
  same(effects, 1, 'RHS before const error');
  { let plain; same(plain, undefined, 'let without initializer'); plain = 9; same(plain, 9, 'mutable slot'); }
}
function control() {
  let total = 0;
  outer: for (let i = 0; i < 8; i++) {
    { let a = i + 1;
      { const b = a * 2;
        if (i === 1) continue outer;
        if (i === 5) break outer;
        total += b;
      }
    }
  }
  same(total, 26, 'labelled control');
  let catchSum = 0, saved = [];
  for (let i = 0; i < 4; i++) {
    try { throw i; } catch (e) { catchSum += e; var e = 7; catchSum += e; }
    try { throw i + 10; } catch (e) { saved.push(function() { return e; }); }
  }
  same(catchSum, 34, 'uncaptured catch and var alias');
  same(saved.map(function(f) { return f(); }).join(','), '10,11,12,13', 'captured catch');
  let iterationSum = 0;
  for (let value of [2, 4, 6]) { const copy = value + 1; iterationSum += copy; }
  for (let key in {a: 1, b: 2}) { let width = key.length; iterationSum += width; }
  same(iterationSum, 17, 'uncaptured iteration heads and bodies');
  let switchSum = 0;
  for (let i = 0; i < 3; i++) {
    switch (i) { case 0: let first = 4; switchSum += first; case 1: let second = 7; switchSum += second; break; default: switchSum++; }
  }
  same(switchSum, 19, 'switch fallthrough and direct case entry');
  let cleanup = '';
  for (let i = 0; i < 3; i++) {
    try { { let inner = i; if (i === 1) continue; cleanup += inner; } }
    finally { { const tail = i + 4; cleanup += tail; } }
  }
  same(cleanup, '04526', 'finally and continue');
}

function classes() {
  let total = 0, saved = [];
  for (let i = 0; i < 3; i++) {
    class Plain { value = 4; static value = 5;
      static { { let extra = 5; this.extra = extra; } }
      read() { return this.value; } }
    total += new Plain().read() + Plain.value;
    same(Plain.extra, 5, 'class static block lexical');
    class Captured { value = i; read() { return i; } }
    saved.push(new Captured());
    { let shadow = 7; { const shadow = 11; total += shadow; } total += shadow; }
  }
  same(total, 81, 'class and nested shadowing');
  same(saved.map(function(x) { return x.value + x.read(); }).join(','), '0,2,4', 'field initializer capture');
}
function deep() {
  let total = 0;
  for (let i = 0; i < 100; i++) {
    { let a = i; { let b = a + 1; { const c = b + 1; { let d = c + 1;
    { const e = d + 1; { let f = e + 1; { let g = f + 1; { const h = g + 1;
    { let j = h + 1; { const k = j + 1; total += k; } } } } } } } } } }
  }
  same(total, 5850, 'deep block nest');
}
function* suspendedGenerator() {
  for (let i = 0; i < 3; i++) { let value = i + 4; yield value; value++; yield value; }
  { yield 1; try { typeof late; } catch (e) { same(e instanceof ReferenceError, true, 'generator TDZ'); } let late = 9; yield late; }
}
async function suspendedAsync() {
  let total = 0;
  for (let i = 0; i < 3; i++) { let value = i + 4; await 0; total += value; value++; await 0; total += value; }
  { await 0; try { typeof late; } catch (e) { same(e instanceof ReferenceError, true, 'async TDZ'); } let late = 9; total += late; }
  return total;
}
function recursiveSlots(depth) {
  { let held = depth + 3;
    const nested = depth ? recursiveSlots(depth - 1) : 0;
    return held + nested;
  }
}


for (let repeat = 0; repeat < 40; repeat++) { captures(); tdz(); control(); classes(); deep(); }
same(recursiveSlots(20), 273, 'live slot frames across recursive promotion');
same(Array.from(suspendedGenerator()).join(','), '4,5,5,6,6,7,1,9', 'generator suspension');
var oldSlotGenerator = suspendedGenerator();
same(oldSlotGenerator.next().value, 4, 'old generator before promotion');
for (var warmSlotGenerator = 0; warmSlotGenerator < 4; warmSlotGenerator++) suspendedGenerator().next();
same(oldSlotGenerator.next().value, 5, 'old slot window after future generator calls');
// Whole-module execution has no dynamic compiler. Linked CLI/corpus runs
// execute this source, including direct eval inside blocks and suspension.
var dynamicWork = Promise.resolve(17);
var blockIndirectEval = globalThis.eval;
if (typeof blockIndirectEval === 'function') {
  dynamicWork = blockIndirectEval(`
function dynamicSame(actual, expected, label) {
  if (!Object.is(actual, expected)) throw new Error(label + ': ' + actual + ' != ' + expected);
}
function dynamic() {
  let closures = [];
  for (let i = 0; i < 3; i++) {
    let x = i + 1;
    dynamicSame(eval('x'), x, 'direct eval lexical read');
    eval('x += 2');
    closures.push(eval('(function() { return x; })'));
  }
  dynamicSame(closures.map(function(f) { return f(); }).join(','), '3,4,5', 'eval closures');
  let result = 0;
  { let x = 2; with ({x: 8}) { let y = x + 1; result = y; } dynamicSame(x, 2, 'outer after with'); }
  dynamicSame(result, 9, 'with lookup');
}
function* dynamicGenerator() { { let x = 7; yield eval('x'); with ({x: 10}) { yield x; } } }
async function dynamicAsync() { let total = 0; { let x = 7; await 0; total += eval('x'); with ({x: 10}) { await 0; total += x; } } return total; }
dynamic();
dynamicSame(Array.from(dynamicGenerator()).join(','), '7,10', 'dynamic generator suspension');
dynamicAsync();
`);
}
function withOnly() {
  let result = 0;
  { let x = 2; with ({x: 8}) { let y = x + 1; result = y; } same(x, 2, 'outer after with'); }
  same(result, 9, 'with lookup');
}
withOnly();
console.log('block scope slots sync ok');
var slotAsyncTrials = [];
for (var warmSlotAsync = 0; warmSlotAsync < 4; warmSlotAsync++) slotAsyncTrials.push(suspendedAsync());
Promise.all(slotAsyncTrials).then(function(totals) {
  same(totals.join(','), '42,42,42,42', 'async slot windows across future calls');
  return dynamicWork.then(function(value) { same(value, 17, 'dynamic async suspension'); console.log('block scope slots async ok'); });
});
