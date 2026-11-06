function select(input, backup) {
    input ??= backup;
    return [input ?? 9, (input || backup) ?? 8, input ?? (backup && 7), (input ?? backup) || 6];
}
function labels(input) {
    stop: { if (input > 3) break stop; input += 2; }
    again: while (input > 0) {
        input--;
        if (input > 2) continue again;
        break again;
    }
    return input;
}
function factory(seed) {
    stop: { let value = seed ?? 10; if (seed) return () => value; break stop; }
    return () => seed ?? 20;
}
print(JSON.stringify(select(null, 4)));
print(JSON.stringify(select(0, 4)));
print(JSON.stringify([labels(5), labels(0)]));
print(JSON.stringify([factory(2)(), factory(null)()]));
var maybeEval = globalThis.eval;
if (typeof maybeEval === "function") {
    for (const source of [
        "function f() { return a ?? b || c; }",
        "function f() { return a && b ?? c; }",
        "function f() { stop: { continue stop; } }",
        "function f() { stop: { break missing; } }",
        "function f() { stop: { stop: while (a) {} } }"
    ]) {
        let rejected = false;
        try { maybeEval(source); } catch (error) { rejected = error instanceof SyntaxError; }
        if (!rejected) throw new Error("missing early error: " + source);
    }
}
