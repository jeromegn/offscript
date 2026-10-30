// Programs that reach normalize or localeCompare without naming them must
// still get the Unicode normalizer (docs/string-normalize.md). Without it, the
// first one throws "Unicode normalizer not linked; this is a Ferroscript bug".
function check(value, label) { if (!value) throw new Error(label); }

// A computed key built at run time.
var key = 'norm' + 'alize';
check('é'[key]() === 'é', 'computed String.prototype method');

// A key that arrives as a parameter.
function invoke(receiver, name, argument) { return receiver[name](argument); }
check(invoke('a', 'locale' + 'Compare', 'b') === -1, 'parameter key');

// A key decoded from data.
var parts = JSON.parse('["normal", "ize"]');
check('Å'[parts.join('')]('NFD') === 'Å', 'decoded key');

// Reflection and destructuring by a dynamic key.
var method = Reflect.get(String.prototype, String.fromCharCode(110, 111, 114, 109, 97, 108, 105, 122, 101));
check(method.call('é') === 'é', 'Reflect.get with a computed key');
var descriptor = Object.getOwnPropertyDescriptor(String.prototype, ['locale', 'Compare'].join(''));
check(descriptor.value.call('ö', 'ö') === 0, 'descriptor with a computed key');
var { [key]: destructured } = String.prototype;
check(destructured.call('é') === 'é', 'destructuring with a computed key');
print('ok');
