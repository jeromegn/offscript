const pair = /[<>]/g;
const observations = [];
pair.lastIndex = 99;
const output = "x<y>z".replace(pair, function (match, index, input) {
    "use strict";
    observations.push([match, index, input, this === undefined, pair.lastIndex]);
    /[a-z]/g[Symbol.replace]("abcd", x => x.toUpperCase());
    pair.lastIndex = index + 10;
    return {
        toString() {
            observations.push("coerce " + match);
            return index === 1 ? "é" : "𝄞";
        }
    };
});
console.log(output, pair.lastIndex);
console.log(JSON.stringify(observations));
console.log("x漢y".replace(/漢/g, () => "α"));
console.log("x漢y".replace(/漢/g, () => "!"));
console.log("x漢y".replace(/x/g, () => ""));
console.log("a".replace(/(?:)/g, (_, index) => String(index)));
console.log("💬".replace(/(?:)/gu, (_, index) => String(index)));
console.log("aaaa".replace(/a/g, (_, index) => String(index)));
console.log("a".repeat(130).replace(/a/g, () => "b").length);
console.log("a".replace(/(a)/g, (whole, capture, index) => capture + index));
let seen = 0;
try { "ab".replace(/./g, () => { seen++; return Symbol(); }); }
catch (error) { console.log(error.name, seen); }
const frozen = /./g;
Object.defineProperty(frozen, "lastIndex", { writable: false });
try { "a".replace(frozen, () => "never"); }
catch (error) { console.log(error.name); }
const custom = /./g;
let calls = 0;
custom.exec = () => calls++ ? null : {0: "b", index: 1, length: 1};
console.log("ab".replace(custom, () => "z"), calls);
const ascii = /[<>%xz]/;
console.log(ascii.test("£é"), ascii.test("£éz"), ascii.test("⚡x"), ascii.test("⚡"));
console.log(ascii.test("a".repeat(80) + "<"));
ascii.lastIndex = { valueOf() { console.log("read lastIndex"); return 100; } };
console.log(ascii.test("x"));
ascii.lastIndex = Symbol();
try { ascii.test("x"); } catch (error) { console.log(error.name); }
ascii.exec = () => null;
console.log(ascii.test("x"));
const changing = /[ab]/g;
console.log(changing.test("ab"), changing.lastIndex, changing.test("ab"), changing.lastIndex);
console.log("a x".replace(/[ax]/gy, x => x.toUpperCase()));
console.log("abcäß".replace(/[a-z]/g, x => x.toUpperCase()));
console.log(/[AB]/i.test("a"), /[^ab]/.test("c"), /[\x61b]/.test("a"));
console.log("abc".replace(/(?<a>a)/g, "$<a>$<a>"));
console.log("abc".replace(/[ab]/g, "$<a>"));

// A global replacement can keep its input on a miss. It still resets the
// last index and respects sticky matches, captures and the end of a batch.
for (const input of ["alpha", "漢💬".repeat(30), "x".repeat(600).slice(7)]) {
    const miss = /(absent)/g;
    miss.lastIndex = 2;
    if (input.replace(miss, "$1,$&") !== input || miss.lastIndex !== 0)
        throw new Error("global miss");
}
for (const count of [255, 256, 257, 512]) {
    const input = "az".repeat(count);
    if (input.replace(/(a)z/g, "$1!") !== "a!".repeat(count))
        throw new Error("match batch");
    if (input.replace(/(a)/gy, "b") !== "bz" + input.slice(2))
        throw new Error("sticky end");
    if (input.replace(/(?=a)/gu, "_") !== "_az".repeat(count))
        throw new Error("zero width");
}
