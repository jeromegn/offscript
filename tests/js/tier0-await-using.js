function same(actual, expected, message) {
  if (actual !== expected) throw Error(message + ': ' + actual + ' !== ' + expected);
}
var log = [];
function resource(name, error) {
  return { [Symbol.asyncDispose]() { log.push(name); if (error) throw error; } };
}
async function returned() {
  await using a = resource('return');
  return 19;
}
async function mixed() {
  using a = { [Symbol.dispose]() { log.push('sync'); } };
  await using b = null;
  await using c = { [Symbol.dispose]() { log.push('fallback'); return { get then() { throw Error('sync result must be ignored'); } }; } };
  await using d = resource('async');
  log.push('body');
}
async function iterations() {
  var closures = [];
  var resources = [resource('first'), resource('second'), resource('third')];
  for (await using value of resources) {
    closures.push(() => value);
    if (closures.length === 1) continue;
    break;
  }
  same(closures[0](), resources[0], 'first iteration capture');
  same(closures[1](), resources[1], 'second iteration capture');
}
async function suppressed() {
  var body = new Error('body'), first = new Error('first'), last = new Error('last');
  try {
    await using a = resource('first', first), b = resource('last', last);
    throw body;
  } catch (e) {
    same(e.error, first, 'outer disposal error');
    same(e.suppressed.error, last, 'inner disposal error');
    same(e.suppressed.suppressed, body, 'original error');
  }
}
async function main() {
  same(await returned(), 19, 'return value');
  same(log.join(','), 'return', 'return cleanup');
  log = [];
  await mixed();
  same(log.join(','), 'body,async,fallback,sync', 'mixed cleanup');
  log = [];
  await iterations();
  same(log.join(','), 'first,second', 'iteration cleanup');
  log = [];
  await suppressed();
  same(log.join(','), 'last,first', 'throw cleanup');
  print('tier0 await using ok');
}
main();
__fsDrain();
