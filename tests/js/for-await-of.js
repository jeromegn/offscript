// for-await-of over async and sync iterables, in async functions and async
// generators, including AsyncIteratorClose on abrupt exits.
var log = [];
function iterable(name, values, options) {
  var object = {};
  object[Symbol.asyncIterator] = function () {
    var index = 0;
    return {
      next: function () {
        log.push(name + ' next ' + arguments.length);
        if (options.nextThrows && index === 1) throw new Error(name + ' next failed');
        var done = index >= values.length;
        return Promise.resolve({value: values[index++], done: done});
      },
      return: function () {
        log.push(name + ' return ' + arguments.length);
        if (options.returnThrows) throw new Error(name + ' return failed');
        return options.returnValue === undefined ? Promise.resolve({}) : options.returnValue;
      }
    };
  };
  return object;
}

async function consume() {
  for await (var a of [1, Promise.resolve(2), 3]) log.push('sync ' + a);
  for await (const b of iterable('A', ['x', 'y'], {})) log.push('async ' + b);
  for await (let c of iterable('B', [1, 2, 3], {})) { if (c === 2) break; log.push('B body ' + c); }
  outer: for (var i = 0; i < 2; i++) {
    for await (const d of iterable('C', [1, 2], {})) { if (i === 0) continue outer; log.push('C body ' + d); }
  }
  try {
    for await (const e of iterable('D', [1], {returnThrows: true})) throw new Error('body failed');
  } catch (error) { log.push('D caught ' + error.message); }
  try {
    for await (const f of iterable('E', [1], {returnThrows: true})) break;
  } catch (error) { log.push('E caught ' + error.message); }
  try {
    for await (const g of iterable('F', [1], {returnValue: 5})) break;
  } catch (error) { log.push('F caught ' + (error instanceof TypeError)); }
  try {
    for await (const h of iterable('G', [1, 2], {nextThrows: true})) log.push('G body ' + h);
  } catch (error) { log.push('G caught ' + error.message); }
  try {
    for await (const k of [Promise.reject(new Error('rejected item'))]) log.push('never');
  } catch (error) { log.push('H caught ' + error.message); }
  var target = {};
  for await (target.value of ['assigned']) log.push('target ' + target.value);
  for await (var [m, n] of [[1, 2]]) log.push('pattern ' + m + n);
  return 'consumed';
}

async function* relay(source) {
  for await (var item of source) {
    try { yield item + '!'; } finally { log.push('relay finally ' + item); }
  }
}

consume().then(function (value) {
  log.push(value);
  var it = relay(iterable('R', ['p', 'q', 'r'], {}));
  return it.next().then(function (r) {
    log.push('relay ' + JSON.stringify(r));
    return it.next();
  }).then(function (r) {
    log.push('relay ' + JSON.stringify(r));
    return it.return('stopped');
  }).then(function (r) {
    log.push('relay ' + JSON.stringify(r));
  });
}).then(function () {
  console.log(log.join('\n'));
}, function (error) {
  console.log('unexpected ' + error);
});
