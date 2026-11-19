// A method with the spelling of an own query can be the caller itself.
const methods = {
    hasOwn: function probe(depth, key) {
        'use strict';
        if (depth === 0) return [this === methods, key, arguments.length];
        return methods.hasOwn(depth - 1, 'entry');
    }
};
console.log(methods.hasOwn(1, 'initial').join('/'));
methods.hasOwn = function (depth, key) { return key; };
console.log(methods.hasOwn(0, 'replacement'));
