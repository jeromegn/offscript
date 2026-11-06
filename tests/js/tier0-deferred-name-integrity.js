// A per-site read of Promise.all reaches a dictionary-backed Function map.
// With shared lookup caches disabled, its hint must not overwrite static names.
var promise = Promise.all(new Set([Promise.resolve(1), 2]));
if (Object.getOwnPropertyNames.name.charCodeAt(5) !== 110) throw new Error('static name overwritten');
function reflectedNames() { return Object.getOwnPropertyNames({alpha: 1}).join(); }
if (reflectedNames() !== 'alpha' || reflectedNames() !== 'alpha') throw new Error('first-call name lookup');
promise.then(function (values) {
    if (values.join() !== '1,2') throw new Error('Promise.all result');
});
print('deferred names intact');
