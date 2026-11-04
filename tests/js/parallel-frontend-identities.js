function assert(value) { if (!value) throw new Error('parallel frontend identity'); }
function sourceIdentity (value = "é") { return value; }
assert(sourceIdentity.toString() === 'function sourceIdentity (value = "é") { return value; }');
assert(sourceIdentity() === 'é');
function collide(value) { return value + 1; }
function $collide(value) { return value + 2; }
assert(collide(1) === 2 && $collide(1) === 3);
let object = {
    'space name'(value) { return value * 2; },
    'percent%20name'(value) { return value * 3; },
    get accessor() { return 'getter'; }
};
assert(object['space name'](2) === 4 && object['percent%20name'](2) === 6);
assert(object.accessor === 'getter');
function template(strings) { return strings; }
function firstSite() { return template`value`; }
function secondSite() { return template`value`; }
assert(firstSite() === firstSite() && firstSite() !== secondSite());
function capture(value) {
    let local = value;
    return class {
        #value = local;
        method() { return () => this.#value; }
    };
}
assert(new (capture(7))().method()() === 7);
print('parallel frontend semantics ok');
