function check(value, expected) {
    if (value !== expected) throw new Error(String(value) + ' != ' + String(expected));
}
function empty() {}
function identity(value) { return value; }
const arrow = value => value + 1;
function* sequence(value) { yield value; return value + 1; }
class Base {}
class Derived extends Base {
    constructor() {
        const receiver = () => this;
        const target = () => new.target;
        super();
        this.receiver = receiver;
        this.target = target;
    }
}
for (let i = 0; i < 5; i++) {
    check(empty(), undefined);
    check(identity(i), i);
    check(arrow(i), i + 1);
    const iterator = sequence(i);
    check(iterator.next().value, i);
    check(iterator.next().value, i + 1);
    const object = new Derived();
    check(object.receiver(), object);
    check(object.target(), Derived);
}
check(empty.name, 'empty');
check(identity.length, 1);
check(arrow.prototype, undefined);
check(identity.toString().indexOf('return value;') !== -1, true);
print('compact leaves');
