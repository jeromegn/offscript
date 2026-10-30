// Array holes read through Array.prototype and Object.prototype; adding an
// index property to either must invalidate the hole fast path, whichever
// assignment path adds it.
function check(value, label) { if (!value) throw new Error(label); }
var holes = [1, , 3];
check(holes[1] === undefined, 'plain hole');
Array.prototype[1] = 'array';
check(holes[1] === 'array' && [0, , 2][1] === 'array', 'Array.prototype index property');
delete Array.prototype[1];
var more = [ , 'x'];
Object.prototype[0] = 'object';
check(more[0] === 'object', 'Object.prototype index property');
delete Object.prototype[0];
var proto = { a: 1 };
var proxyProto = new Proxy(proto, { get: function (target, key, receiver) { return key === 'viaTrap' ? 'trap' : target[key]; } });
var child = Object.create(Object.create(proxyProto));
check(child.viaTrap === 'trap' && child.a === 1, 'Proxy two levels up the chain');
print('prototype index properties ok');
