function check(value, expected) {
    if (value !== expected) throw new Error('got ' + value + ', expected ' + expected);
}

function dispatch(options, event) {
    if (options.before) options.before(event);
    if (options.after) options.after(event);
    return event.log;
}

const absent = value => value != null && value.handler === undefined;
const event = { log: '' };
const hooks = { before: undefined, after: undefined };
const object = { handler: undefined };

for (let i = 0; i < 100; i++) {
    check(dispatch(hooks, event), '');
    check(absent(object), true);
}

// The first callback can change the second slot or replace its descriptor.
hooks.before = function (e) {
    e.log += 'b';
    this.after = e => { e.log += 'a'; };
};
check(dispatch(hooks, event), 'ba');
let hits = 0;
hooks.before = function (e) {
    Object.defineProperty(this, 'after', {
        configurable: true,
        get() { hits++; return e => { e.log += 'g'; }; }
    });
};
check(dispatch(hooks, event), 'bag');
check(hits, 2);

// A property test and a method read are separate evaluations.
let order = '';
const probe = new Proxy({ before: undefined, after(e) { e.log += 'p'; } }, {
    get(target, key) { order += key; return target[key]; }
});
check(dispatch(probe, event), 'bagp');
check(order, 'beforeafterafter');
delete hooks.before;
delete hooks.after;
const parent = { after(e) { e.log += 'i'; } };
Object.setPrototypeOf(hooks, parent);
check(dispatch(hooks, event), 'bagpi');
Object.defineProperty(hooks, 'before', {
    get() { hits++; throw 'stop'; }
});
try { dispatch(hooks, event); } catch (e) { check(e, 'stop'); }
check(hits, 3);
check(event.log, 'bagpi');

object.handler = null;
check(absent(object), false);
check(absent(undefined), false);
check(absent(null), false);
Object.defineProperty(object, 'handler', {
    configurable: true,
    get() { hits++; return 1; }
});
check(absent(object), false);
check(hits, 4);
delete object.handler;
check(absent(object), true);

// A compact own slot may serve two reads only while nothing observable
// separates them. A second read via a getter must still invoke it.
function once(options, event) {
    if (options.handle) options.handle(event);
    return event.log;
}

const target = { handle: undefined, suffix: '!' };
const message = { log: '' };
for (let i = 0; i < 50; i++) check(once(target, message), '');
target.handle = function (e) { e.log += this.suffix; };
check(once(target, message), '!');
target.handle = 0;
check(once(target, message), '!');
target.handle = 1;
let threw = false;
try { once(target, message); } catch (e) { threw = e instanceof TypeError; }
check(threw, true);
let reads = 0;
Object.defineProperty(target, 'handle', {
    get() {
        reads++;
        if (reads === 1) return function () { throw 'called first result'; };
        return function (e) { e.log += 'g' + this.suffix; };
    }
});
check(once(target, message), '!g!');
check(reads, 2);

// The predicate may prove a receiver is truthy, never its field.
function guarded(receiver) {
    if (receiver) return receiver.handler;
    return 'skipped';
}
const item = { handler: undefined };
for (let i = 0; i < 50; i++) check(guarded(item), undefined);
item.handler = 0;
check(guarded(item), 0);
check(guarded(false), 'skipped');
check(guarded(null), 'skipped');
check(guarded(''), 'skipped');
check(guarded(7), undefined);
check(guarded({ get handler() { return ++reads; } }), 3);
check(reads, 3);

// In a linked module a cached binding can still point at a mutable
// object. Prototype watches must be checked on every use.
const options = { init: false };
function configured() {
    if (options.enabled) return 1;
    return 0;
}
for (let i = 0; i < 50; i++) check(configured(), 0);
Object.setPrototypeOf(options, { enabled: true });
check(configured(), 1);
options.enabled = false;
check(configured(), 0);
delete options.enabled;
check(configured(), 1);
Object.setPrototypeOf(options, null);
check(configured(), 0);
console.log('ok');
