function eq(actual, expected) {
    if (actual !== expected) throw new Error(actual + ' != ' + expected);
}
function capture() { return arguments; }
function forward() { return capture.apply(null, arguments); }
var a = capture(), b = capture();
eq(a === b, false); eq(a.length, 0); eq(b.length, 0);
a[0] = 42; a.tag = 'first'; a.length = 1;
eq(b[0], undefined); eq(b.tag, undefined); eq(b.length, 0);
var c = capture.call(null), d = capture.apply(null, []), e = forward();
eq(c === d, false); eq(d === e, false); eq(c === a, false);
c[0] = 7; eq(d[0], undefined); eq(e[0], undefined);
var nonempty = capture(10, 20), other = capture(30, 40);
nonempty[0] = 99; eq(other[0], 30); eq(other[1], 40);
eq(forward(50)[0], 50); eq(forward().length, 0);

// A nested call must not expose or mutate its caller's arguments object.
var depth = 0, retained = [];
function recurse() {
    var saved = arguments;
    retained[depth] = saved;
    depth++;
    if (depth < 4) recurse();
    depth--;
    saved.level = depth;
    return saved;
}
eq(recurse().level, 0);
eq(retained[0] === retained[1], false);
eq(retained[1] === retained[2], false);
eq(retained[2] === retained[3], false);
eq(retained[3].level, 3);

// Constructors and an overridden .apply still get distinct observable objects.
function Container() { this.args = arguments; }
var first = new Container(), second = new Container();
eq(first.args === second.args, false);
first.args.custom = 1; eq(second.args.custom, undefined);
var originalApply = capture.apply, escaped;
capture.apply = function (receiver, args) {
    if (escaped) eq(escaped === args, false);
    escaped = args;
    args[0] = 81;
    return args;
};
eq(forward()[0], 81); eq(forward()[0], 81);
capture.apply = originalApply;
eq(forward().length, 0);
// Two suspended calls may share only the invisible zero-element buffer.
function* suspend() { var saved = arguments; yield saved; return saved; }
var ga = suspend(), gb = suspend();
var gaArgs = ga.next().value, gbArgs = gb.next().value;
eq(gaArgs === gbArgs, false); gaArgs[0] = 42;
eq(gbArgs[0], undefined);
eq(ga.next().value === gaArgs, true);
eq(gb.next().value === gbArgs, true);
print('empty arguments ok');
