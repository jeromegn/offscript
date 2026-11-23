// A function made by eval or by the Function constructor is compiled as a
// callable unit. With a regular expression literal in its body, its block
// bindings live on the heap; a read of the loop's `part` must not land on the
// first argument's register (it read `extra`, and the addition threw).
var blockBindingEval = globalThis.eval;
var blockBindingSource = `"use strict"; (function replaceParts(extra, text) {
    let result = "";
    for (let part of text.split(".")) {
        result += extra[part] || part;
    }
    return result.replace(/ /g, "_");
})`;
var blockBindingExtra = Object.create(null);
blockBindingExtra.a = "first part";
if (typeof blockBindingEval === 'function') {
    var blockBindingMade = [
        blockBindingEval(blockBindingSource),
        new Function('return ' + blockBindingSource.replace('"use strict"; ', ''))(),
    ];
    for (var blockBindingIndex = 0; blockBindingIndex < blockBindingMade.length; blockBindingIndex++) {
        for (var blockBindingCall = 0; blockBindingCall < 4; blockBindingCall++) {
            var blockBindingResult = blockBindingMade[blockBindingIndex](blockBindingExtra, "a.b");
            if (blockBindingResult !== "first_partb") {
                throw new Error("wrong block binding in a callable unit: " + blockBindingResult);
            }
        }
    }
}
console.log("block bindings ok");
