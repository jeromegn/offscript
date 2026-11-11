// Units that define generators and async functions are reclaimed once no
// suspended activation can resume into them (a census of interpreter
// frames). Many distinct generator evals are finished or dropped, while a
// few stay suspended across them and must still resume correctly.
var log = [];
function check(actual, expected, label) { if (actual !== expected) log.push(label + ': ' + actual + ' !== ' + expected); }
function report() { print(log.length ? log.join('\n') : 'eval reclaim generators ok'); }
if (typeof globalThis.eval === 'function') {
  var indirect = globalThis.eval;
  var held = [];
  var total = 0;
  var resolveLater;
  var later = new Promise(function (resolve) { resolveLater = resolve; });
  var pending = [];
  for (var i = 0; i < 4000; i++) {
    var g = indirect('(function* (base) { var label = "gen' + i + '"; var x = yield base + ' + i + '; yield label + ":" + x; })')(1);
    total += g.next().value;
    if (i % 3 === 0) g.next(i);
    if (i % 500 === 7) held.push({ i: i, g: g });
    if (i % 800 === 11) pending.push(indirect('(async function (p) { var tag = "async' + i + '"; return tag + "=" + (await p); })')(later));
  }
  check(total, 8002000, 'total');
  for (var h = 0; h < held.length; h++) {
    var at = held[h].i;
    // Those resumed once already (i % 3 == 0) have yielded their label.
    check(held[h].g.next(at * 2).value, at % 3 === 0 ? undefined : 'gen' + at + ':' + at * 2, 'resumed ' + at);
  }
  resolveLater('done');
  Promise.all(pending).then(function (values) {
    check(values.join(','), 'async11=done,async811=done,async1611=done,async2411=done,async3211=done', 'async');
    report();
  });
} else {
  report();
}
