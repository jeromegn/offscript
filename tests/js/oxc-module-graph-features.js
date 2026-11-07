// Also compiled as an ES module by module_bundle's focused graph regression.
const values = [2, 3, 5];
let sum = 0;
for (let index = 0; index < values.length; index++) sum += values[index];
print(sum);

// A numeric binding becomes an unsafe key if a nested closure mutates it.
let key = 0;
function select() { key = 'ma' + 'tch'; }
select();
print('abc'[key]('b')[0]);

// Shadowed counters cannot prove a function parameter's key harmless.
for (let key = 0; key < 1; key++) print(values[key]);
function read(object, key) { return object[key]; }
const method = read(String.prototype, 'nor' + 'malize');
print(method.call('e\u0301', 'NFC') === '\u00e9');

const reflected = Reflect.get(String.prototype, 'nor' + 'malize');
print(reflected.call('e\u0301', 'NFC') === '\u00e9');
const keys = ['nor' + 'malize'];
JSON.stringify(String.prototype, keys);
print(typeof method);
