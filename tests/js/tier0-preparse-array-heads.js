function entries(input) {
    let readers = [];
    for (let [key, value] of input) { readers.push(() => key + value); }
    for (var [first,, third,] of input) { third += first; }
    return [readers[0](), readers[1](), first, third];
}
print(JSON.stringify(entries([[1, 2, 3], [4, 5, 6]])));
function defaults(input) {
    let sum = 0;
    for (const [first = 10, ...rest] of input) sum += first + rest.length;
    return sum;
}
print(defaults([[undefined, 1, 2], [3]]));
for (let i = 0; i < 4; i++) {
    if (JSON.stringify(entries([[1, 2, 3], [4, 5, 6]])) !== '[3,9,4,10]') {
        throw new Error("iterator environments");
    }
}
var maybeEval = globalThis.eval;
if (typeof maybeEval === "function") {
    for (const source of [
        "function f() { for (let [x, x] of list) {} }",
        "function f() { for (let [x] = list of list) {} }",
        "function f() { for (let [x];;) {} }",
        "function f() { for (var [x], y of list) {} }",
        "function f() { for (const [x] of list) { var x; } }"
    ]) {
        let rejected = false;
        try { maybeEval(source); } catch (error) { rejected = error instanceof SyntaxError; }
        if (!rejected) throw new Error("missing early error: " + source);
    }
}
