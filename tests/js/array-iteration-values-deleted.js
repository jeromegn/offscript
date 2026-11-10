// Deleting Array.prototype[Symbol.iterator] after the fast path ran makes
// Arrays non-iterable; adding it back restores iteration.
function show(label, value) { console.log(label + ': ' + JSON.stringify(value)); }
show('before', [...[1, 2]]);
var originalValues = Array.prototype[Symbol.iterator];
delete Array.prototype[Symbol.iterator];
try { [...[1]]; show('spread', 'no error'); } catch (e) { show('spread', e.constructor.name); }
try { for (var v of [1]) {} show('for-of', 'no error'); } catch (e) { show('for-of', e.constructor.name); }
try { Math.max(...[1]); show('call spread', 'no error'); } catch (e) { show('call spread', e.constructor.name); }
Object.prototype[Symbol.iterator] = function* () { yield 'object'; };
show('inherited from Object.prototype', [...[1, 2]]);
delete Object.prototype[Symbol.iterator];
Array.prototype[Symbol.iterator] = originalValues;
show('re-added', [...[3, 4]]);
