function nativeOwner(one) {
    var x = one + 1;
    let y = one + 2;
    const u = one + 4;
    {
        let z = one + 3;
        const v = one + 5;
        function blockFunction() {
            return [one, x, y, z, u, v].join(",");
        }
        return [blockFunction, (function middle() {
            return function nested() {
                return [one, x, y, z, u, v].join(",");
            };
        })()];
    }
}
var first = nativeOwner(1);
print(first[0]());
print(first[1]());
var second = nativeOwner(10);
print(second[0]());
print(second[1]());
print(first[0]());
print(first[1]());
function strictNativeOwner(one) {
    "use strict";
    var x = one + 1;
    let y = one + 2;
    const u = one + 4;
    {
        let z = one + 3;
        const v = one + 5;
        function blockFunction() {
            return [one, x, y, z, u, v].join(",");
        }
        return blockFunction;
    }
}
var strictSaved = strictNativeOwner(3);
print(strictSaved());
print(strictSaved());
function nativeClassOwner(value) {
    let y = value;
    {
        function forceNative() {}
        return class Named {
            method() {
                return () => Named.name + ":" + y;
            }
        };
    }
}
var Type = nativeClassOwner(8);
var saved = new Type().method();
print(saved());
print(saved());
