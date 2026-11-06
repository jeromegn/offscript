function eq(a, b) { if (a !== b) throw new Error(a + ' !== ' + b); }
function throws(f, type) { try { f(); } catch (e) { eq(e instanceof type, true); return; } throw new Error('expected throw'); }
function* arithmetic(a) { let x = a + (yield 'rhs'); x += yield 'compound'; return x * (yield 'mul'); }
function* receiver(obj) { return obj[yield 'key'](yield 'argument'); }
function* pattern(source) { let {[yield 'name']: a = yield 'default', ...rest} = source; return a + ':' + rest.b; }
function* arrayPattern(source) { let [a = yield 'default', ...rest] = source; return a + ':' + rest.join(','); }
function* looping(out) { for (let i = 0; i < 2; i++) { out.push(() => i); yield i; } return out[0]() + out[1](); }
function* delegate(source) { return 10 + (yield* source); }
function* innerDelegate() { yield 2; return 3; }
async function* asyncDelegate(source) { return (yield* source) + 1; }
function nested() { return function* (a) { return a + (yield 2); }; }
async function add(a, b) { let x = a + await b; x += await 3; return x; }
async function select(obj) { return obj[await 'm'](await 2); }
async function failDefault(a = fail()) { return a; }
function fail() { throw new Error('default'); }
function asyncArrow(a) { return async b => a + await b; }
async function* asyncGen(a) { let x = yield Promise.resolve(a); return await Promise.resolve(x + 1); }
for (var i = 0; i < 4; i++) {
  var g = arithmetic(2); eq(g.next().value, 'rhs'); eq(g.next(3).value, 'compound');
  eq(g.next(4).value, 'mul'); var r = g.next(2); eq(r.value, 18); eq(r.done, true);
  var obj = {n: 5, m(x) { return this.n + x; }};
  g = receiver(obj); eq(g.next().value, 'key'); eq(g.next('m').value, 'argument'); eq(g.next(2).value, 7);
  g = pattern({b: 6}); eq(g.next().value, 'name'); eq(g.next('a').value, 'default'); eq(g.next(4).value, '4:6');
  g = arrayPattern([undefined, 2, 3]); eq(g.next().value, 'default'); eq(g.next(4).value, '4:2,3');
  var out = []; g = looping(out); eq(g.next().value, 0); eq(g.next().value, 1); eq(g.next().value, 1);
  g = delegate(innerDelegate()); eq(g.next().value, 2); eq(g.next().value, 13);
  var closed = 0; var iterable = {[Symbol.iterator]() { return {next() { return {value: undefined, done: false}; }, return() { closed++; return {}; }}; }};
  g = arrayPattern(iterable); eq(g.next().value, 'default'); eq(g.return(9).value, 9); eq(closed, 1);
  g = nested()(3); eq(g.next().value, 2); eq(g.next(4).value, 7);
  g = arithmetic(1); g.next(); eq(g.return(9).value, 9); eq(g.next().done, true);
  g = arithmetic(1); g.next(); throws(() => g.throw(new Error('x')), Error);
}
async function main() {
  for (var i = 0; i < 4; i++) {
    eq(await add(2, Promise.resolve(4)), 9);
    eq(await select({n: 5, m(x) { return this.n + x; }}), 7);
    var rejected = false; try { await failDefault(); } catch (e) { rejected = true; eq(e.message, 'default'); } eq(rejected, true);
    eq(await asyncArrow(3)(Promise.resolve(4)), 7);
    var g = asyncGen(2); var r = await g.next(); eq(r.value, 2); eq(r.done, false);
    r = await g.next(5); eq(r.value, 6); eq(r.done, true);
    g = asyncDelegate(asyncGen(2)); r = await g.next(); eq(r.value, 2); r = await g.next(5); eq(r.value, 7); eq(r.done, true);
  }
  print('oxc native suspension ok');
}
main();
