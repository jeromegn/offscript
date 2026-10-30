// Programs that reach RegExp without a literal or a trigger name in their
// source must still get the engine (docs/regexp-elision.md). Without it, the
// first one throws "RegExp engine not linked; this is a Ferroscript bug".
function check(value, label) { if (!value) throw new Error(label); }

// A computed key built at run time.
var key = 'mat' + 'ch';
check('abc'[key]('b')[0] === 'b', 'computed String.prototype method');

// A key that arrives as a parameter.
function invoke(receiver, name, argument) { return receiver[name](argument); }
check(invoke('abc', 'sea' + 'rch', 'c') === 2, 'parameter key');

// A key decoded from data.
var names = JSON.parse('["Reg", "Exp"]');
var Constructor = globalThis[names.join('')];
check(new Constructor('a+').exec('caab')[0] === 'aa', 'constructor through a decoded key');

// Reflection by a dynamic key.
var method = Reflect.get(String.prototype, String.fromCharCode(109, 97, 116, 99, 104));
check(method.call('xyz', 'y').index === 1, 'Reflect.get with a computed key');
print('ok');
