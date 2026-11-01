function check(value, message) {
    if (!value) throw new Error(message);
}

var namesObject = {};
for (var i = 0; i < 128; i++) namesObject['warm-name-' + i] = i;
var longLocalKey = 'map-local-name-'.repeat(6) + 'tail';
namesObject[longLocalKey] = 173;
var surrogateKey = String.fromCharCode(0xd800) + 'warm-key';
namesObject[surrogateKey] = 197;

function deferredNames(expected) {
    // In forced-lazy mode these literals enter after the computed property
    // keys. The long key stays map-local; its value literal must not create a
    // second canonical key during native-record linking.
    var longValue = 'map-local-name-map-local-name-map-local-name-map-local-name-map-local-name-map-local-name-tail';
    var surrogateValue = '\ud800warm-key';
    check(namesObject[longValue] === 173, 'map-local alias');
    check(namesObject[surrogateValue] === 197, 'UTF-16 canonical alias');
    check(namesObject['warm-name-32'] === expected, 'runtime name before linking');
    namesObject['warm-name-32']++;
    return Object.keys(namesObject).join('|');
}

var initialOrder = Object.keys(namesObject).join('|');
check(deferredNames(32) === initialOrder, 'key order after first call');
check(deferredNames(33) === initialOrder, 'key order after healed call');
check(namesObject['warm-name-32'] === 34, 'mutation uses original key');
check(Object.keys(namesObject).length === 130, 'no duplicate aliases');
var dynamicRead = Function('object', 'return object["warm-name-32"]');
check(dynamicRead(namesObject) === 34, 'dynamic compiler name view');
