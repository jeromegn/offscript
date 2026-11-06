function withPatterns() {
  var events = [], chosen = 1;
  var environment = new Proxy({ chosen: 0 }, { has(target, key) { if (key === 'chosen') events.push('resolve'); return key === 'chosen'; } });
  var source = { [Symbol.iterator]() { return { next() { events.push('next'); return { done: false, get value() { events.push('value'); return undefined; } }; }, return() { events.push('close'); return {}; } }; } };
  with (environment) { var [chosen = (events.push('default'), 7)] = source; }
  if (events.join() !== 'resolve,next,value,default,resolve,close' || environment.chosen !== 7 || chosen !== 1) throw Error('array with target order: ' + events.join());
  events = [];
  var key = { toString() { events.push('key'); return 'value'; } };
  var object = { get value() { events.push('get'); return undefined; } };
  with (environment) { var { [key]: chosen = (events.push('default'), 9) } = object; }
  if (events.join() !== 'key,resolve,get,default,resolve' || environment.chosen !== 9 || chosen !== 1) throw Error('object with target order: ' + events.join());
}
for (var i = 0; i < 4; i++) withPatterns();
print('native with patterns ok');
