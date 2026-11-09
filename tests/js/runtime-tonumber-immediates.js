function plus(value) { return +value; }
function same(actual, expected, label) {
    if (!Object.is(actual, expected)) throw new Error(label);
}
var values = [false, true, null, undefined, 0, -0, NaN, Infinity, -Infinity, '', '-0', '2'];
var expected = [0, 1, 0, NaN, 0, -0, NaN, Infinity, -Infinity, 0, -0, 2];
for (var i = 0; i < values.length; i++) same(plus(values[i]), expected[i], 'primitive ' + i);
same(plus(new Boolean(false)), 0, 'false wrapper');
same(plus(new Boolean(true)), 1, 'true wrapper');
same(plus(new Number(-0)), -0, 'number wrapper');
var calls = '';
var object = {
    valueOf: function () { calls += 'v'; return true; },
    toString: function () { calls += 's'; return '2'; }
};
same(plus(object), 1, 'object conversion');
same(calls, 'v', 'conversion order');
var invalid = [1n, Object(1n), Symbol('number')];
for (var j = 0; j < invalid.length; j++) {
    var threw = false;
    try { plus(invalid[j]); } catch (e) { threw = e instanceof TypeError; }
    same(threw, true, 'invalid primitive ' + j);
}
var marker = new Error('stop');
object.valueOf = function () { throw marker; };
try { plus(object); throw new Error('missing conversion error'); }
catch (e) { same(e, marker, 'conversion error'); }
print('runtime ToNumber immediates ok');
