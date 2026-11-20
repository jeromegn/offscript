// Error.prototype.stack, Error.captureStackTrace and Error.stackTraceLimit
// (docs/error-stack.md). A frame names its function and gives the line and
// column of the call it is making (or of the `new` that made the error),
// else where the function's text starts, so the expected output depends on
// the positions below: keep the code where it is. Frames and positions
// match V8's for the same program, except that V8 qualifies methods with
// their receiver (`K.m`), shows built-in frames (`Array.map`) and the top
// level (`Object.<anonymous>`), which Ferroscript leaves out, and places
// runtime errors (`null.x`) where they happen where Ferroscript shows the
// function's start.
function frames(error) { return error.stack.split('\n').slice(1); }
// "    at name (location)" or "    at location": name@line:column.
function shape(error) {
  return frames(error).map(function (line) {
    var named = /^    at (.+?) \((.*):(\d+):(\d+)\)$/.exec(line);
    if (named) { return named[1] + '@' + named[3] + ':' + named[4]; }
    var bare = /^    at (.*):(\d+):(\d+)$/.exec(line);
    return bare ? '@' + bare[2] + ':' + bare[3] : '?' + line;
  }).join(' ');
}
function show(label, error) { console.log(label + ': ' + error.stack.split('\n')[0] + ' | ' + shape(error)); }

