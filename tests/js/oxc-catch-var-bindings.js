// Annex B catch/var collisions must resolve through the active catch scope.
function check() {
    var outside = 'outer';
    var before, during, after, captured;
    try { throw 'exception'; } catch (outside) {
        before = outside;
        for (var outside in { propertyName: null }) { during = outside; }
        after = outside;
        captured = function () { return outside; };
    }
    if (before !== 'exception' || during !== 'propertyName' ||
        after !== 'propertyName' || captured() !== 'propertyName' || outside !== 'outer') {
        throw new Error('catch loop binding');
    }
}
check();
(function () {
    'use strict';
    var err = 'outer';
    try { throw 'exception'; } catch (err) {
        if (err !== 'exception') throw new Error('strict catch read');
        for (var err in { propertyName: null }) {
            if (err !== 'propertyName') throw new Error('strict catch loop');
        }
        if (err !== 'propertyName') throw new Error('strict catch after');
    }
    if (err !== 'outer') throw new Error('strict outer binding');
})();
var before, during, after, captured;
try { throw 'exception'; } catch (err) {
    before = err;
    for (var err in { propertyName: null }) { during = err; }
    after = err;
    captured = function () { return err; };
}
if (before !== 'exception' || during !== 'propertyName' || after !== 'propertyName' || captured() !== 'propertyName' || err !== undefined) {
    throw new Error('script catch loop binding');
}
try { throw 'caught'; } catch (undefined) {
    var undefined;
    if (undefined !== 'caught') throw new Error('catch shadows undefined');
    undefined = 'written';
    if (undefined !== 'written') throw new Error('catch assignment');
}
print('ok');

// Train the same escaping read after the catch activation has unwound.
// A promoted body must retain the catch even when the Annex B var is global.
var readCatch, readShadow;
try { throw 'caught'; } catch (annex) {
    for (var annex in {key: 1}) {}
    readCatch = () => annex;
    readShadow = (annex) => () => annex;
}
for (var i = 0; i < 400; i++) {
    if (readCatch() !== 'key' || readShadow('inner')() !== 'inner' || annex !== undefined) {
        throw new Error('promoted catch binding');
    }
}
