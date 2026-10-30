// A yield* (lowered with a loop) can appear where other operands are already
// on the stack: initializers, arguments and array elements.
function check(value, label) { if (!value) throw new Error(label); }
function* inner(value) { var sent = yield value; return 'r' + sent; }

function* sync() {
  var first = yield* inner(1);
  var list = [first, yield* inner(2), 'tail'];
  return String(list.concat([yield* inner(3)]));
}
var it = sync(), seen = [];
for (var step = it.next(), n = 0; !step.done; step = it.next('s' + n++)) seen.push(step.value);
check(seen.join() === '1,2,3', 'sync yielded values');
check(step.value === 'rs0,rs1,tail,rs2', 'sync results ' + step.value);

// Operands of exact shape survive a suspension: parameters such as `this`,
// spread builders and values computed before a try.
function* operands() {
  var spread = [...yield 'first'];
  return this.prefix + (yield spread.length) + spread.join('');
}
it = operands.call({prefix: 'p'});
it.next();
check(it.next(['x', 'y']).value === 2, 'spread suspension');
check(it.next('-').value === 'p-xy', 'receiver operand');

// Operands beneath a conditional that suspends or contains a block.
function* conditional(flag) {
  var joined = ['a', flag ? yield 'asked' : 'skipped', 'z'].join('');
  for (const { named = function inner() {} } of [{}]) joined += named.name;
  return joined;
}
it = conditional(true);
check(it.next().value === 'asked', 'conditional suspension');
check(it.next('-').value === 'a-zinner', 'conditional operands');
check(conditional(false).next().value === 'askippedzinner', 'conditional without suspension');

async function* asyncInner(value) { var sent = yield value; return 'a' + sent; }
async function* outer() {
  var first = yield* asyncInner(1);
  return [first, yield* asyncInner(2), yield* [3]].join();
}
var log = [];
var a = outer();
a.next().then(function (r) { log.push(r.value); return a.next('x'); })
  .then(function (r) { log.push(r.value); return a.next('y'); })
  .then(function (r) { log.push(r.value); return a.next('z'); })
  .then(function (r) {
    log.push(r.value + ' ' + r.done);
    check(log.join('|') === '1|2|3|ax,ay, true', 'async results ' + log.join('|'));
    console.log('generator block operands ok');
  });
