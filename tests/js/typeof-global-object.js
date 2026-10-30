// typeof reports "object" for the global object, which is an ordinary object.
function check(value, label) { if (!value) throw new Error(label); }
check(typeof globalThis === 'object', 'typeof globalThis: ' + typeof globalThis);
check((function () { return typeof this; })() === 'object', 'typeof sloppy this');
