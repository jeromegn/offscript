function eq(actual, expected) {
    if (!Object.is(actual, expected)) throw new Error(actual + ' != ' + expected);
}
var object = {value: 1};
var one = [], two = [], three = [], four = [];
var setter = {};
Object.defineProperty(setter, 'x', {set: function(value) { one.push(arguments); }});
setter.x = object; setter.x = -0;
eq(one[0].length, 1); eq(one[0][0], object); eq(one[1][0], -0);
var target = {}, handler = {
    has: function(t, key) { two.push(arguments); return true; },
    get: function(t, key, receiver) { three.push(arguments); return arguments; },
    set: function(t, key, value, receiver) { four.push(arguments); return true; }
};
var proxy = new Proxy(target, handler);
eq('a' in proxy, true); eq('b' in proxy, true);
var first = proxy.a, second = proxy.b;
proxy.a = object; proxy.b = NaN;
for (var i = 0; i < 2; i++) {
    eq(two[i].length, 2); eq(two[i][0], target); eq(two[i][1], i ? 'b' : 'a');
    eq(three[i].length, 3); eq(three[i][0], target); eq(three[i][1], i ? 'b' : 'a');
    eq(three[i][2], proxy);
    eq(four[i].length, 4); eq(four[i][0], target); eq(four[i][1], i ? 'b' : 'a');
    eq(four[i][2], i ? NaN : object); eq(four[i][3], proxy);
}
eq(first, three[0]); eq(second, three[1]);
one[0][0] = 9; two[0][1] = 'changed'; three[0][2] = null; four[0][2] = 10;
eq(one[1][0], -0); eq(two[1][1], 'b'); eq(three[1][2], proxy); eq(four[1][2], NaN);
object.value = 2;
setter.x = object; eq(one[2][0].value, 2);
// Proxy apply constructs a three-reference trap buffer, with an independent
// JS array for the target's actual argument list.
var calls = [];
var callable = new Proxy(function() {}, {
    apply: function(t, self, args) { calls.push(arguments); return args; }
});
var a = callable.call(object, 1, 2), b = callable.call(null, 3);
eq(calls[0].length, 3); eq(calls[0][1], object); eq(calls[0][2], a);
eq(a.length, 2); eq(a[0], 1); eq(a[1], 2); eq(b[0], 3);
b[0] = 4; eq(a[0], 1);
