// console is a real global object, as pages expect: its methods are ordinary
// functions (apply, bind, callbacks, replacement), and a call written
// console.log(...) still writes directly while console.log is the intrinsic.
// warn, error, trace and failed asserts go to stderr (here the same output).
function same(actual, expected, what) {
  if (actual !== expected) throw new Error(what + ": " + actual + " !== " + expected);
}
same(typeof console, "object", "typeof console");
same(typeof console !== "undefined" && typeof console.warn, "function", "feature test");
same(Object.prototype.toString.call(console), "[object console]", "class string");
same(Object.getPrototypeOf(Object.getPrototypeOf(console)), Object.prototype, "empty prototype object");
var global = Object.getOwnPropertyDescriptor(globalThis, "console");
same(global.writable && global.configurable && !global.enumerable, true, "global descriptor");
var method = Object.getOwnPropertyDescriptor(console, "error");
same(method.writable && method.enumerable && method.configurable, true, "method descriptor");
same(console.log.name + console.log.length + console.timeEnd.name + console.timeEnd.length, "log0timeEnd0", "names and lengths");
same(Object.keys(console).join(), "log,info,debug,dir,dirxml,table,warn,error,group,groupCollapsed,groupEnd,trace,assert,count,countReset,time,timeLog,timeEnd,clear", "methods");
same(console.log("value"), undefined, "result");
console.log("direct", 1, true, null, undefined);
console.log.apply(console, ["apply", 2]);
console.log.call(null, "call", 3);
var log = console.log.bind(console);
log("bound", 4);
var detached = console.info;
detached("detached", 5);
["a", "b"].forEach(console.debug);
console.warn("warn", 6);
console.error("error", 7);
console.dir("dir");
console.table("table");
console.log(...["spread", 8]);
var original = console.log, seen = [];
console.log = function () { seen.push(Array.prototype.join.call(arguments, "+")); };
console.log("replaced", 9);
console.log(...["spread", "replaced"]);
console.log = original;
same(seen.join(" "), "replaced+9 spread+replaced", "a replaced console.log is called");
console.log("restored");
var real = console;
console = { log: function (value) { seen.push("object " + value); } };
console.log("x");
console = real;
same(seen[2], "object x", "a replaced console is used");
function shadowed(console) { console.log("param"); }
shadowed({ log: function (value) { seen.push("local " + value); } });
same(seen[3], "local param", "a local console binding is used");
var withObject = { console: { log: function (value) { seen.push("with " + value); } } };
with (withObject) { console.log("y"); }
same(seen[4], "with y", "with resolves console");
delete console.log;
var thrown = "";
try { console.log("gone"); } catch (error) { thrown = error.name; }
same(thrown, "TypeError", "deleted console.log");
console.log = original;
Object.defineProperty(console, "log", { get: function () { return function (value) { seen.push("getter " + value); }; }, configurable: true });
console.log("z");
same(seen[5], "getter z", "an accessor console.log is called");
Object.defineProperty(console, "log", { value: original, writable: true, enumerable: true, configurable: true });
console.group("group");
console.log("inside");
console.groupCollapsed();
console.info("deeper");
console.groupEnd();
console.groupEnd();
console.groupEnd();
console.log("outside");
console.count(); console.count(); console.count("label"); console.countReset(); console.count(); console.countReset("missing");
console.assert(true, "not printed");
console.assert(false, "failed", 10);
console.assert(0);
// Native stack text is covered by console-safety.js.
console.timeEnd("missing");
console.time("t"); console.time("t");
console.log(typeof console.timeLog, typeof console.timeEnd);
print("print is unaffected");
