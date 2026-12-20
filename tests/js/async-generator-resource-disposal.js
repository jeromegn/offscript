// A cleanup await suspends the generator even if the body had no explicit await.
// Its caller must see the eventual completion, never a disposal promise as a yield.
var events = [];
function resource(name) {
  return {
    [Symbol.asyncDispose]() {
      return Promise.resolve().then(() => { events.push(name); });
    }
  };
}
async function* values() {
  await using a = resource('async');
  await using b = { [Symbol.dispose]() { events.push('fallback'); } };
  yield 1;
  return 2;
}
async function* empty() {
  using a = { [Symbol.dispose]() { events.push('sync'); } };
  await using b = null;
  yield 3;
}
async function* head() {
  for (await using x = resource('loop'); ; ) {
    yield 4;
    break;
  }
}
async function* rejecting() {
  await using x = { [Symbol.asyncDispose]() { return Promise.reject('rejected'); } };
}
async function run() {
  const it = values();
  const first = await it.next();
  print(first.value + ' ' + first.done + ' ' + events.length);
  const last = await it.next();
  print(last.value + ' ' + last.done + ' ' + events.join(','));

  const other = empty();
  await other.next();
  const closed = await other.return(5);
  print(closed.value + ' ' + closed.done + ' ' + events.join(','));

  for await (const value of head()) print(value);
  print(events.join(','));
  try {
    await rejecting().next();
  } catch (e) {
    print(e);
  }
}
run();
__fsDrain();
