function eq(a, b) { if (a !== b) throw new Error(a + ' !== ' + b); }
function throws(f, type) { try { f(); } catch (e) { eq(e instanceof type, true); return; } throw new Error('expected throw'); }
function defaults(a = 3, b = a + 2, ...rest) { return a + ':' + b + ':' + rest.join(','); }
function parameterClosure(a = 3, get = () => a) { var a = 8; return get; }
function bodyHidden(get = () => hidden) { var hidden = 7; return get; }
function later(a = b, b = 2) { return a; }
function itself(a = a) { return a; }
function unmapped(a = 1) { arguments[0] = 9; return a + ':' + arguments[0]; }
function restOnly(a, ...rest) { var a; a++; return a + ':' + rest.join(','); }
function object({a: x = 4, nested: {y}, ...rest}) { return x + ':' + y + ':' + rest.z; }
function computed(source, key) { let {[key()]: x, ...rest} = source; return x + ':' + rest.b; }
function arrays([a = 1, , {x}, ...rest]) { return a + ':' + x + ':' + rest.join(','); }
function blocks(source) { let {a} = source; { const {b = a + 1} = source; return () => b; } }
function loop(source, out) { for (let {a} = source; a < 3; a++) out.push(() => a); }
function varHoist(source) { var before = typeof a; var {a = 7} = source; return before + ':' + a; }
function varConditional(source) { if (source) { var {a = 7} = source; } return a; }
function emptyObject(value) { const {} = value; return 1; }
function one([x]) { return x; }
function abrupt([x = fail()]) { return x; }
function fail() { throw new Error('fail'); }
function inferred(a = function () {}, {b = () => 1}) { return a.name + ':' + b.name; }
function surrogate(source) { const {'\ud800': a, '\\ud800': b, ...rest} = source; return a + ':' + b + ':' + rest.c; }
function numeric(source) { const {1e21: x, 1e400: y, ...rest} = source; return x + ':' + y + ':' + rest.z; }
var hidden = 21;
for (var i = 0; i < 4; i++) {
  eq(numeric({'1e+21': 4, Infinity: 5, z: 6}), '4:5:6');
  eq(defaults(), '3:5:'); eq(defaults(2, undefined, 6, 7), '2:4:6,7');
  eq(parameterClosure()(), 3); eq(bodyHidden()(), 21);
  throws(() => later(), ReferenceError); throws(() => itself(), ReferenceError);
  eq(unmapped(5), '5:9'); eq(restOnly(2, 3, 4), '3:3,4');
  eq(object({nested: {y: 2}, z: 6}), '4:2:6');
  var events = ''; var source = {get a() { events += 'a'; return 4; }, get b() { events += 'b'; return 5; }};
  eq(computed(source, () => (events += 'k', 'a')), '4:5'); eq(events, 'kab');
  eq(arrays([undefined, 2, {x: 3}, 4, 5]), '1:3:4,5');
  eq(blocks({a: 4})(), 5); var out = []; loop({a: 0}, out); eq(out.map(f => f()).join(','), '0,1,2');
  eq(varHoist({}), 'undefined:7'); eq(varConditional(null), undefined); eq(varConditional({}), 7);
  throws(() => emptyObject(null), TypeError); throws(() => emptyObject(undefined), TypeError);
  eq(emptyObject(3), 1); eq(inferred(undefined, {}), 'a:b');
  eq(surrogate({'\ud800': 1, '\\ud800': 2, c: 3}), '1:2:3');
  var closed = 0;
  var iterable = {[Symbol.iterator]() { return {next() { return {value: 9, done: false}; }, return() { closed++; return {}; }}; }};
  eq(one(iterable), 9); eq(closed, 1);
  iterable = {[Symbol.iterator]() { return {next() { return {value: undefined, done: false}; }, return() { closed++; return {}; }}; }};
  throws(() => abrupt(iterable), Error); eq(closed, 2);
}
print('oxc native patterns ok');
