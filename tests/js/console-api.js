// Receiver independent, own console namespace functions; Node golden output.
var methods = ['log','info','warn','error','debug','trace','assert','dir','dirxml','table','count','countReset','group','groupCollapsed','groupEnd','time','timeLog','timeEnd','clear'];
for (var name of methods) {
  var descriptor = Object.getOwnPropertyDescriptor(console, name);
  if (!descriptor || typeof descriptor.value !== 'function') throw new Error(name);
  if (!Function.prototype.toString.call(descriptor.value).includes('[native code]')) throw new Error('native ' + name);
}
console.log(methods.join(' '));
const { log, info, warn, error, debug, dir, dirxml, table, assert, count, countReset, group, groupCollapsed, groupEnd } = console;
log('log', Symbol('log')); info('info', { n: 1 }); debug('debug', 2);
warn('warn', Symbol('warn')); error('error', { n: 3 });
assert(true, 'invisible'); assert(false, 'failure %s', Symbol('assert'));
dir('string'); dirxml({ xml: 1 }); table('primitive');
count(); count(); count('label'); countReset(); count(); countReset('label'); count('label');
group('group %d', 1); log('first\nsecond'); groupCollapsed('inner'); info('nested'); groupEnd(); groupEnd(); groupEnd(); log('outside');
table([{ a: 1, b: 'x' }, { a: 2, b: 'y' }]);
console.time('quiet');
// Timings and stack text are checked separately: they vary by host and mode.
console.log('done');
