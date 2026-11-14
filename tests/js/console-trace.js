// Native stack text is host/mode dependent; the CLI suite checks its contents.
var hits = 0;
var message = { get toString() { ++hits; throw 1; } };
function traceHere() { console.trace('trace', message); }
traceHere();
if (hits !== 0) throw new Error('trace invoked a getter');

var error = new Error('safe stack'); Object.defineProperty(error, 'stack', {get() { ++hits; throw 2; }}); console.log(error); if (hits !== 0) throw Error('stack getter');
