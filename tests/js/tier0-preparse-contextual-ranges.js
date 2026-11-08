function check(actual, expected) {
    if (actual !== expected) throw new Error(actual + ' != ' + expected);
}
function before() { return 1; }
function computed(seed) {
    // The enclosing return/array/object ranges contain the summarized method.
    return [seed + 1, { [new.target ? 'made' : 'called'](value) { return value + seed; } }];
}
check(computed(4)[1].called(3), 7);
check((new computed(5))[1].made(3), 8);
var parameterValue;
function parameter(value = parameterValue = {
    [new.target ? 'made' : 'called']() { return 11; }
}) {}
parameter();
check(parameterValue.called(), 11);
new parameter();
check(parameterValue.made(), 11);
class Parent { get key() { return 'method'; } }
class Child extends Parent {
    create(seed) { return { [super.key](value) { return value + seed; } }; }
}
check(new Child().create(6).method(2), 8);
function* suspended(seed) {
    return { [yield 'key'](value) { return seed + value; } };
}
var iterator = suspended(7);
check(iterator.next().value, 'key');
check(iterator.next('resumed').value.resumed(2), 9);
var value = 10;
var object = { value: 20 };
var saved;
with (object) {
    // Statement ranges must keep the dynamic scope around the cold child.
    if (before()) { saved = function () { return value; }; }
}
check(saved(), 20);
object.value = 30;
check(saved(), 30);
function after() { return value; }
check(after(), 10);
print('contextual ranges ok');
