// Array-pattern holes must advance and read done without accessing value.
let events = [];
function iterable(label, limit) {
    let position = 0;
    return {
        [Symbol.iterator]() { events.push(label + ":iterator"); return this; },
        next() {
            let index = position++;
            events.push(label + ":next:" + index);
            return {
                get done() { events.push(label + ":done:" + index); return index >= limit; },
                get value() { events.push(label + ":value:" + index); return index + 10; }
            };
        },
        return() { events.push(label + ":return"); return {}; }
    };
}
let [, declared] = iterable("let", 3);
const [,, constant] = iterable("const", 3);
var [, variable] = iterable("var", 3);
let assigned;
[, assigned] = iterable("assign", 3);
function parameter([, value]) { return value; }
let argument = parameter(iterable("param", 3));
let arrow = ([,, value]) => value;
let arrowArgument = arrow(iterable("arrow", 3));
let [, exhausted = 99] = iterable("exhausted", 0);
let [,,] = iterable("holes", 3);
console.log(declared, constant, variable, assigned, argument, arrowArgument, exhausted);
console.log(events.join("|"));

// A skipped result value may throw and must never be evaluated. Intrinsic
// array next must still read the indexed element while advancing.
let reads = 0;
let closes = 0;
let poison = {
    [Symbol.iterator]() { return this; },
    next() { return { done: false, get value() { reads++; throw "poison"; } }; },
    return() { closes++; return {}; }
};
let failures = 0;
try { let [,] = poison; } catch (e) { failures++; }
try { [,] = poison; } catch (e) { failures++; }
try { (function ([,]) {})(poison); } catch (e) { failures++; }
console.log("poison", reads, closes, failures);
let arrayReads = 0;
let array = [0];
Object.defineProperty(array, "0", { get() { arrayReads++; return 0; } });
let [,] = array;
console.log("array", arrayReads);

// Failed next/done must not trigger IteratorClose, and an exhausted iterator
// must not be stepped again for the remaining holes or binding.
for (let failAt of ["next", "done"]) {
    let calls = [];
    let source = {
        [Symbol.iterator]() { return this; },
        next() {
            calls.push("next");
            if (failAt === "next") throw "next";
            return { get done() { calls.push("done"); throw "done"; },
                     get value() { calls.push("value"); throw "value"; } };
        },
        return() { calls.push("return"); return {}; }
    };
    try { let [,, value] = source; } catch (e) { calls.push(e); }
    console.log(failAt, calls.join("|"));
}
