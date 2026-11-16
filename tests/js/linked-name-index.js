// A linked script's first name table must be visible to computed-key lookup.
(function () {
    var p = { freshLinkedKey: 7 };
    var key = Object.keys(p)[0];
    console.log(p[key], Object.hasOwn(p, key));
    Object.defineProperty(p, key, { writable: false });
    console.log(Object.getOwnPropertyDescriptor(p, key).writable);
    var child = Object.create(p);
    child[key] = 9;
    console.log(child[key], Object.hasOwn(child, key));
    try {
        (function () { 'use strict'; child[key] = 11; })();
        console.log('strict write succeeded');
    } catch (e) {
        console.log(e instanceof TypeError);
    }
    // Fields define an own property; constructor assignments must use [[Set]].
    function Assigned() { this.freshLinkedKey = 13; }
    Assigned.prototype = p;
    console.log(new Assigned()[key], Object.hasOwn(new Assigned(), key));
    class Defined { freshLinkedKey = 17; }
    Object.setPrototypeOf(Defined.prototype, p);
    var defined = new Defined();
    console.log(defined[key], Object.hasOwn(defined, key));
    function read(object, name) { return object[name]; }
    for (var i = 0; i < 32; i++) read(p, key);
    console.log(read(p, key));
})();
