let cleaned = 0;
function capture(value) {
    try { throw value; }
    catch (error) { let extra = 2; return () => error + extra; }
    finally { cleaned++; }
}
function optional(value) {
    try { if (value) throw value; return 10; } catch { return 20; }
}
function alias(value) {
    var error = 3;
    try { throw value; } catch (error) { var error = 4; }
    return error;
}
function unwind() {
    outer: for (let i = 0; i < 3; i++) {
        try { continue outer; } finally { cleaned++; }
    }
    try { return 1; } finally { return 2; }
}
print(JSON.stringify([capture(5)(), cleaned]));
print(JSON.stringify([optional(0), optional(1), alias(8)]));
print(JSON.stringify([unwind(), cleaned]));
// Repeated calls also exercise promotion with independent catch environments.
const captures = [];
for (let i = 0; i < 4; i++) captures.push(capture(i));
for (let i = 0; i < 4; i++) {
    if (captures[i]() !== i + 2) throw new Error("catch environment " + i);
}
var maybeEval = globalThis.eval;
if (typeof maybeEval === "function") {
    for (const source of [
        "function f() { try {} }",
        "function f() { try {} catch () {} }",
        "function f() { try {} catch (error) { let error; } }",
        "function f() { try {} catch ({error}) { var error; } }",
        "function f() { 'use strict'; try {} catch (arguments) {} }"
    ]) {
        let rejected = false;
        try { maybeEval(source); } catch (error) { rejected = error instanceof SyntaxError; }
        if (!rejected) throw new Error("missing early error: " + source);
    }
}
