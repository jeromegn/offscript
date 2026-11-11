// Units that define generators and async functions are reclaimed once no
// suspended activation can resume into them (a census of interpreter
// frames). Many distinct generator evals are finished or dropped, while a
// few stay suspended across them and must still resume correctly.
var out = [];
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
  out.push('total ' + total);
  for (var h = 0; h < held.length; h++) out.push(held[h].g.next(held[h].i * 2).value);
  resolveLater('done');
  Promise.all(pending).then(function (values) { out.push(values.join(',')); print(out.join('\n')); });
} else {
  print('no eval');
}
