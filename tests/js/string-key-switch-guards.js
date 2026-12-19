// The same loop sees compact enumeration names, primitive strings without
// a name hint, and operands whose loose comparison runs user code.
function classify(source, replacements) {
    let result = "";
    for (let key in source) {
        if (replacements) key = replacements[source[key]];
        switch (key) {
            case "apple": result += "A"; break;
            case "apply": result += "B"; break;
            case "lime": result += "L";
            default: result += "-"; break;
            case "": result += "E"; break;
            case "λ": result += "G"; break;
            case "🙂": result += "S"; break;
            case "apple": result += "!"; break;
            case "plum": result += "P"; break;
        }
        if (key == "apple") result += "a";
        if (key === "apple") result += "s";
        if (key == "lime") result += "l";
        if (key !== "plum") result += ".";
    }
    return result;
}
const source = {apple:0, apply:1, lime:2, "":3, "λ":4, "🙂":5, plum:6, extra:7};
console.log(classify(source));
console.log(classify(source, ["apple", "xapply".slice(1), "lime", "", String.fromCharCode(955), "🙂", "plum", "xxxxx"]));
let seen = "";
const object = {[Symbol.toPrimitive](hint) { seen += hint + ","; return "apple"; }};
console.log(classify(source, [object, Object("lime"), null, undefined, Symbol("apple"), 0, false, "plum"]));
console.log(seen);
try {
    classify({apple:0}, [{valueOf() { throw "converted"; }}]);
} catch (e) { console.log(e); }
