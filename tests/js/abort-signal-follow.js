'use strict';
// A Request's signal follows the signal it was made with. The first follower of
// a signal is tracked without collection notices, later ones with them; neither
// may change the order of events or keep unreachable signals alive.
function assert(value, message) { if (!value) throw new Error(message || 'assertion failed'); }
const collect = typeof JAWSM !== 'undefined' ? JAWSM.collectGarbage : () => {};
const engine = typeof JAWSM !== 'undefined';
const url = 'https://example.test/';
const follow = signal => new Request(url, { signal });
const turn = () => new Promise(resolve => setTimeout(resolve, 0));

// Followers fire in the order they were made, after every one is aborted.
{
  const source = new AbortController(), order = [];
  const first = follow(source.signal), second = follow(source.signal);
  const copy = first.clone(), any = AbortSignal.any([copy.signal, source.signal]);
  assert(first.signal === first.signal && first.signal !== source.signal, 'own stable signal');
  const all = { any, copy: copy.signal, second: second.signal, first: first.signal };
  for (const name in all) all[name].addEventListener('abort', () => order.push(name));
  source.signal.addEventListener('abort', () => {
    order.push('source:' + Object.values(all).every(signal => signal.aborted));
  });
  const reason = {};
  source.abort(reason);
  source.abort('ignored');
  assert(Object.values(all).every(signal => signal.reason === reason), 'shared reason');
  assert(follow(source.signal).signal.reason === reason, 'follow an aborted signal');
  assert(first.clone().signal.reason === reason, 'clone an aborted follower');
  console.log(order.join());
}

async function main() {
  // The source is reachable only through its first follower when a second
  // follower arrives, before and after a collection.
  for (const early of [false, true]) {
    const source = new AbortController(), request = follow(source.signal);
    if (early) { collect(); await turn(); }
    let hits = 0;
    (function () { request.clone().signal.addEventListener('abort', () => hits++); })();
    (function () { AbortSignal.any([request.signal]).onabort = () => hits++; })();
    collect(); await turn(); collect();
    source.abort();
    assert(hits === 2 && request.signal.aborted, 'observed later followers are kept');
  }

  // Many roots with provisional watches at once, settled in another order.
  {
    const pairs = [];
    for (let i = 0; i < 200; i++) {
      const source = new AbortController();
      pairs.push({ source, request: follow(source.signal) });
      if (i % 50 === 0) collect();
    }
    const copies = pairs.map(pair => pair.request.clone()).reverse();
    pairs.forEach((pair, i) => { if (i % 2) pair.source.abort(i); });
    copies.reverse().forEach((copy, i) => {
      assert(copy.signal.aborted === (i % 2 === 1), 'aborted by its own source ' + i);
      if (i % 2) assert(copy.signal.reason === i, 'its own reason ' + i);
    });
  }

  // An observed first follower lives as long as its source.
  {
    const source = new AbortController();
    let hits = 0;
    (function () { follow(source.signal).signal.onabort = () => hits++; })();
    collect(); await turn(); collect();
    source.abort();
    assert(hits === 1, 'observed first follower is kept');
  }

  if (engine) {
    const dead = refs => refs.filter(ref => ref.deref() === undefined).length;
    // A follower does not keep its source alive.
    const sources = [], requests = [];
    (function () {
      for (let i = 0; i < 50; i++) {
        const source = new AbortController();
        sources.push(new WeakRef(source.signal));
        requests.push(follow(source.signal));
      }
    })();
    await turn(); collect();
    assert(dead(sources) >= 48, 'sources of live followers: ' + dead(sources));
    await turn();

    // Nor does it, once its source is dead, keep observed copies alive.
    const copies = [];
    (function () {
      for (let i = 0; i < 100; i++) {
        const copy = requests[0].clone();
        copy.signal.addEventListener('abort', () => copy);
        copies.push(new WeakRef(copy.signal));
      }
    })();
    for (let i = 0; i < 3; i++) { await turn(); collect(); }
    assert(dead(copies) >= 98, 'observed copies: ' + dead(copies));
    assert(requests.every(request => !request.signal.aborted), 'a dead source never aborts');

    // A source keeps no unobserved followers; a pair dies together even when
    // the follower is observed.
    const source = new AbortController(), followers = [], pairs = [];
    (function () {
      for (let i = 0; i < 100; i++) {
        followers.push(new WeakRef(follow(source.signal).signal));
        const pair = follow(new AbortController().signal).signal;
        pair.addEventListener('abort', () => pair);
        pairs.push(new WeakRef(pair));
      }
    })();
    for (let i = 0; i < 3; i++) { await turn(); collect(); }
    assert(dead(followers) >= 98, 'unobserved followers: ' + dead(followers));
    assert(dead(pairs) >= 98, 'observed pairs: ' + dead(pairs));
    source.abort();
  }
  console.log('followers checked');
}
main().catch(error => { console.log(String(error)); throw error; });
