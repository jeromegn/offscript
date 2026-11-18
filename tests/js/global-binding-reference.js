// Resolve before executing the RHS, including if that RHS redefines the property.
function check(value, label) { if (!value) throw Error(label); }
function put(value) { for (var i = 0; i < 2; i++) writeOnlyImplicit = value; }
put(1);
put(2);
check(globalThis.writeOnlyImplicit === 2, 'implicit data write');
var receiver, last;
function installSetter() {
    Object.defineProperty(globalThis, 'writeOnlyImplicit', {
        configurable: true, set: function (value) { receiver = this; last = value; }
    });
    return 3;
}
writeOnlyImplicit = installSetter();
check(receiver === globalThis && last === 3, 'RHS replaced descriptor');
delete globalThis.writeOnlyImplicit;
var parent = Object.getPrototypeOf(globalThis);
var proto = Object.create(parent);
Object.defineProperty(proto, 'writeOnlyImplicit', {
    get: function () { throw Error('resolution called a getter'); },
    set: function (value) { last = value; receiver = this; }
});
Object.setPrototypeOf(globalThis, proto);
put(4);
check(last === 4 && receiver === globalThis, 'inherited setter receiver');
Object.setPrototypeOf(globalThis, parent);
function strictPut() {
    'use strict';
    globalMissingAtResolution = (globalThis.globalMissingAtResolution = 7, 9);
}
var caught;
try { strictPut(); } catch (e) { caught = e; }
check(caught instanceof ReferenceError && globalThis.globalMissingAtResolution === 7, 'saved missing reference');
print('global binding reference ok');
