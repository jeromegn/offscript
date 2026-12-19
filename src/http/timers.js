// Timer callbacks remain guest values. Rust sees only IDs, delays and events.
// Timers retain their creating async context, and live until fire/clear/shutdown.
var __fsTimers = Object.create(null), __fsTimerNext = 1, __fsTimerCount = 0;
var __fsTimersReady = false, __fsTimerStarts = [], __fsTimerNesting = 0;
function __fsScheduleTimer(callback, delay, args, nesting) {
  if (__fsTimerCount >= 4096) throw new RangeError('Pending timer limit');
  var id;
  do { id = __fsTimerNext++; if (__fsTimerNext >= 2147483647) __fsTimerNext = 1; } while (__fsTimers[id]);
  var timer = { callback: callback, args: args, delay: delay, owner: __fsOwner, nesting: nesting, started: false };
  __fsTimers[id] = timer; __fsTimerCount++;
  if (__fsTimersReady) { timer.started = true; __fsEmit(9, id, timer.owner, { delay: delay }, null); }
  else __fsTimerStarts.push(id);
  return id;
}
function setTimeout(callback, delay) {
  if (typeof callback !== 'function') throw new TypeError('Timer callback must be a function; string evaluation is unsupported');
  delay = delay === undefined ? 0 : (+delay | 0); if (delay < 0) delay = 0;
  if (__fsTimerNesting > 5 && delay < 4) delay = 4;
  var args = []; for (var i = 2; i < arguments.length; i++) args.push(arguments[i]);
  return __fsScheduleTimer(callback, delay, args, __fsTimerNesting + 1);
}
function clearTimeout(id) {
  id = +id | 0; var timer = __fsTimers[id]; if (!timer) return;
  delete __fsTimers[id]; __fsTimerCount--;
  if (timer.started) __fsEmit(10, id, 0, null, null);
}
function __fsStartTimers() {
  __fsTimersReady = true;
  var ids = __fsTimerStarts; __fsTimerStarts = [];
  for (var i = 0; i < ids.length; i++) { var id = ids[i], timer = __fsTimers[id]; if (timer) { timer.started = true; __fsEmit(9, id, timer.owner, { delay: timer.delay }, null); } }
}
function __fsFireTimer(id) {
  var timer = __fsTimers[id]; if (!timer) return;
  delete __fsTimers[id]; __fsTimerCount--;
  __fsOwner = timer.owner; __fsTimerNesting = timer.nesting;
  try { timer.callback.apply(globalThis, timer.args); }
  catch (error) {
    if (timer.owner && __fsActiveRequest(timer.owner)) __fsFail(timer.owner, error);
    else console.log('Timer callback error: ' + (error && error.message ? error.message : error));
  }
}
function DOMException(message, name) {
  this.message = message === undefined ? '' : '' + message;
  this.name = name === undefined ? 'Error' : '' + name;
  this.code = this.name === 'AbortError' ? 20 : this.name === 'TimeoutError' ? 23 : 0;
}
DOMException.prototype = Object.create(Error.prototype);
DOMException.prototype.constructor = DOMException;
AbortSignal.abort = function (reason) { var controller = new AbortController(); controller.abort(reason); return controller.signal; };
AbortSignal.timeout = function (milliseconds) {
  milliseconds = +milliseconds;
  if (milliseconds !== milliseconds || milliseconds < 0 || milliseconds > 9007199254740991) throw new TypeError('Timeout must be a nonnegative safe millisecond value');
  milliseconds = Math.floor(milliseconds);
  var controller = new AbortController();
  __fsScheduleTimer(function () { controller.abort(new DOMException('The operation timed out', 'TimeoutError')); }, milliseconds, [], 0);
  return controller.signal;
};
AbortSignal.any = function (signals) {
  var sources = [];
  __es.each(signals, function (signal) {
    if (!(signal instanceof AbortSignal)) throw new TypeError('Expected an AbortSignal');
    if (sources.indexOf(signal) < 0) sources.push(signal);
  });
  var controller = new AbortController(), roots = [], signal=controller.signal;
  for (var i = 0; i < sources.length; i++) if (sources[i].aborted) { controller.abort(sources[i].reason); return signal; }
  // Flatten composite dependencies so nested any() preserves source event order.
  for(var n=0;n<sources.length;n++) {
    var candidates=sources[n]._sources || [sources[n]];
    for(var k=0;k<candidates.length;k++)if(roots.indexOf(candidates[k])<0)roots.push(candidates[k]);
  }
  signal._sources=roots;
  signal._cleanup=function(){
    for(var j=0;j<roots.length;j++) { var source=roots[j], next=[];for(var k=0;k<source._algorithms.length;k++)if(source._algorithms[k]!==signal)next.push(source._algorithms[k]);source._algorithms=next; }
    roots=[];signal._sources=[];signal._cleanup=null;
  };
  for(var j=0;j<roots.length;j++)roots[j]._algorithms.push(signal);
  return signal;
};
