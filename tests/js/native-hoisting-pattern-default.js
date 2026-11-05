// Conditional var initializers must not hide the declaration from hoisting.
function blockDefault() {
    console.log(typeof old);
    { const x = 40; var {value: old = x + 2} = {}; }
    return function () { return old; };
}
console.log(blockDefault()());
function computedKey() {
    { let key = true; var {[key ? 'value' : 'other']: result} = {value: 17}; }
    return result;
}
console.log(computedKey());
