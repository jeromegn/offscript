// Runtime JavaScript is lowered with oxc but remains native-code source.
const builtins = [
    [Array.prototype.map, 1],
    [Array.prototype.values, 0],
    [Map.prototype.get, 1],
    [Set.prototype.add, 1],
    [Promise.prototype.then, 2],
    [Date.prototype.toISOString, 0]
];
for (const pair of builtins) {
    if (pair[0].toString().indexOf('[native code]') < 0) throw new Error('builtin source');
    if (pair[0].length !== pair[1]) throw new Error('builtin arity');
}
const map = new Map([['a', 2], ['b', 3]]);
const seen = [];
map.forEach(function (value, key, owner) {
    if (owner !== map || this.tag !== 7) throw new Error('prelude closure');
    seen.push(key + value);
}, { tag: 7 });
if (seen.join() !== 'a2,b3') throw new Error('map iteration');
const set = new Set([1, 2, 1]);
if (Array.from(set).join() !== '1,2') throw new Error('set iteration');
if (JSON.stringify([1, 2].map(value => value + 1)) !== '[2,3]') throw new Error('array callback');
if (new Date(0).toISOString() !== '1970-01-01T00:00:00.000Z') throw new Error('date prelude');
async function* values() { yield 3; yield await Promise.resolve(4); }
(async function () {
    const out = [];
    for await (const value of values()) out.push(value);
    if (out.join() !== '3,4') throw new Error('async driver');
    print('ok');
})();
