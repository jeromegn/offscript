// A compound assignment or update converts an object key once, after the base
// is known to be object-coercible; a primitive key is not converted at all.
function check(value, label) { if (!value) throw new Error(label); }
var keyCalls = 0;
var key = { toString: function() { keyCalls++; return 'k'; } };
var base = {};
base[key] ^= 0;
check(keyCalls === 1, 'compound assignment converts key once: ' + keyCalls);
base[key] = 3;
check(base.k === 3 && keyCalls === 2, 'plain assignment converts the key once more: ' + keyCalls);
var numberKeyCalls = 0;
var numeric = { toString: function() { numberKeyCalls++; return '0'; } };
var arr = [1, 2];
arr[0] += 5;
arr[1]++;
check(arr[0] === 6 && arr[1] === 3, 'array compound and update');
var threw = false;
try { null[key] += 1; } catch (error) { threw = error instanceof TypeError; }
check(threw && keyCalls === 2, 'nullish base throws before key conversion');
