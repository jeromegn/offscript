var closed = 0;
function values() { return { [Symbol.iterator]: function () { return this; }, next: function () { return { value: undefined, done: false }; }, return: function () { closed++; return null; } }; }
function* pattern() { var [{} = yield 1] = values(); }
var a = pattern(); a.next(); pattern();
try { a.return(2); throw new Error('missing close error'); } catch (e) { if (!(e instanceof TypeError)) throw e; }
if (closed !== 1) throw new Error('return did not close');
var b = pattern(); b.next();
try { b.throw(7); throw new Error('missing original error'); } catch (e) { if (e !== 7) throw e; }
if (closed !== 2) throw new Error('throw did not close');
async function* asyncPattern() { for await ([{} = yield 1] of [values()]) { throw new Error('body ran'); } }
var old = asyncPattern();
old.next().then(function (r) {
  if (r.value !== 1 || r.done) throw new Error('first yield');
  asyncPattern();
  return old.return(3).then(function () { throw new Error('missing async close error'); }, function (e) { if (!(e instanceof TypeError)) throw e; });
}).then(function () { if (closed !== 3) throw new Error('async return did not close'); print('pattern close'); });
