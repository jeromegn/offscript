function check(value, expected, label) {
    if (value !== expected) throw new Error(label + ": " + value);
}

function readPair(a, i, j) {
    var first = a[i];
    var second = a[j];
    return String(first) + ":" + String(second);
}

function addPair(a, i, j) {
    return a[i] + a[j];
}

function writePair(a, i, j, first, second) {
    a[i] = first;
    a[j] = second;
}

var boxed = ["a", "b"];
var numbers = [1.25, 2.5];
for (var i = 0; i < 12; i++) {
    check(readPair(boxed, 0, 1), "a:b", "boxed reads");
    writePair(boxed, 0, 1, "a", "b");
    check(addPair(numbers, 0, 1), 3.75, "numeric reads");
    writePair(numbers, 0, 1, 1.25, 2.5);
}

writePair(numbers, 0, 1, "converted", 3.75);
check(readPair(numbers, 0, 1), "converted:3.75", "numeric-to-boxed transition");

var growing = ["stay"];
writePair(growing, 12, 1, "far", "near");
check(growing.length, 13, "length growth");
check(readPair(growing, 12, 1), "far:near", "reads after backing-array growth");
check(readPair(growing, 2, 3), "undefined:undefined", "holes");

var frozen = Object.freeze(["first", "second"]);
writePair(frozen, 0, 1, "replace", "replace");
check(readPair(frozen, 0, 1), "first:second", "frozen array");

var sealed = Object.seal(["first", "second"]);
writePair(sealed, 0, 5, "replace", "reject");
check(readPair(sealed, 0, 5), "replace:undefined", "sealed array");
check(sealed.length, 2, "sealed length");

var inherited = [, "old", "last"];
var gets = 0;
var sets = 0;
Object.defineProperty(Array.prototype, "0", {
    configurable: true,
    get: function () {
        gets++;
        inherited[1] = "after getter";
        return "inherited";
    },
    set: function (value) {
        sets++;
        Object.freeze(inherited);
    }
});
try {
    check(readPair(inherited, 0, 1), "inherited:after getter", "prototype getter before own read");
    check(gets, 1, "getter called once");
    writePair(inherited, 0, 1, "trigger setter", "reject");
    check(sets, 1, "prototype setter called once");
    check(inherited[1], "after getter", "setter froze the receiver before the next write");
} finally {
    delete Array.prototype[0];
}
