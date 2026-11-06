// Computed keys run in the generator; promotion compiles only the method body.
function* classes() {
  var C = class {
    [yield 'method'](n) { return n + 1; }
    get [yield 'get']() { return 17; }
    set [yield 'set'](v) { this.saved = v; }
    static [yield 'static'](n) { return n * 2; }
  };
  return C;
}
var keys = classes();
keys.next(); keys.next('m'); keys.next('value'); keys.next('value');
var C = keys.next('twice').value;
var c = new C();
for (var i = 0; i < 5; i++) {
  if (c.m(i) !== i + 1 || C.twice(i) !== i * 2 || c.value !== 17) throw new Error('computed method');
  c.value = i;
  if (c.saved !== i) throw new Error('computed setter');
}
if (c.m.name !== 'm' || c.m.toString().indexOf("[yield 'method']") !== 0) throw new Error('method reflection');
// An ordinary method key can use await as an identifier. Header trivia must
// not make a comment's parenthesis look like the parameter list.
var await = 'a';
class Plain {
  [await]() { return 23; }
  get /* ( */ ['b']() { return 29; }
  ['😀']() { return 31; }
}
var p = new Plain();
for (var j = 0; j < 5; j++) {
  if (p.a() !== 23 || p.b !== 29 || p['😀']() !== 31) throw new Error('ordinary computed key');
}
print('computed suspension ok');