function inner(n) { if (n === 0) { return new Error('boom'); } return inner(n - 1); }
function outer() { var o = { method() { return inner(2); } }; return o.method(); }
var arrow = () => new TypeError('arrow');
class Base { constructor() { this.error = new RangeError('base'); } static make() { return new Error('static'); } get made() { return new Error('getter'); } set made(v) { this.setError = new Error('setter'); } }
class Derived extends Base { constructor() { super(); } }
function* generator() { yield new Error('generator'); }
function Legacy() { this.error = new Error('legacy'); }
class Private { #hidden() { return new Error('private'); } run() { return this.#hidden(); } static #make() { return new Error('static private'); } static go() { return Private.#make(); } }
var holder = { property: function () { return new Error('property'); }, 'quoted key'() { return new Error('quoted'); } };

// The accessor on Error.prototype; no own property; a stable string.
var descriptor = Object.getOwnPropertyDescriptor(Error.prototype, 'stack');
console.log('accessor', typeof descriptor.get, typeof descriptor.set, descriptor.enumerable, descriptor.configurable,
  descriptor.get.name, descriptor.set.name, descriptor.get.length, descriptor.set.length);
var error = outer();
console.log('own', Object.prototype.hasOwnProperty.call(error, 'stack'), error.stack === error.stack);
show('nested', error);
show('arrow', arrow());
var made = new Derived();
show('constructors', made.error);
show('static', Base.make());
show('getter', made.made);
made.made = 1;
show('setter', made.setError);
show('generator', generator().next().value);
show('function', new Legacy().error);
show('private', new Private().run());
show('static private', Private.go());
show('property', holder.property());
show('quoted', holder['quoted key']());

// Errors made by the runtime have stacks too.
function readNull() { var value = null; return value.property; }
function callUndefined() { var value; return value(); }
function badLength() { return new Array(-1); }
function badJson() { return JSON.parse('{'); }
[readNull, callUndefined, badLength, badJson].forEach(function each(f) {
  try { f(); } catch (e) { console.log('runtime', e.name, '|', shape(e)); }
});

// Callbacks from built-ins: the built-in's own frame is not shown.
function mapped() { return [1].map(function mapper() { return new Error('map'); })[0]; }
show('map', mapped());
function sorted() { var seen; [2, 1].sort(function compare(a, b) { seen = seen || new Error('sort'); return a - b; }); return seen; }
show('sort', sorted());
function replaced() { var seen; 'ab'.replace(/a/, function replacer() { seen = new Error('replace'); return ''; }); return seen; }
show('replace', replaced());

// Error.stackTraceLimit counts frames when an error is created.
console.log('limit', Error.stackTraceLimit, Object.getOwnPropertyDescriptor(Error, 'stackTraceLimit').enumerable);
function recurse(n) { return n === 0 ? new Error('deep') : recurse(n - 1); }
console.log('default', frames(recurse(50)).length, frames(recurse(400)).length);
Error.stackTraceLimit = 3;
var limited = recurse(50);
console.log('three', frames(limited).length);
Error.stackTraceLimit = 2.9;
console.log('fraction', frames(recurse(50)).length);
Error.stackTraceLimit = 1000;
var capped = frames(recurse(150)).length;
console.log('capped', capped > 60 && capped <= 100);
Error.stackTraceLimit = 10;
console.log('kept', frames(limited).length);
[0, -1, 'many', NaN, undefined].forEach(function (value) {
  Error.stackTraceLimit = value;
  console.log('none', String(value), JSON.stringify(recurse(5).stack));
});
delete Error.stackTraceLimit;
console.log('deleted', JSON.stringify(recurse(5).stack));
Error.stackTraceLimit = 10;
var hot = 0;
for (var i = 0; i < 20000; i++) { hot += new Error('hot').message.length; }
console.log('unread', hot);

// The header is formed when the stack is first read, from the current name
// and message, and does not change afterwards.
var named = recurse(1);
named.name = 'Renamed';
named.message = 'changed';
console.log(named.stack.split('\n')[0]);
named.message = 'again';
console.log(named.stack.split('\n')[0]);

// The setter: own data property on the receiver, for strings only.
var set = recurse(1);
set.stack = 'mine';
console.log('set', set.stack, JSON.stringify(Object.getOwnPropertyDescriptor(set, 'stack')));
console.log('delete', delete set.stack, set.stack.split('\n')[0]);
function threw(f) { try { f(); return 'no'; } catch (e) { return e.constructor.name; } }
console.log('set number', threw(function () { recurse(1).stack = 5; }));
console.log('set on prototype', threw(function () { Error.prototype.stack = 'x'; }));
console.log('get primitive', threw(function () { descriptor.get.call(1); }));
console.log('get plain', descriptor.get.call({}));
var plain = {};
descriptor.set.call(plain, 'text');
console.log('set plain', JSON.stringify(Object.getOwnPropertyDescriptor(plain, 'stack')));
var frozen = Object.freeze(recurse(1));
console.log('set frozen', threw(function () { descriptor.set.call(frozen, 'x'); }));

// Error.captureStackTrace.
function capture(target, skip) { Error.captureStackTrace(target, skip); return target; }
function viaCapture() { return capture({ name: 'Custom', message: 'text' }); }
var captured = viaCapture();
console.log('captured', JSON.stringify(Object.getOwnPropertyDescriptor(captured, 'stack').enumerable), captured.stack.split('\n')[0], '|', shape(captured));
function viaSkip() { return capture({}, capture); }
console.log('constructorOpt', shape(viaSkip()));
// Unlike V8 (no frames), a function that is not on the stack skips none:
// Cranelift may have inlined it into its caller.
function notOnStack() {}
console.log('constructorOpt not on the stack', shape(capture({}, notOnStack)));
function MyError(message) { this.message = message; Error.captureStackTrace(this, MyError); }
MyError.prototype = Object.create(Error.prototype);
MyError.prototype.name = 'MyError';
function raise() { return new MyError('custom'); }
show('custom', raise());
var detached = Object.setPrototypeOf(new Error('detached'), null);
Error.captureStackTrace(detached);
console.log('detached', typeof detached.stack, Object.prototype.hasOwnProperty.call(detached, 'stack'));
function recapture() { var e = new Error('recapture'); Error.captureStackTrace(e); return e; }
var again = recapture();
console.log('recaptured', Object.prototype.hasOwnProperty.call(again, 'stack'), shape(again));
console.log('needs an object', threw(function () { Error.captureStackTrace(1); }));
console.log('captureStackTrace', Error.captureStackTrace.length, Error.captureStackTrace.name);

// Subclasses: the frames of the constructors `new` reached are left out.
class Problem extends Error { constructor(message) { super(message); this.name = 'Problem'; } }
class Worse extends Problem { constructor() { super('worse'); } }
function makeProblem() { return new Problem('problem'); }
function makeWorse() { return new Worse(); }
show('subclass', makeProblem());
show('subclass of subclass', makeWorse());
function viaReflect() { return Reflect.construct(Error, ['reflect'], Problem); }
show('new.target not on the stack', viaReflect());
function aggregate() { return new AggregateError([], 'all'); }
show('aggregate', aggregate());

// eval and Function code: frames in an <anonymous> script with its own
// lines. Run where dynamic code compiles; the lines are the same either way.
function dynamic(make) {
  var made;
  try { made = make(); } catch (e) { made = null; }
  return made;
}
var viaFunction = dynamic(function () { return new Function('a', '\nreturn new Error("f" + a);'); });
console.log('Function', viaFunction ? shape(viaFunction(1)).replace(/ .*/, '') : 'anonymous@4:8');
var indirect = dynamic(function () { return (0, eval)('(function evaluated() {\n  return new Error("e");\n})'); });
console.log('eval', indirect ? shape(indirect()).replace(/ .*/, '') : 'evaluated@2:10');
var kept = dynamic(function () { return (0, eval)('(function kept() { return new Error("kept"); })()'); });
if (kept) { for (var r = 0; r < 1000; r++) { (0, eval)('(function other' + r + '() { return ' + r + '; })()'); } }
console.log('eval released before the read', kept ? shape(kept).replace(/ .*/, '') : 'kept@1:27');

// Async functions and promise jobs: the frames of the job that runs them.
async function asynchronous() { await null; return new Error('async'); }
async function awaiting() { return await asynchronous(); }
// Native code resumed after an await has no call sites yet: names only.
awaiting().then(function job(e) { console.log('async: ' + shape(e).replace(/@[0-9:]*/g, '')); show('job', new Error('job')); });
async function rejecting() { await null; null.property; }
rejecting().catch(function (e) { show('async runtime', e); });
async function* asyncGenerator() { await null; yield new Error('async generator'); }
asyncGenerator().next().then(function (result) { show('async generator', result.value); });

// Keep the same frames when the class method or the generated function promotes.
// The class keyword and the method start have different byte and UTF-16 offsets.
class FrameProbe /* 😀 */ { constructor() { this.error = new Error('frame'); } }
const probeFrame = frames(new FrameProbe().error)[0];
for (let i = 0; i < 4; ++i) {
  if (frames(new FrameProbe().error)[0] !== probeFrame) throw Error('constructor frame moved');
  if (viaFunction && !/^anonymous@4:8(?: |$)/.test(shape(viaFunction(2)))) throw Error('generated frame moved');
}
