function eq(a, b) { if (a !== b) throw new Error(a + ' !== ' + b); }
function make(n) {
  var C = class {}, plain = function () { return n; }, generator = function* () { yield n; }, asyncFn = async function () { return n; };
  eq(C.name, 'C'); eq(plain.name, 'plain'); eq(generator.name, 'generator'); eq(asyncFn.name, 'asyncFn');
  return [plain, generator, asyncFn,
    function* named() { yield n + named.length; },
    async function namedAsync() { return n + namedAsync.length; },
    async function* namedAsyncGenerator() { yield n; }];
}
function consume(n) { eq(n, 3); }
function consumeResult(r) { eq(r.value, 3); eq(r.done, false); }
var last;
for (var i = 0; i < 4; i++) {
  var fs = make(3);
  eq(fs === last, false); eq(fs[0](), 3); eq(fs[1]().next().value, 3);
  fs[2]().then(consume); eq(fs[3]().next().value, 3); fs[4]().then(consume); fs[5]().next().then(consumeResult);
  eq(fs[3].name, 'named'); eq(fs[4].name, 'namedAsync'); eq(fs[5].name, 'namedAsyncGenerator');
  eq(fs[3].toString().indexOf('function* named'), 0);
  eq(fs[4].toString().indexOf('async function namedAsync'), 0);
  last = fs;
}
print('oxc creation islands ok');
